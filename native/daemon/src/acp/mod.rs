pub mod options;
pub mod sessions;

use crate::processes::kill_process_tree;
use crate::protocol::APP_VERSION;
use crate::types::DriverKind;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub enum AcpEvent {
    Barrier(Arc<tokio::sync::Notify>),
    Update(Value),
    PermissionRequest {
        request_id: String,
        rpc_id: Value,
        params: Value,
    },
    FormRequest {
        rpc_id: Value,
        params: Value,
    },
    FormCancel(Value),
    Stderr(String),
    Exit(Option<i32>),
}

pub struct AcpClient {
    pid: Option<u32>,
    events: mpsc::WeakUnboundedSender<AcpEvent>,
    stdin_tx: mpsc::UnboundedSender<String>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>>,
    next_id: AtomicU64,
    disposed: Arc<AtomicBool>,
    child: tokio::sync::Mutex<Option<Child>>,
    session_meta: Option<Value>,
}

impl AcpClient {
    pub fn spawn(
        command: &str,
        args: &[String],
        cwd: &str,
        env: &HashMap<String, String>,
        session_meta: Option<Value>,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<AcpEvent>), String> {
        let mut cmd = build_cmd_aware(command, args);
        cmd.current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn ACP adapter \"{command}\": {e}"))?;
        let pid = child.id();
        let stdin: ChildStdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to capture ACP stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to capture ACP stdout".to_string())?;
        let stderr = child.stderr.take();

        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
        let (event_tx, event_rx) = mpsc::unbounded_channel::<AcpEvent>();
        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let disposed = Arc::new(AtomicBool::new(false));

        // Stdin writer task
        let disposed_w = disposed.clone();
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(line) = stdin_rx.recv().await {
                if disposed_w.load(Ordering::Relaxed) {
                    break;
                }
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });

        // Stderr reader task
        if let Some(stderr) = stderr {
            let ev_tx = event_tx.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let _ = ev_tx.send(AcpEvent::Stderr(format!("{line}\n")));
                }
            });
        }

        // Stdout JSON-RPC reader task
        let pending_r = pending.clone();
        let disposed_r = disposed.clone();
        let stdin_tx_r = stdin_tx.clone();
        let ev_tx_r = event_tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if disposed_r.load(Ordering::Relaxed) {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    let _ = ev_tx_r.send(AcpEvent::Stderr(format!("{trimmed}\n")));
                    continue;
                };
                let Some(obj) = msg.as_object() else { continue };
                let has_id = obj.contains_key("id");
                let id_val = obj.get("id").cloned();
                let method = obj.get("method").and_then(|v| v.as_str());

                if has_id && id_val == Some(Value::Null) && method.is_some() {
                    let _ = stdin_tx_r.send(format!(
                        "{}\n",
                        json!({
                            "jsonrpc": "2.0",
                            "id": null,
                            "error": { "code": -32600, "message": "Invalid Request: id must not be null" }
                        })
                    ));
                    continue;
                }

                // Response
                if let (Some(id), None) = (id_val.as_ref().filter(|v| !v.is_null()), method) {
                    let key = id_key(id);
                    if let Some(tx) = pending_r.lock().remove(&key) {
                        if let Some(err) = obj.get("error") {
                            let code = err.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
                            let msg = err
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("ACP error");
                            let _ = tx.send(Err(format!("{msg} ({code})")));
                        } else {
                            let _ = tx.send(Ok(obj.get("result").cloned().unwrap_or(Value::Null)));
                        }
                    }
                    continue;
                }

                // Notification
                if !has_id {
                    if let Some(m) = method {
                        if m == "$/cancel_request" {
                            let rid = obj
                                .get("params")
                                .and_then(|p| p.get("requestId"))
                                .cloned()
                                .unwrap_or(Value::Null);
                            let _ = ev_tx_r.send(AcpEvent::FormCancel(rid));
                        } else if m == "session/update" {
                            let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
                            let _ = ev_tx_r.send(AcpEvent::Update(params));
                        }
                    }
                    continue;
                }

                // Server -> Client Request
                if let (Some(rpc_id), Some(m)) = (id_val.filter(|v| !v.is_null()), method) {
                    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
                    if m == "elicitation/create" {
                        if ev_tx_r
                            .send(AcpEvent::FormRequest {
                                rpc_id: rpc_id.clone(),
                                params,
                            })
                            .is_err()
                        {
                            let _ = stdin_tx_r.send(format!(
                                "{}\n",
                                json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "action": "cancel" } })
                            ));
                        }
                    } else if m == "session/request_permission" {
                        let req_id = format!(
                            "perm_{}_{}",
                            id_key(&rpc_id),
                            chrono::Utc::now().timestamp_millis()
                        );
                        if ev_tx_r
                            .send(AcpEvent::PermissionRequest {
                                request_id: req_id,
                                rpc_id: rpc_id.clone(),
                                params,
                            })
                            .is_err()
                        {
                            let _ = stdin_tx_r.send(format!(
                                "{}\n",
                                json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "outcome": { "outcome": "cancelled" } } })
                            ));
                        }
                    } else {
                        let _ = stdin_tx_r.send(format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "id": rpc_id,
                                "error": { "code": -32601, "message": format!("Method not implemented by tavcode client: {m}") }
                            })
                        ));
                    }
                }
            }

            // Stdout closed -> reject all pending
            let mut map = pending_r.lock();
            for (_, tx) in map.drain() {
                let _ = tx.send(Err("ACP process exited".to_string()));
            }
            let _ = ev_tx_r.send(AcpEvent::Exit(None));
        });

        let client = Arc::new(Self {
            pid,
            events: event_tx.downgrade(),
            stdin_tx,
            pending,
            next_id: AtomicU64::new(1),
            disposed,
            child: tokio::sync::Mutex::new(Some(child)),
            session_meta,
        });
        Ok((client, event_rx))
    }

    // Prompt responses and updates travel on separate channels. Wait for all earlier
    // updates before persisting the final text or starting the next queued turn.
    pub async fn drain_updates(&self) {
        if let Some(tx) = self.events.upgrade() {
            let done = Arc::new(tokio::sync::Notify::new());
            if tx.send(AcpEvent::Barrier(done.clone())).is_ok() {
                tokio::select! { _ = done.notified() => {}, _ = tx.closed() => {} }
            }
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn is_running(&self) -> bool {
        !self.disposed.load(Ordering::Relaxed) && !self.stdin_tx.is_closed()
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        if !self.is_running() {
            return Err("ACP client is not running".to_string());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let key = id.to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(key.clone(), tx);

        let line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            })
        );
        if self.stdin_tx.send(line).is_err() {
            self.pending.lock().remove(&key);
            return Err("ACP stdin is closed".to_string());
        }

        if timeout_ms > 0 {
            match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), rx).await {
                Ok(Ok(res)) => res,
                Ok(Err(_)) => Err(format!("ACP request cancelled: {method}")),
                Err(_) => {
                    self.pending.lock().remove(&key);
                    Err(format!("ACP request timeout: {method} ({timeout_ms}ms)"))
                }
            }
        } else {
            rx.await
                .unwrap_or_else(|_| Err(format!("ACP request cancelled: {method}")))
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        if !self.is_running() {
            return;
        }
        let line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params
            })
        );
        let _ = self.stdin_tx.send(line);
    }

    pub async fn initialize(&self, driver: DriverKind) -> Result<Value, String> {
        let codex = driver == DriverKind::Codex;
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                    "subagents": {},
                    "elicitation": { "form": {} },
                    "_meta": {
                        // Reports of background tasks, and of work that the agent begins by itself.
                        "jetbrains": { "air": { "version": 1, "capabilities": ["asyncTasks"] } },
                        // Codex would otherwise leave out what commands print.
                        "terminal_output_delta": codex
                    }
                },
                "clientInfo": {
                    "name": "tavcode-daemon",
                    "version": APP_VERSION
                }
            }),
            30_000,
        )
        .await
    }

    pub async fn session_new(
        &self,
        cwd: &str,
        mcp_servers: Vec<Value>,
    ) -> Result<(String, Value), String> {
        let mut params = json!({
            "cwd": cwd,
            "mcpServers": mcp_servers,
        });
        if let Some(ref meta) = self.session_meta {
            params
                .as_object_mut()
                .unwrap()
                .insert("_meta".to_string(), meta.clone());
        }
        let raw = self.request("session/new", params, 60_000).await?;
        let sid = raw
            .get("sessionId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "ACP session/new did not return a sessionId".to_string())?
            .to_string();
        Ok((sid, raw))
    }

    pub async fn session_load(
        &self,
        session_id: &str,
        cwd: &str,
        mcp_servers: Vec<Value>,
    ) -> Result<Value, String> {
        let mut params = json!({
            "sessionId": session_id,
            "cwd": cwd,
            "mcpServers": mcp_servers,
        });
        if let Some(ref meta) = self.session_meta {
            params
                .as_object_mut()
                .unwrap()
                .insert("_meta".to_string(), meta.clone());
        }
        self.request("session/load", params, 60_000).await
    }

    pub async fn session_set_model(&self, session_id: &str, model_id: &str) -> Result<(), String> {
        let _ = self
            .request(
                "session/set_model",
                json!({ "sessionId": session_id, "modelId": model_id }),
                15_000,
            )
            .await?;
        Ok(())
    }

    pub async fn session_prompt(
        &self,
        session_id: &str,
        prompt: Vec<Value>,
    ) -> Result<Value, String> {
        self.request(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": prompt }),
            0,
        )
        .await
    }

    pub fn session_cancel(&self, session_id: &str) {
        self.notify("session/cancel", json!({ "sessionId": session_id }));
    }

    pub fn respond_permission(&self, rpc_id: Value, outcome: Value) {
        if !self.is_running() {
            return;
        }
        let line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": rpc_id,
                "result": { "outcome": outcome }
            })
        );
        let _ = self.stdin_tx.send(line);
    }

    pub fn respond_form(&self, rpc_id: Value, result: Value) {
        if !self.is_running() {
            return;
        }
        let line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": rpc_id,
                "result": result
            })
        );
        let _ = self.stdin_tx.send(line);
    }

    pub async fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let mut map = self.pending.lock();
            for (_, tx) in map.drain() {
                let _ = tx.send(Err("代理程式已關閉，這次回答沒有完成".to_string()));
            }
        }
        if let Some(pid) = self.pid {
            kill_process_tree(pid).await;
        }
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }
}

fn id_key(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn build_cmd_aware(command: &str, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        let lower = command.to_ascii_lowercase();
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/d").arg("/s").arg("/c").arg(command);
            cmd.args(args);
            return cmd;
        }
    }
    let mut cmd = Command::new(command);
    cmd.args(args);
    cmd
}
