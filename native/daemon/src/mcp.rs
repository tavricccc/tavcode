pub mod access;
mod tools;
mod threads;
mod delegates;
mod html;
mod devices;
mod pending;
mod processes;
mod remote;
mod schedules;
mod search;
mod servers;
mod waits;
mod events;
mod definitions;

use events::*;
use definitions::*;

use access::Caller;
use crate::acp::sessions::{SecretAnswer, SecretWait, SessionManager};
use crate::auth::accepts_token;
use crate::bash_script::prepare_bash;
use crate::db::{DaemonStore, ThreadListFilter};
use crate::git::GitService;
use crate::html_preview::{load_and_prepare_html, preview_html};
use crate::instances::InstanceManager;
use crate::peers::PeerManager;
use crate::processes::ProcessTracker;
use crate::protocol::{CreateThreadInput, SendMessageInput, APP_VERSION};
use crate::types::{DriverSet, ThinkingLevel, ThreadEvent, ThreadStatus};
use crate::usage::UsageProbeService;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

pub struct McpServer {
    store: Arc<DaemonStore>,
    instances: Arc<InstanceManager>,
    sessions: Arc<SessionManager>,
    git: Arc<GitService>,
    tracker: Arc<ProcessTracker>,
    usage: Arc<UsageProbeService>,
    peers: Arc<PeerManager>,
}

const DEFAULT_RANGE_LIMIT: usize = 30;
const DEFAULT_OVERVIEW_LIMIT: usize = 3;
const DEFAULT_RANGE_MAX_BYTES: usize = 12_000;
const DEFAULT_FULL_RANGE_MAX_BYTES: usize = 65_536;
const DEFAULT_OVERVIEW_MAX_BYTES: usize = 8_000;
const DEFAULT_DELEGATE_PROCESS_LIMIT: usize = 3;
const DEFAULT_DELEGATE_PROCESS_MAX_BYTES: usize = 12_000;
const STATUS_LAST_MSG_CHARS: usize = 400;
const OVERVIEW_TEXT_CHARS: usize = 600;
const RANGE_TEXT_CHARS: usize = 1200;
const DELEGATE_TEXT_CHARS: usize = 800;
const THINKING_CHARS: usize = 400;
const TOOL_TITLE_CHARS: usize = 140;
const SCALAR_TEXT_CHARS: usize = 400;

fn truncate_unicode(s: &str, max_chars: usize) -> (String, bool) {
    if max_chars == 0 {
        return if s.is_empty() {
            (String::new(), false)
        } else {
            ("…".to_string(), true)
        };
    }
    let mut iter = s.char_indices();
    for _ in 0..max_chars {
        if iter.next().is_none() {
            return (s.to_string(), false);
        }
    }
    match iter.next() {
        None => (s.to_string(), false),
        Some((byte_idx, _)) => {
            let mut out = String::with_capacity(byte_idx + 3);
            out.push_str(&s[..byte_idx]);
            out.push('…');
            (out, true)
        }
    }
}

fn json_byte_len(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

fn first_non_empty_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(|v| v.as_str()).map(str::trim) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// A trimmed text argument. Empty counts as missing.
fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn tool_result(data: Value, is_error: bool) -> Value {
    let text = match &data {
        Value::String(s) => s.clone(),
        _ => serde_json::to_string(&data).unwrap_or_else(|_| data.to_string()),
    };
    let mut obj = serde_json::Map::new();
    obj.insert(
        "content".to_string(),
        json!([{ "type": "text", "text": text }]),
    );
    if is_error {
        obj.insert("isError".to_string(), Value::Bool(true));
    }
    Value::Object(obj)
}

impl McpServer {
    pub fn new(
        store: Arc<DaemonStore>,
        instances: Arc<InstanceManager>,
        sessions: Arc<SessionManager>,
        git: Arc<GitService>,
        tracker: Arc<ProcessTracker>,
        usage: Arc<UsageProbeService>,
        peers: Arc<PeerManager>,
    ) -> Self {
        Self {
            store,
            instances,
            sessions,
            git,
            tracker,
            usage,
            peers,
        }
    }

    pub fn authenticate(&self, auth_header: Option<&str>) -> Option<Option<String>> {
        let header = auth_header?;
        if header.len() <= 7 || !header[..7].eq_ignore_ascii_case("bearer ") {
            return None;
        }
        let token = header[7..].trim();
        if token.is_empty() {
            return None;
        }
        if let Some(tid) = self.sessions.resolve_caller_thread_id(token) {
            return Some(Some(tid));
        }
        if accepts_token(&self.store, token) {
            return Some(None);
        }
        None
    }

    pub async fn handle_rpc(
        &self,
        body: &Value,
        caller_thread_id: Option<&str>,
        allowed_drivers: DriverSet,
    ) -> Value {
        let id = body.get("id").cloned().unwrap_or(Value::Null);
        let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = body.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "tavcode-mcp", "version": APP_VERSION }
                }
            }),
            "notifications/initialized" | "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": eager_tool_schemas() }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let caller = Caller::from_request(caller_thread_id, &params, allowed_drivers);
                let res = self.call_tool(name, &args, &caller).await;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": res
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32000, "message": format!("Unsupported MCP method: {method}") }
            }),
        }
    }

    async fn call_tool(
        &self,
        name: &str,
        args: &Value,
        caller: &Caller,
    ) -> Value {
        match self.dispatch_tool(name, args, caller).await {
            Ok(v) => v,
            Err(e) => tool_result(json!({ "error": e }), true),
        }
    }

    async fn dispatch_tool(
        &self,
        name: &str,
        args: &Value,
        caller: &Caller,
    ) -> Result<Value, String> {
        if let Some(result) = self.call_on_device(name, args, caller).await {
            return result;
        }
        match name {
            "tool_search" => self.tool_search(args),
            "tool_call" => self.tool_call(args, caller).await,
            "prepare_bash" => self.prepare_bash(args),
            "list_instances" => self.list_instances(caller),
            "thread_list" => self.thread_list(args, caller),
            "thread_read" => self.thread_read(args, caller).await,
            "thread_search" => self.thread_search(args, caller),
            "thread_send" => self.thread_send(args, caller).await,
            "thread_pending" => self.thread_pending(args, caller).await,
            "thread_create" => self.thread_create(args, caller).await,
            "thread_organize" => self.thread_organize(args, caller),
            "delegate_task" => self.delegate_task(args, caller).await,
            "delegate_status" | "task_status" => self.delegate_status(args),
            "delegate_cancel" | "task_cancel" => self.delegate_cancel(args).await,
            "register_background_process" => self.register_background_process(args, caller),
            "html_preview" => self.html_preview(args).await,
            "html_render" => self.html_render(args, caller),
            "request_secret" => self.request_secret(args, caller).await,
            "schedule_task" => self.schedule_task(args, caller),
            "schedule_list" => self.schedule_list(args, caller),
            "schedule_update" => self.schedule_update(args, caller),
            "schedule_run_now" => self.schedule_run_now(args, caller).await,
            "schedule_cancel" => self.schedule_cancel(args),
            "mcp_server_update" => self.mcp_server_update(args, caller).await,
            "wait_for_thread" => self.wait_for_thread(args, caller),
            "wait_for_ci" => self.wait_for_ci(args, caller).await,
            "notify_on_finish" => self.notify_on_finish(args, caller),
            "wait_list" => self.wait_list(caller),
            "wait_cancel" => self.wait_cancel(args, caller),
            "device_list" => self.device_list(args).await,
            "process_list" => self.process_list(args, caller).await,
            "process_stop" => self.process_stop(args, caller).await,
            _ => Ok(tool_result(
                json!({ "error": format!("Unknown tool: {name}") }),
                true,
            )),
        }
    }
}

