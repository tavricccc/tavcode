use crate::acp::sessions::SessionManager;
use crate::auth::accepts_token;
use crate::bash_script::prepare_bash;
use crate::db::{DaemonStore, ThreadListFilter};
use crate::git::{get_image_mime_type, normalize_local_file_path, GitService};
use crate::instances::InstanceManager;
use crate::peers::PeerManager;
use crate::processes::ProcessTracker;
use crate::protocol::{CreateThreadInput, SendMessageInput, APP_VERSION};
use crate::scheduler::compute_next_cron_run;
use crate::types::{CustomMcpServerConfig, RuntimeMode, ThinkingLevel, ThreadEvent, ThreadStatus};
use crate::usage::UsageProbeService;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{Duration, Local, Utc};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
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

fn tool_result(data: Value, is_error: bool) -> Value {
    let text = match &data {
        Value::String(s) => s.clone(),
        _ => serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string()),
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

    pub async fn handle_rpc(&self, body: &Value, caller_thread_id: Option<&str>) -> Value {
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
                let res = self.call_tool(name, &args, caller_thread_id).await;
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
        caller_thread_id: Option<&str>,
    ) -> Value {
        match self.dispatch_tool(name, args, caller_thread_id).await {
            Ok(v) => v,
            Err(e) => tool_result(json!({ "error": e }), true),
        }
    }

    async fn dispatch_tool(
        &self,
        name: &str,
        args: &Value,
        caller_thread_id: Option<&str>,
    ) -> Result<Value, String> {
        match name {
            "tool_search" => {
                let q = args
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let terms: Vec<&str> = q.split_whitespace().collect();
                let matches: Vec<Value> = deferred_tool_defs()
                    .into_iter()
                    .filter(|(schema, keywords)| {
                        if terms.is_empty() {
                            return true;
                        }
                        let hay = format!(
                            "{} {} {}",
                            schema.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                            schema
                                .get("description")
                                .and_then(|v| v.as_str())
                                .unwrap_or(""),
                            keywords
                        )
                        .to_ascii_lowercase();
                        terms.iter().any(|t| hay.contains(t))
                    })
                    .map(|(schema, _)| schema)
                    .collect();
                Ok(tool_result(json!({ "tools": matches }), false))
            }
            "tool_call" => {
                let target = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if target.is_empty() || target == "tool_call" {
                    return Ok(tool_result(
                        json!({ "error": "Valid target tool name is required" }),
                        true,
                    ));
                }
                let inner_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                Box::pin(self.dispatch_tool(target, &inner_args, caller_thread_id)).await
            }
            "prepare_bash" => {
                let cmd = args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "command is required".to_string())?;
                let (file, run_cmd) = prepare_bash(cmd, None)?;
                Ok(tool_result(
                    json!({ "file": file.to_string_lossy(), "command": run_cmd }),
                    false,
                ))
            }
            "list_instances" => {
                let usage_by_id: HashMap<String, _> = self
                    .usage
                    .list_cached()
                    .into_iter()
                    .map(|u| (u.provider_instance_id.clone(), u))
                    .collect();
                let data: Vec<Value> = self
                    .instances
                    .list()
                    .into_iter()
                    .map(|inst| {
                        let u = usage_by_id.get(&inst.id);
                        json!({
                            "id": inst.id,
                            "name": inst.name,
                            "displayName": inst.display_name,
                            "badge": inst.badge,
                            "driver": inst.driver,
                            "enabled": inst.enabled,
                            "configMode": inst.config_mode,
                            "defaultModel": inst.default_model,
                            "models": inst.models.unwrap_or_default(),
                            "usage": u,
                        })
                    })
                    .collect();
                Ok(tool_result(json!({ "instances": data }), false))
            }
            "thread_list" => {
                let include_settled = args
                    .get("includeSettled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let threads: Vec<Value> = self
                    .store
                    .list_threads(&ThreadListFilter {
                        project_id: args
                            .get("projectId")
                            .and_then(|v| v.as_str())
                            .map(String::from),
                        environment_id: args
                            .get("environmentId")
                            .and_then(|v| v.as_str())
                            .map(String::from),
                        status: args
                            .get("status")
                            .and_then(|v| v.as_str())
                            .and_then(ThreadStatus::from_str_opt),
                        parent_thread_id: None,
                        limit: Some(
                            args.get("limit")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(50) as usize,
                        ),
                    })
                    .into_iter()
                    .filter(|t| include_settled || !t.settled)
                    .map(|t| {
                        json!({
                            "id": t.id,
                            "title": t.title,
                            "status": t.status,
                            "settled": t.settled,
                            "environmentId": t.environment_id,
                            "environmentName": t.environment_name,
                            "projectId": t.project_id,
                            "projectName": t.project_name,
                            "parentThreadId": t.parent_thread_id,
                            "providerInstanceName": t.provider_instance_name,
                            "model": t.model,
                            "branch": t.branch,
                            "diffAdded": t.diff_added,
                            "diffRemoved": t.diff_removed,
                            "activeSubagents": t.active_subagents,
                            "totalSubagents": t.total_subagents,
                            "updatedAt": t.updated_at,
                        })
                    })
                    .collect();
                Ok(tool_result(json!({ "threads": threads }), false))
            }
            "thread_read" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId is required".to_string())?;

                let local_env = self.store.get_environment_id();
                if let Some(req_env) = args
                    .get("environmentId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != local_env)
                {
                    let mut fwd = args.clone();
                    if let Some(obj) = fwd.as_object_mut() {
                        obj.remove("environmentId");
                    }
                    return self.peers.forward_mcp_tool_call(req_env, "thread_read", &fwd).await;
                }

                let Some(thread) = self.store.get_thread(tid) else {
                    return Ok(tool_result(
                        json!({ "error": format!("Thread \"{tid}\" not found") }),
                        true,
                    ));
                };
                let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("overview");
                let include_tools = args
                    .get("includeTools")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let include_thinking = args
                    .get("includeThinking")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let stats = self.store.get_thread_summary_stats(&thread.id);

                if mode == "range" {
                    let limit = args
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(50)
                        .min(200) as usize;
                    let raw_limit = if include_tools && include_thinking {
                        limit
                    } else {
                        (limit * 4).min(500)
                    };
                    let after_seq = args.get("afterSeq").and_then(|v| v.as_i64()).unwrap_or(0);
                    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let raw = self
                        .store
                        .get_thread_events(&thread.id, after_seq, raw_limit, offset);
                    let events: Vec<_> = filter_readable(raw, include_tools, include_thinking)
                        .into_iter()
                        .take(limit)
                        .collect();
                    return Ok(tool_result(
                        json!({
                            "mode": "range",
                            "threadId": thread.id,
                            "title": thread.title,
                            "totalEvents": stats.total_events,
                            "includeTools": include_tools,
                            "includeThinking": include_thinking,
                            "events": events,
                        }),
                        false,
                    ));
                }

                let children: Vec<Value> = self
                    .store
                    .list_child_threads(&thread.id)
                    .into_iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "title": c.title,
                            "status": c.status,
                            "providerInstanceName": c.provider_instance_name,
                            "model": c.model,
                            "updatedAt": c.updated_at,
                        })
                    })
                    .collect();
                let work_dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
                let diff = self
                    .git
                    .get_diff_summary(work_dir, thread.base_commit.as_deref())
                    .await;
                let raw_recent = self
                    .store
                    .get_recent_thread_events(&thread.id, if include_tools { 24 } else { 80 });
                let filtered = filter_readable(raw_recent, include_tools, include_thinking);
                let recent_events: Vec<Value> = filtered
                    .into_iter()
                    .rev()
                    .take(12)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .map(|e| {
                        let payload = if e.kind == "assistant_message" || e.kind == "user_message" {
                            let c = e
                                .payload
                                .get("content")
                                .and_then(|v| v.as_str())
                                .map(|s| s.chars().take(800).collect::<String>());
                            json!({ "content": c })
                        } else {
                            e.payload
                        };
                        json!({
                            "seq": e.seq,
                            "kind": e.kind,
                            "payload": payload,
                            "createdAt": e.created_at,
                        })
                    })
                    .collect();

                Ok(tool_result(
                    json!({
                        "mode": "overview",
                        "thread": {
                            "id": thread.id,
                            "title": thread.title,
                            "status": thread.status,
                            "cwd": thread.cwd,
                            "worktreePath": thread.worktree_path,
                            "branch": diff.branch.or(thread.branch),
                            "parentThreadId": thread.parent_thread_id,
                            "providerInstanceName": thread.provider_instance_name,
                            "providerDriver": thread.provider_driver,
                            "model": thread.model,
                            "thinkingLevel": thread.thinking_level,
                            "runtimeMode": thread.runtime_mode,
                        },
                        "diffSummary": {
                            "added": if diff.source != "unavailable" { diff.added } else { thread.diff_added },
                            "removed": if diff.source != "unavailable" { diff.removed } else { thread.diff_removed },
                            "changedFiles": diff.files,
                        },
                        "stats": stats,
                        "subagents": children,
                        "recentEvents": recent_events,
                    }),
                    false,
                ))
            }
            "thread_search" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId and query are required".to_string())?;
                let q = args
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId and query are required".to_string())?;
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(25) as usize;
                let matches = self.store.search_thread_events(tid, q, limit);
                Ok(tool_result(
                    json!({
                        "threadId": tid,
                        "query": q,
                        "count": matches.len(),
                        "matches": matches,
                    }),
                    false,
                ))
            }
            "thread_send" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId and message are required".to_string())?;
                let msg = args
                    .get("message")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "threadId and message are required".to_string())?;
                let mode = if args.get("mode").and_then(|v| v.as_str()) == Some("steer") {
                    "steer"
                } else {
                    "queue"
                };
                let res = self
                    .sessions
                    .send_message(
                        tid,
                        SendMessageInput {
                            content: msg.to_string(),
                            expected_selection: None,
                            attachments: None,
                            model: None,
                            thinking_level: None,
                            runtime_mode: None,
                            provider_instance_id: None,
                            mode: Some(mode.to_string()),
                        },
                    )
                    .await?;
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "threadId": res.thread.id,
                        "status": res.thread.status,
                        "queued": res.queued,
                    }),
                    false,
                ))
            }
            "thread_create" => {
                let local_env = self.store.get_environment_id();
                if let Some(req_env) = args
                    .get("environment")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != local_env)
                {
                    let mut fwd = args.clone();
                    if let Some(obj) = fwd.as_object_mut() {
                        obj.remove("environment");
                    }
                    return self
                        .peers
                        .forward_mcp_tool_call(req_env, "thread_create", &fwd)
                        .await;
                }
                let caller = caller_thread_id.and_then(|id| self.store.get_thread(id));
                let req_inst = args
                    .get("instance")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let inst = match req_inst {
                    Some(name) => self
                        .instances
                        .get(name)
                        .ok_or_else(|| format!("Provider instance \"{name}\" not found"))?,
                    None => caller
                        .as_ref()
                        .and_then(|c| self.instances.get(&c.provider_instance_id))
                        .or_else(|| self.instances.list().into_iter().find(|i| i.enabled))
                        .or_else(|| self.instances.list().into_iter().next())
                        .ok_or_else(|| "No provider instance available".to_string())?,
                };
                let prompt = args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let cwd = args
                    .get("cwd")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .or_else(|| caller.as_ref().map(|c| c.cwd.clone()))
                    .unwrap_or_else(|| {
                        std::env::current_dir()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|_| ".".to_string())
                    });
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .or_else(|| prompt.as_ref().map(|p| p.chars().take(64).collect()))
                    .unwrap_or_else(|| "新對話".to_string());
                let created = self
                    .sessions
                    .create_thread(CreateThreadInput {
                        environment_id: None,
                        project_id: caller.as_ref().and_then(|c| c.project_id.clone()),
                        parent_thread_id: None,
                        title: Some(title),
                        cwd,
                        isolation: Some(
                            if args.get("isolation").and_then(|v| v.as_str()) == Some("worktree") {
                                "worktree".to_string()
                            } else {
                                "shared".to_string()
                            },
                        ),
                        provider_instance_id: inst.id,
                        model: args.get("model").and_then(|v| v.as_str()).map(String::from),
                        thinking_level: args
                            .get("thinkingLevel")
                            .and_then(|v| v.as_str())
                            .and_then(ThinkingLevel::from_str_opt),
                        runtime_mode: args
                            .get("runtimeMode")
                            .and_then(|v| v.as_str())
                            .and_then(RuntimeMode::from_str_opt),
                        initial_prompt: prompt,
                        attachments: None,
                        auto_pull: None,
                    })
                    .await?;
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "threadId": created.id,
                        "parentThreadId": created.parent_thread_id,
                        "title": created.title,
                        "providerInstanceName": created.provider_instance_name,
                        "model": created.model,
                        "cwd": created.cwd,
                        "worktreePath": created.worktree_path,
                        "branch": created.branch,
                        "status": created.status,
                    }),
                    false,
                ))
            }
            "thread_organize" => {
                let action = args
                    .get("action")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "action is required".to_string())?;
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(caller_thread_id)
                    .ok_or_else(|| "threadId is required".to_string())?;
                let title = args.get("title").and_then(|v| v.as_str());
                match self.sessions.organize_thread(tid, action, title)? {
                    Some(u) => Ok(tool_result(
                        json!({
                            "ok": true,
                            "threadId": u.id,
                            "title": u.title,
                            "settled": u.settled,
                        }),
                        false,
                    )),
                    None => Ok(tool_result(
                        json!({ "error": format!("Thread \"{tid}\" not found") }),
                        true,
                    )),
                }
            }
            "delegate_task" => {
                let local_env = self.store.get_environment_id();
                if let Some(req_env) = args
                    .get("environment")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != local_env)
                {
                    let mut fwd = args.clone();
                    if let Some(obj) = fwd.as_object_mut() {
                        obj.remove("environment");
                    }
                    return self
                        .peers
                        .forward_mcp_tool_call(req_env, "delegate_task", &fwd)
                        .await;
                }
                let inst_ref = args
                    .get("instance")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "instance and task are required".to_string())?;
                let task = args
                    .get("task")
                    .or_else(|| args.get("prompt"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "instance and task are required".to_string())?;
                let inst = self
                    .instances
                    .get(inst_ref)
                    .ok_or_else(|| format!("Provider instance \"{inst_ref}\" not found"))?;
                let caller = caller_thread_id.and_then(|id| self.store.get_thread(id));
                let cwd = args
                    .get("cwd")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .or_else(|| {
                        caller
                            .as_ref()
                            .map(|c| c.worktree_path.clone().unwrap_or_else(|| c.cwd.clone()))
                    })
                    .unwrap_or_else(|| {
                        std::env::current_dir()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|_| ".".to_string())
                    });
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| task.chars().take(64).collect());
                let child = self
                    .sessions
                    .create_thread(CreateThreadInput {
                        environment_id: None,
                        project_id: caller.as_ref().and_then(|c| c.project_id.clone()),
                        parent_thread_id: caller_thread_id.map(String::from),
                        title: Some(title),
                        cwd,
                        isolation: Some(
                            if args.get("isolation").and_then(|v| v.as_str()) == Some("worktree") {
                                "worktree".to_string()
                            } else {
                                "shared".to_string()
                            },
                        ),
                        provider_instance_id: inst.id,
                        model: args.get("model").and_then(|v| v.as_str()).map(String::from),
                        thinking_level: args
                            .get("thinkingLevel")
                            .and_then(|v| v.as_str())
                            .and_then(ThinkingLevel::from_str_opt),
                        runtime_mode: args
                            .get("runtimeMode")
                            .and_then(|v| v.as_str())
                            .and_then(RuntimeMode::from_str_opt),
                        initial_prompt: Some(task.to_string()),
                        attachments: None,
                        auto_pull: None,
                    })
                    .await?;
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "childThreadId": child.id,
                        "parentThreadId": child.parent_thread_id,
                        "providerInstanceName": child.provider_instance_name,
                        "model": child.model,
                        "cwd": child.cwd,
                        "worktreePath": child.worktree_path,
                        "branch": child.branch,
                        "status": child.status,
                    }),
                    false,
                ))
            }
            "delegate_status" | "task_status" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId is required".to_string())?;
                let Some(thread) = self.store.get_thread(tid) else {
                    return Ok(tool_result(
                        json!({ "error": format!("Thread \"{tid}\" not found") }),
                        true,
                    ));
                };
                let include_process = args
                    .get("includeProcess")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let include_tools = args
                    .get("includeTools")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let recent = self.store.get_recent_thread_events(tid, 80);
                let last_msg = recent
                    .iter()
                    .rev()
                    .find(|e| e.kind == "assistant_message")
                    .and_then(|e| e.payload.get("content"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let mut base = json!({
                    "threadId": thread.id,
                    "title": thread.title,
                    "status": thread.status,
                    "providerInstanceName": thread.provider_instance_name,
                    "model": thread.model,
                    "diffAdded": thread.diff_added,
                    "diffRemoved": thread.diff_removed,
                    "lastMessage": last_msg,
                    "updatedAt": thread.updated_at,
                });
                if include_process || include_tools {
                    let filtered = filter_readable(recent, include_tools, include_tools);
                    let proc_events: Vec<Value> = filtered
                        .into_iter()
                        .rev()
                        .take(30)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .map(|e| {
                            let payload =
                                if e.kind == "assistant_message" || e.kind == "user_message" {
                                    let c = e
                                        .payload
                                        .get("content")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.chars().take(1200).collect::<String>());
                                    json!({ "content": c })
                                } else {
                                    e.payload
                                };
                            json!({
                                "seq": e.seq,
                                "kind": e.kind,
                                "payload": payload,
                                "createdAt": e.created_at,
                            })
                        })
                        .collect();
                    base.as_object_mut()
                        .unwrap()
                        .insert("process".to_string(), Value::Array(proc_events));
                }
                Ok(tool_result(base, false))
            }
            "delegate_cancel" | "task_cancel" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "threadId is required".to_string())?;
                match self.sessions.stop_session(tid, "由父對話取消").await {
                    Some(t) => Ok(tool_result(
                        json!({ "ok": true, "threadId": t.id, "status": t.status }),
                        false,
                    )),
                    None => Ok(tool_result(
                        json!({ "error": format!("Thread \"{tid}\" not found") }),
                        true,
                    )),
                }
            }
            "register_background_process" => {
                let pid = args
                    .get("pid")
                    .and_then(|v| v.as_u64())
                    .filter(|&p| p > 0)
                    .ok_or_else(|| "Valid integer pid and non-empty label are required".to_string())?
                    as u32;
                let label = args
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "Valid integer pid and non-empty label are required".to_string())?;
                let mut ports = Vec::new();
                if let Some(p) = args.get("port").and_then(|v| v.as_u64()) {
                    ports.push(p as u16);
                }
                if let Some(arr) = args.get("ports").and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(p) = item.as_u64() {
                            ports.push(p as u16);
                        }
                    }
                }
                let caller = caller_thread_id.and_then(|id| self.store.get_thread(id));
                let cwd = args
                    .get("cwd")
                    .and_then(|v| v.as_str())
                    .or_else(|| caller.as_ref().map(|c| c.cwd.as_str()));
                let proc = self.tracker.register_background_process(
                    pid,
                    label,
                    caller_thread_id,
                    ports,
                    None,
                    cwd,
                );
                Ok(tool_result(json!({ "ok": true, "process": proc }), false))
            }
            "html_preview" => {
                let width = args
                    .get("width")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(728)
                    .clamp(240, 1600);
                let html = load_and_prepare_html(
                    args.get("path").and_then(|v| v.as_str()),
                    args.get("html").and_then(|v| v.as_str()),
                )?;
                let approx_height = (html.lines().count() as u64 * 18).clamp(240, 1200);
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "contentHeight": approx_height,
                        "width": width,
                        "console": [],
                        "note": "HTML prepared and validated with inline local images."
                    }),
                    false,
                ))
            }
            "html_render" => {
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "title is required".to_string())?;
                let height = args
                    .get("height")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(420.0)
                    .round()
                    .clamp(80.0, 2000.0) as u64;
                let html = load_and_prepare_html(
                    args.get("path").and_then(|v| v.as_str()),
                    args.get("html").and_then(|v| v.as_str()),
                )?;
                let tid = caller_thread_id.ok_or_else(|| {
                    "html_render must be called from an active thread session".to_string()
                })?;
                let ev = self.sessions.emit_custom_event(
                    tid,
                    "html_render",
                    json!({ "title": title, "height": height, "html": html }),
                );
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "eventId": ev.id,
                        "threadId": tid,
                        "title": title,
                        "height": height,
                    }),
                    false,
                ))
            }
            "request_secret" => {
                let tid = caller_thread_id.ok_or_else(|| {
                    "request_secret must be called from an active thread session".to_string()
                })?;
                let label = args
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "label is required".to_string())?;
                let reason = args.get("reason").and_then(|v| v.as_str());
                let delivery = if args.get("delivery").and_then(|v| v.as_str()) == Some("file") {
                    "file"
                } else {
                    "value"
                };
                let timeout_secs = args
                    .get("timeoutSeconds")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(300)
                    .clamp(15, 900);
                let (req_id, rx) = self.sessions.request_secret(tid, label, reason);
                let val =
                    tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), rx)
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten();
                match val {
                    Some(secret) if delivery == "file" => {
                        let file = std::env::temp_dir()
                            .join(format!("tavcode-secret-{}.txt", Uuid::new_v4().simple()));
                        std::fs::write(&file, &secret).map_err(|e| e.to_string())?;
                        Ok(tool_result(
                            json!({
                                "ok": true,
                                "requestId": req_id,
                                "delivery": "file",
                                "path": file.to_string_lossy(),
                            }),
                            false,
                        ))
                    }
                    Some(secret) => Ok(tool_result(
                        json!({
                            "ok": true,
                            "requestId": req_id,
                            "delivery": "value",
                            "value": secret,
                        }),
                        false,
                    )),
                    None => Ok(tool_result(
                        json!({ "ok": false, "requestId": req_id, "cancelled": true }),
                        false,
                    )),
                }
            }
            "schedule_task" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(caller_thread_id)
                    .ok_or_else(|| "threadId is required".to_string())?;
                let prompt = args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "prompt is required".to_string())?;
                let delay = args.get("delaySeconds").and_then(|v| v.as_i64());
                let cron = args
                    .get("cron")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if delay.is_some() && cron.is_some() {
                    return Err("Specify either delaySeconds or cron, not both".to_string());
                }
                if delay.is_none() && cron.is_none() {
                    return Err("Either delaySeconds or cron is required".to_string());
                }
                let run_at = if let Some(expr) = cron {
                    compute_next_cron_run(expr, Local::now())
                        .ok_or_else(|| format!("Invalid 5-field cron expression: {expr}"))?
                        .with_timezone(&Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                } else {
                    let clamped = delay.unwrap().clamp(5, 30 * 86400);
                    (Utc::now() + Duration::seconds(clamped))
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                };
                let max_runs = args
                    .get("maxRuns")
                    .and_then(|v| v.as_i64())
                    .filter(|&n| n > 0)
                    .or_else(|| if cron.is_some() { None } else { Some(1) });
                let task = self
                    .store
                    .create_scheduled_task(tid, prompt, &run_at, cron, max_runs);
                Ok(tool_result(json!({ "ok": true, "task": task }), false))
            }
            "schedule_list" => {
                let tid = args
                    .get("threadId")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(caller_thread_id);
                let include_inactive = args
                    .get("includeInactive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let tasks = self.store.list_scheduled_tasks(tid, !include_inactive);
                Ok(tool_result(json!({ "tasks": tasks }), false))
            }
            "schedule_cancel" => {
                let task_id = args
                    .get("taskId")
                    .or_else(|| args.get("id"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "taskId is required".to_string())?;
                let ok = self.store.cancel_scheduled_task(task_id);
                Ok(tool_result(json!({ "ok": ok, "taskId": task_id }), false))
            }
            "mcp_server_update" => {
                let action = args
                    .get("action")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if action == "list" {
                    return Ok(tool_result(
                        json!({ "servers": self.store.get_custom_mcp_servers() }),
                        false,
                    ));
                }
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "name is required".to_string())?;
                if action == "remove" {
                    let servers = self.store.remove_custom_mcp_server(name);
                    return Ok(tool_result(
                        json!({ "ok": true, "removed": name, "servers": servers }),
                        false,
                    ));
                }
                if action == "upsert" {
                    let server_type = match args.get("type").and_then(|v| v.as_str()) {
                        Some("sse") => "sse",
                        Some("stdio") => "stdio",
                        _ => "http",
                    };
                    let cfg = CustomMcpServerConfig {
                        name: name.to_string(),
                        server_type: server_type.to_string(),
                        url: args
                            .get("url")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string()),
                        headers: args
                            .get("headers")
                            .and_then(|v| serde_json::from_value(v.clone()).ok()),
                        command: args
                            .get("command")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string()),
                        args: args
                            .get("args")
                            .and_then(|v| serde_json::from_value(v.clone()).ok()),
                        env: args
                            .get("env")
                            .and_then(|v| serde_json::from_value(v.clone()).ok()),
                        enabled: Some(args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true)),
                    };
                    if (server_type == "http" || server_type == "sse")
                        && cfg.url.as_deref().unwrap_or("").is_empty()
                    {
                        return Err("url is required for http/sse MCP server".to_string());
                    }
                    if server_type == "stdio" && cfg.command.as_deref().unwrap_or("").is_empty() {
                        return Err("command is required for stdio MCP server".to_string());
                    }
                    let servers = self.store.upsert_custom_mcp_server(cfg.clone())?;
                    return Ok(tool_result(
                        json!({ "ok": true, "server": cfg, "servers": servers }),
                        false,
                    ));
                }
                Err(format!("Unsupported action: {action}"))
            }
            _ => Ok(tool_result(
                json!({ "error": format!("Unknown tool: {name}") }),
                true,
            )),
        }
    }
}

fn filter_readable(
    events: Vec<ThreadEvent>,
    include_tools: bool,
    include_thinking: bool,
) -> Vec<ThreadEvent> {
    events
        .into_iter()
        .filter(|e| {
            if e.kind == "assistant_delta" {
                return false;
            }
            if !include_tools
                && matches!(e.kind.as_str(), "tool_call" | "tool_update" | "plan")
            {
                return false;
            }
            if !include_thinking && e.kind == "thinking_delta" {
                return false;
            }
            true
        })
        .collect()
}

pub fn load_and_prepare_html(path: Option<&str>, html: Option<&str>) -> Result<String, String> {
    let raw = if let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) {
        std::fs::read_to_string(p).map_err(|e| format!("Failed to read HTML file \"{p}\": {e}"))?
    } else if let Some(h) = html.filter(|s| !s.trim().is_empty()) {
        h.to_string()
    } else {
        return Err("Either path or html is required".to_string());
    };
    Ok(inline_local_images(&raw))
}

fn inline_local_images(html: &str) -> String {
    static IMG_RE: OnceLock<Regex> = OnceLock::new();
    let re = IMG_RE.get_or_init(|| {
        Regex::new(r#"(?i)(<img\b[^>]*\bsrc\s*=\s*["'])([^"']+)(["'])"#).unwrap()
    });
    re.replace_all(html, |caps: &regex::Captures| {
        let prefix = &caps[1];
        let src = &caps[2];
        let suffix = &caps[3];
        if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
            return caps[0].to_string();
        }
        if let Some(local) = normalize_local_file_path(src) {
            if let Some(mime) = get_image_mime_type(&local) {
                if let Ok(meta) = std::fs::metadata(&local) {
                    if meta.len() <= 5 * 1024 * 1024 {
                        if let Ok(bytes) = std::fs::read(Path::new(&local)) {
                            return format!(
                                "{prefix}data:{mime};base64,{}{suffix}",
                                STANDARD.encode(bytes)
                            );
                        }
                    }
                }
            }
        }
        caps[0].to_string()
    })
    .into_owned()
}

fn eager_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "list_instances",
            "description": "List provider instances, models, and cached usage.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "delegate_task",
            "description": "Spawn a child subagent on a provider instance (isolation: shared|worktree).",
            "inputSchema": {
                "type": "object",
                "required": ["instance", "task"],
                "properties": {
                    "instance": { "type": "string" },
                    "task": { "type": "string" },
                    "title": { "type": "string" },
                    "cwd": { "type": "string" },
                    "model": { "type": "string" },
                    "thinkingLevel": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                    "runtimeMode": { "type": "string", "enum": ["approval-required", "auto-accept-edits", "auto", "full-access"] },
                    "isolation": { "type": "string", "enum": ["shared", "worktree"] },
                    "environment": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delegate_status",
            "description": "Read status and final report of a delegated child thread. Default returns final report only; set includeProcess=true for text-only process or includeTools=true to include tool calls/thinking.",
            "inputSchema": {
                "type": "object",
                "required": ["threadId"],
                "properties": {
                    "threadId": { "type": "string" },
                    "includeProcess": { "type": "boolean" },
                    "includeTools": { "type": "boolean" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delegate_cancel",
            "description": "Stop a delegated child thread and its process tree.",
            "inputSchema": {
                "type": "object",
                "required": ["threadId"],
                "properties": { "threadId": { "type": "string" } },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "tool_search",
            "description": "Find deferred tavcode tools by name/purpose: thread_* (create/read/list/search/send/organize/settle), html_preview, html_render, prepare_bash, request_secret, schedule_* (task/list/cancel), mcp_server_update, register_background_process.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": { "query": { "type": "string" } },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "tool_call",
            "description": "Invoke any deferred tavcode tool by exact name (use tool_search first for schema).",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "arguments": { "type": "object" }
                },
                "additionalProperties": false
            }
        }),
    ]
}

fn deferred_tool_defs() -> Vec<(Value, &'static str)> {
    vec![
        (
            json!({
                "name": "prepare_bash",
                "description": "Stage a long or backslash-sensitive Git Bash script without executing it.",
                "inputSchema": { "type": "object", "required": ["command"], "properties": { "command": { "type": "string" } }, "additionalProperties": false }
            }),
            "bash script prepare",
        ),
        (
            json!({
                "name": "thread_create",
                "description": "Create an independent top-level thread (NOT a subagent) for handoff or starting separate work.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "prompt": { "type": "string" },
                        "instance": { "type": "string" },
                        "model": { "type": "string" },
                        "thinkingLevel": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                        "runtimeMode": { "type": "string", "enum": ["approval-required", "auto-accept-edits", "auto", "full-access"] },
                        "cwd": { "type": "string" },
                        "isolation": { "type": "string", "enum": ["shared", "worktree"] },
                        "environment": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread create launch new handoff 開新對話 接續",
        ),
        (
            json!({
                "name": "thread_list",
                "description": "List threads filtered by project, environment, status, or settled state.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "projectId": { "type": "string" },
                        "environmentId": { "type": "string" },
                        "status": { "type": "string" },
                        "includeSettled": { "type": "boolean" },
                        "limit": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread list settle archive",
        ),
        (
            json!({
                "name": "thread_read",
                "description": "Read a thread by ID (thr_...). mode: 'overview' or 'range'.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "environmentId": { "type": "string" },
                        "mode": { "type": "string", "enum": ["overview", "range"] },
                        "afterSeq": { "type": "number" },
                        "offset": { "type": "number" },
                        "limit": { "type": "number" },
                        "includeTools": { "type": "boolean" },
                        "includeThinking": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread read context history",
        ),
        (
            json!({
                "name": "thread_search",
                "description": "Keyword search inside a thread's persisted events.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId", "query"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "query": { "type": "string" },
                        "limit": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread search grep",
        ),
        (
            json!({
                "name": "thread_send",
                "description": "Send a prompt to another thread or wake a finished subagent.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId", "message"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "message": { "type": "string" },
                        "mode": { "type": "string", "enum": ["queue", "steer"] }
                    },
                    "additionalProperties": false
                }
            }),
            "thread send message",
        ),
        (
            json!({
                "name": "thread_organize",
                "description": "Organize a thread: settle, unsettle, or rename.",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "action": { "type": "string", "enum": ["settle", "unsettle", "rename"] },
                        "title": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread organize settle unsettle archive rename 結案",
        ),
        (
            json!({
                "name": "html_preview",
                "description": "Preview self-contained HTML before html_render.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "html": { "type": "string" },
                        "width": { "type": "number" },
                        "appearance": { "type": "string", "enum": ["light", "dark"] }
                    },
                    "additionalProperties": false
                }
            }),
            "html preview chart visual render",
        ),
        (
            json!({
                "name": "html_render",
                "description": "Render finished HTML inline in the conversation.",
                "inputSchema": {
                    "type": "object",
                    "required": ["title", "height"],
                    "properties": {
                        "path": { "type": "string" },
                        "html": { "type": "string" },
                        "title": { "type": "string" },
                        "height": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "html render chart visual preview",
        ),
        (
            json!({
                "name": "request_secret",
                "description": "Ask the user for a password, token, PIN, or sudo secret via a masked UI prompt.",
                "inputSchema": {
                    "type": "object",
                    "required": ["label"],
                    "properties": {
                        "label": { "type": "string" },
                        "reason": { "type": "string" },
                        "delivery": { "type": "string", "enum": ["value", "file"] },
                        "timeoutSeconds": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "secret password token sudo pin auth 密鑰",
        ),
        (
            json!({
                "name": "schedule_task",
                "description": "Schedule a one-shot (delaySeconds) or recurring (5-field cron) prompt.",
                "inputSchema": {
                    "type": "object",
                    "required": ["prompt"],
                    "properties": {
                        "prompt": { "type": "string" },
                        "delaySeconds": { "type": "number" },
                        "cron": { "type": "string" },
                        "maxRuns": { "type": "number" },
                        "threadId": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "schedule cron timer remind 排程",
        ),
        (
            json!({
                "name": "schedule_list",
                "description": "List active scheduled tasks.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "threadId": { "type": "string" },
                        "includeInactive": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }),
            "schedule list cron timer",
        ),
        (
            json!({
                "name": "schedule_cancel",
                "description": "Cancel an active scheduled task by ID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["taskId"],
                    "properties": { "taskId": { "type": "string" } },
                    "additionalProperties": false
                }
            }),
            "schedule cancel delete cron timer",
        ),
        (
            json!({
                "name": "mcp_server_update",
                "description": "Manage shared MCP servers: action 'list', 'upsert', or 'remove'.",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "action": { "type": "string", "enum": ["list", "upsert", "remove"] },
                        "name": { "type": "string" },
                        "type": { "type": "string", "enum": ["http", "sse", "stdio"] },
                        "url": { "type": "string" },
                        "headers": { "type": "array" },
                        "command": { "type": "string" },
                        "args": { "type": "array" },
                        "env": { "type": "array" },
                        "enabled": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }),
            "mcp server plugin tool",
        ),
        (
            json!({
                "name": "register_background_process",
                "description": "Register a detached background process (e.g. dev server) in the Processes panel.",
                "inputSchema": {
                    "type": "object",
                    "required": ["pid", "label"],
                    "properties": {
                        "pid": { "type": "number" },
                        "label": { "type": "string" },
                        "port": { "type": "number" },
                        "cwd": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "process background pid server",
        ),
    ]
}
