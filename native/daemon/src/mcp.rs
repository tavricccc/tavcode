use crate::acp::sessions::SessionManager;
use crate::auth::accepts_token;
use crate::bash_script::prepare_bash;
use crate::db::{DaemonStore, ThreadListFilter};
use crate::git::GitService;
use crate::html_preview::{load_and_prepare_html, preview_html};
use crate::instances::InstanceManager;
use crate::peers::PeerManager;
use crate::processes::ProcessTracker;
use crate::protocol::{CreateThreadInput, SendMessageInput, APP_VERSION};
use crate::scheduler::compute_next_cron_run;
use crate::types::{CustomMcpServerConfig, RuntimeMode, ThinkingLevel, ThreadEvent, ThreadStatus};
use crate::usage::UsageProbeService;
use chrono::{Duration, Local, Utc};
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

const BULKY_TOOL_KEYS: &[&str] = &[
    "rawInput",
    "args",
    "input",
    "rawOutput",
    "output",
    "content",
    "_meta",
    "diff",
    "patch",
    "changes",
];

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

fn compact_tool_payload(payload: &Value) -> (Value, bool) {
    let mut out = serde_json::Map::new();
    let mut truncated = false;
    let Some(obj) = payload.as_object() else {
        return (Value::Object(out), false);
    };

    if let Some(id) = first_non_empty_str(obj, &["toolCallId", "callId", "id"]) {
        out.insert("toolCallId".to_string(), Value::String(id.to_string()));
    }
    if let Some(name) = first_non_empty_str(obj, &["name", "toolName", "tool", "kind"]) {
        out.insert("name".to_string(), Value::String(name.to_string()));
    }
    if let Some(status) = obj.get("status").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.insert("status".to_string(), Value::String(status.to_string()));
    }
    if let Some(title) = obj.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let (t, trunc) = truncate_unicode(title, TOOL_TITLE_CHARS);
        out.insert("title".to_string(), Value::String(t));
        if trunc {
            truncated = true;
        }
    }
    if let Some(locs) = obj.get("locations").and_then(|v| v.as_array()) {
        if !locs.is_empty() {
            let mut paths = Vec::new();
            for loc in locs {
                if paths.len() >= 3 {
                    break;
                }
                let p = loc
                    .as_str()
                    .or_else(|| loc.get("path").and_then(|v| v.as_str()))
                    .unwrap_or("");
                if !p.is_empty() {
                    let (tp, trunc) = truncate_unicode(p, 160);
                    paths.push(Value::String(tp));
                    if trunc {
                        truncated = true;
                    }
                }
            }
            if !paths.is_empty() {
                out.insert("locations".to_string(), Value::Array(paths));
            }
            if locs.len() > 3 {
                truncated = true;
            }
        }
    }
    if !truncated {
        for key in BULKY_TOOL_KEYS {
            if let Some(v) = obj.get(*key) {
                if !v.is_null() {
                    truncated = true;
                    break;
                }
            }
        }
    }
    (Value::Object(out), truncated)
}

fn compact_generic_payload(payload: &Value) -> (Value, bool) {
    let mut out = serde_json::Map::new();
    let mut truncated = false;
    if let Some(obj) = payload.as_object() {
        for (k, v) in obj {
            match v {
                Value::Null => {}
                Value::String(s) => {
                    let (t, trunc) = truncate_unicode(s, SCALAR_TEXT_CHARS);
                    out.insert(k.clone(), Value::String(t));
                    if trunc {
                        truncated = true;
                    }
                }
                Value::Number(_) | Value::Bool(_) => {
                    out.insert(k.clone(), v.clone());
                }
                _ => {
                    truncated = true;
                }
            }
        }
    }
    (Value::Object(out), truncated)
}

fn compact_event(e: &ThreadEvent, text_max_chars: usize) -> (Value, bool) {
    let mut truncated = false;
    let payload = match e.kind.as_str() {
        "user_message" | "assistant_message" => {
            let mut map = serde_json::Map::new();
            if let Some(content) = e.payload.get("content") {
                if let Some(s) = content.as_str() {
                    let (t, trunc) = truncate_unicode(s, text_max_chars);
                    map.insert("content".to_string(), Value::String(t));
                    truncated = trunc;
                } else {
                    map.insert("content".to_string(), content.clone());
                }
            }
            if let Some(atts) = e.payload.get("attachments").and_then(|v| v.as_array()) {
                if !atts.is_empty() {
                    map.insert("attachmentsCount".to_string(), json!(atts.len()));
                    truncated = true;
                }
            }
            Value::Object(map)
        }
        "thinking_delta" => {
            let mut map = serde_json::Map::new();
            if let Some(s) = e.payload.get("text").and_then(|v| v.as_str()) {
                let (t, trunc) = truncate_unicode(s, THINKING_CHARS);
                map.insert("text".to_string(), Value::String(t));
                truncated = trunc;
            }
            Value::Object(map)
        }
        "tool_call" | "tool_update" => {
            let (p, trunc) = compact_tool_payload(&e.payload);
            truncated = trunc;
            p
        }
        "plan" => {
            let mut map = serde_json::Map::new();
            if let Some(entries) = e.payload.get("entries").and_then(|v| v.as_array()) {
                let mut out_entries = Vec::new();
                for entry in entries.iter().take(8) {
                    if let Some(obj) = entry.as_object() {
                        let mut item = serde_json::Map::new();
                        if let Some(c) = obj.get("content").and_then(|v| v.as_str()) {
                            let (t, trunc) = truncate_unicode(c, 100);
                            item.insert("content".to_string(), Value::String(t));
                            if trunc {
                                truncated = true;
                            }
                        }
                        if let Some(st) = obj.get("status").and_then(|v| v.as_str()) {
                            item.insert("status".to_string(), Value::String(st.to_string()));
                        }
                        out_entries.push(Value::Object(item));
                    } else {
                        out_entries.push(entry.clone());
                    }
                }
                map.insert("entries".to_string(), Value::Array(out_entries));
                if entries.len() > 8 {
                    map.insert("totalEntries".to_string(), json!(entries.len()));
                    truncated = true;
                }
            }
            Value::Object(map)
        }
        "status_change" => {
            let mut map = serde_json::Map::new();
            if let Some(st) = e.payload.get("status").and_then(|v| v.as_str()) {
                map.insert("status".to_string(), Value::String(st.to_string()));
            }
            if let Some(r) = e.payload.get("reason").and_then(|v| v.as_str()) {
                let (t, trunc) = truncate_unicode(r, 200);
                map.insert("reason".to_string(), Value::String(t));
                if trunc {
                    truncated = true;
                }
            }
            if let Some(mid) = e.payload.get("messageId").and_then(|v| v.as_str()) {
                map.insert("messageId".to_string(), Value::String(mid.to_string()));
            }
            if e.payload.get("commands").is_some() {
                truncated = true;
            }
            Value::Object(map)
        }
        "html_render" => {
            let mut map = serde_json::Map::new();
            if let Some(title) = e.payload.get("title").and_then(|v| v.as_str()) {
                let (t, _) = truncate_unicode(title, TOOL_TITLE_CHARS);
                map.insert("title".to_string(), Value::String(t));
            }
            if let Some(h) = e.payload.get("height").and_then(|v| v.as_u64()) {
                map.insert("height".to_string(), json!(h));
            }
            if e.payload.get("html").is_some() {
                truncated = true;
            }
            Value::Object(map)
        }
        _ => {
            let (p, trunc) = compact_generic_payload(&e.payload);
            truncated = trunc;
            p
        }
    };

    let mut ev = serde_json::Map::new();
    ev.insert("seq".to_string(), json!(e.seq));
    ev.insert("kind".to_string(), Value::String(e.kind.clone()));
    ev.insert("payload".to_string(), payload);
    ev.insert("createdAt".to_string(), Value::String(e.created_at.clone()));
    if truncated {
        ev.insert("truncated".to_string(), Value::Bool(true));
    }
    (Value::Object(ev), truncated)
}

fn take_newest_within_bytes(items: Vec<Value>, max_bytes: usize) -> (Vec<Value>, bool) {
    if items.is_empty() {
        return (vec![], false);
    }
    let mut selected = Vec::new();
    let mut used_bytes = 2usize; // []
    for item in items.into_iter().rev() {
        let item_bytes = json_byte_len(&item) + if selected.is_empty() { 0 } else { 1 };
        if !selected.is_empty() && used_bytes + item_bytes > max_bytes {
            selected.reverse();
            return (selected, true);
        }
        selected.push(item);
        used_bytes += item_bytes;
    }
    selected.reverse();
    (selected, false)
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
                let all_defs = deferred_tool_defs();
                if let Some((schema, _)) = all_defs.iter().find(|(s, _)| {
                    s.get("name")
                        .and_then(|v| v.as_str())
                        .map(|n| n.eq_ignore_ascii_case(&q))
                        .unwrap_or(false)
                }) {
                    return Ok(tool_result(json!({ "tools": [schema] }), false));
                }

                let terms: Vec<&str> = q.split_whitespace().collect();
                if !terms.is_empty()
                    && terms.len() <= 3
                    && terms.iter().all(|term| {
                        all_defs.iter().any(|(s, _)| {
                            s.get("name")
                                .and_then(|v| v.as_str())
                                .map(|n| n.eq_ignore_ascii_case(term))
                                .unwrap_or(false)
                        })
                    })
                {
                    let mut seen = std::collections::HashSet::new();
                    let mut exact_tools = Vec::new();
                    for term in terms {
                        if seen.insert(term) {
                            if let Some((schema, _)) = all_defs.iter().find(|(s, _)| {
                                s.get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|n| n.eq_ignore_ascii_case(term))
                                    .unwrap_or(false)
                            }) {
                                exact_tools.push(schema.clone());
                            }
                        }
                    }
                    return Ok(tool_result(json!({ "tools": exact_tools }), false));
                }

                let matches: Vec<Value> = all_defs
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

                if matches.len() == 1 {
                    return Ok(tool_result(json!({ "tools": matches }), false));
                }

                let compact: Vec<Value> = matches
                    .iter()
                    .map(|s| {
                        json!({
                            "name": s.get("name").cloned().unwrap_or(Value::Null),
                            "description": s.get("description").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect();
                let mut payload = serde_json::Map::new();
                payload.insert("tools".to_string(), Value::Array(compact));
                if matches.len() > 1 {
                    payload.insert(
                        "hint".to_string(),
                        Value::String(
                            "Call tool_search with an exact tool name to get its inputSchema."
                                .to_string(),
                        ),
                    );
                }
                Ok(tool_result(Value::Object(payload), false))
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
                        let compact_usage = match usage_by_id.get(&inst.id) {
                            Some(cached) => {
                                let windows: Vec<Value> = cached
                                    .windows
                                    .iter()
                                    .map(|w| {
                                        let mut wm = serde_json::Map::new();
                                        wm.insert("kind".to_string(), json!(w.kind));
                                        wm.insert("label".to_string(), json!(w.label));
                                        wm.insert("usedPercent".to_string(), json!(w.used_percent));
                                        if let Some(ref r) = w.resets_at {
                                            wm.insert("resetsAt".to_string(), json!(r));
                                        }
                                        Value::Object(wm)
                                    })
                                    .collect();
                                let mut um = serde_json::Map::new();
                                um.insert("available".to_string(), json!(cached.available));
                                if let Some(ref r) = cached.reason {
                                    um.insert("reason".to_string(), json!(r));
                                }
                                if let Some(ref m) = cached.message {
                                    um.insert("message".to_string(), json!(m));
                                }
                                um.insert("windows".to_string(), Value::Array(windows));
                                um.insert("checkedAt".to_string(), json!(cached.checked_at));
                                Value::Object(um)
                            }
                            None => Value::Null,
                        };
                        let compact_models: Vec<Value> = inst
                            .models
                            .unwrap_or_default()
                            .into_iter()
                            .map(|m| {
                                let mut mm = serde_json::Map::new();
                                mm.insert("id".to_string(), json!(m.id));
                                if !m.label.is_empty() && m.label != m.id {
                                    mm.insert("label".to_string(), json!(m.label));
                                }
                                if let Some(levels) = m.thinking_levels.filter(|l| !l.is_empty()) {
                                    mm.insert("thinkingLevels".to_string(), json!(levels));
                                }
                                if let Some(dt) = m.default_thinking_level {
                                    mm.insert("defaultThinkingLevel".to_string(), json!(dt));
                                }
                                if m.favorite == Some(true) {
                                    mm.insert("favorite".to_string(), Value::Bool(true));
                                }
                                Value::Object(mm)
                            })
                            .collect();
                        let mut im = serde_json::Map::new();
                        im.insert("id".to_string(), json!(inst.id));
                        im.insert("name".to_string(), json!(inst.name));
                        im.insert("displayName".to_string(), json!(inst.display_name));
                        im.insert("badge".to_string(), json!(inst.badge));
                        im.insert("driver".to_string(), json!(inst.driver));
                        im.insert("enabled".to_string(), json!(inst.enabled));
                        im.insert("configMode".to_string(), json!(inst.config_mode));
                        if let Some(dm) = inst.default_model.filter(|s| !s.is_empty()) {
                            im.insert("defaultModel".to_string(), json!(dm));
                        }
                        im.insert("models".to_string(), Value::Array(compact_models));
                        im.insert("usage".to_string(), compact_usage);
                        Value::Object(im)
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
                let raw_mode = args
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_else(|| "overview".to_string());
                let mode = match raw_mode.as_str() {
                    "status" | "progress" => "status",
                    "range" => "range",
                    _ => "overview",
                };
                let include_tools = args
                    .get("includeTools")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let include_thinking = args
                    .get("includeThinking")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let full = args
                    .get("full")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let stats = self.store.get_thread_summary_stats(&thread.id);

                if mode == "status" {
                    let latest = self.store.get_latest_thread_event_by_kinds(
                        &thread.id,
                        &["assistant_message", "user_message", "error"],
                    );
                    let last_message = match latest {
                        Some(ev) => {
                            let raw_text = ev
                                .payload
                                .get("content")
                                .and_then(|v| v.as_str())
                                .or_else(|| ev.payload.get("message").and_then(|v| v.as_str()))
                                .unwrap_or("");
                            let (content, trunc) = truncate_unicode(raw_text, STATUS_LAST_MSG_CHARS);
                            let mut lm = serde_json::Map::new();
                            lm.insert("seq".to_string(), json!(ev.seq));
                            lm.insert("kind".to_string(), json!(ev.kind));
                            lm.insert("content".to_string(), Value::String(content));
                            lm.insert("createdAt".to_string(), json!(ev.created_at));
                            if trunc {
                                lm.insert("truncated".to_string(), Value::Bool(true));
                            }
                            Value::Object(lm)
                        }
                        None => Value::Null,
                    };
                    return Ok(tool_result(
                        json!({
                            "mode": "status",
                            "threadId": thread.id,
                            "title": thread.title,
                            "status": thread.status,
                            "updatedAt": thread.updated_at,
                            "lastSeq": stats.last_seq,
                            "totalEvents": stats.total_events,
                            "userMessages": stats.user_messages,
                            "assistantMessages": stats.assistant_messages,
                            "toolCalls": stats.tool_calls,
                            "diffAdded": thread.diff_added,
                            "diffRemoved": thread.diff_removed,
                            "activeSubagents": thread.active_subagents,
                            "lastMessage": last_message,
                        }),
                        false,
                    ));
                }

                if mode == "range" {
                    let after_seq = args.get("afterSeq").and_then(|v| v.as_i64()).unwrap_or(0);
                    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let limit = args
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .map(|n| (n as usize).clamp(1, 200))
                        .unwrap_or(DEFAULT_RANGE_LIMIT);
                    let default_budget = if full {
                        DEFAULT_FULL_RANGE_MAX_BYTES
                    } else {
                        DEFAULT_RANGE_MAX_BYTES
                    };
                    let max_bytes = args
                        .get("maxBytes")
                        .and_then(|v| v.as_u64())
                        .map(|n| (n as usize).clamp(512, 256_000))
                        .unwrap_or(default_budget);

                    let fetched = self.store.get_filtered_thread_events(
                        &thread.id,
                        after_seq,
                        limit + 1,
                        offset,
                        include_tools,
                        include_thinking,
                        full,
                    );
                    let db_has_more = fetched.len() > limit;
                    let candidates = fetched.into_iter().take(limit);

                    let mut out_events: Vec<Value> = Vec::new();
                    let mut used_bytes = 2usize; // []
                    let mut stopped_by_bytes = false;
                    let mut any_event_truncated = false;

                    for ev in candidates {
                        let (formatted, ev_truncated) = if full {
                            (serde_json::to_value(&ev).unwrap_or(Value::Null), false)
                        } else {
                            compact_event(&ev, RANGE_TEXT_CHARS)
                        };
                        let ev_bytes =
                            json_byte_len(&formatted) + if out_events.is_empty() { 0 } else { 1 };
                        if !out_events.is_empty() && used_bytes + ev_bytes > max_bytes {
                            stopped_by_bytes = true;
                            break;
                        }
                        out_events.push(formatted);
                        used_bytes += ev_bytes;
                        if ev_truncated {
                            any_event_truncated = true;
                        }
                    }

                    let has_more = db_has_more || stopped_by_bytes;
                    let last_returned_seq = out_events
                        .last()
                        .and_then(|v| v.get("seq"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(after_seq);
                    let next_seq = if has_more {
                        last_returned_seq
                    } else {
                        last_returned_seq.max(stats.last_seq).max(after_seq)
                    };
                    let truncated = stopped_by_bytes || any_event_truncated;

                    let mut resp = serde_json::Map::new();
                    resp.insert("mode".to_string(), json!("range"));
                    resp.insert("threadId".to_string(), json!(thread.id));
                    resp.insert("title".to_string(), json!(thread.title));
                    resp.insert("totalEvents".to_string(), json!(stats.total_events));
                    resp.insert("lastSeq".to_string(), json!(stats.last_seq));
                    resp.insert("afterSeq".to_string(), json!(after_seq));
                    resp.insert("nextSeq".to_string(), json!(next_seq));
                    resp.insert("hasMore".to_string(), Value::Bool(has_more));
                    resp.insert("includeTools".to_string(), Value::Bool(include_tools));
                    resp.insert("includeThinking".to_string(), Value::Bool(include_thinking));
                    resp.insert("full".to_string(), Value::Bool(full));
                    if truncated {
                        resp.insert("truncated".to_string(), Value::Bool(true));
                    }
                    if stopped_by_bytes {
                        resp.insert("truncatedByBytes".to_string(), Value::Bool(true));
                    }
                    resp.insert("events".to_string(), Value::Array(out_events));
                    return Ok(tool_result(Value::Object(resp), false));
                }

                let include_diff = args
                    .get("includeDiff")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let overview_limit = args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as usize).clamp(1, 50))
                    .unwrap_or(DEFAULT_OVERVIEW_LIMIT);
                let overview_max_bytes = args
                    .get("maxBytes")
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as usize).clamp(512, 256_000))
                    .unwrap_or(if full {
                        DEFAULT_FULL_RANGE_MAX_BYTES
                    } else {
                        DEFAULT_OVERVIEW_MAX_BYTES
                    });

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

                let mut branch = thread.branch.clone();
                let diff_summary = if include_diff {
                    let work_dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
                    let diff = self
                        .git
                        .get_diff_summary(work_dir, thread.base_commit.as_deref())
                        .await;
                    branch = diff.branch.or(thread.branch.clone());
                    json!({
                        "added": if diff.source != "unavailable" { diff.added } else { thread.diff_added },
                        "removed": if diff.source != "unavailable" { diff.removed } else { thread.diff_removed },
                        "changedFiles": diff.files,
                    })
                } else {
                    json!({
                        "added": thread.diff_added,
                        "removed": thread.diff_removed,
                    })
                };

                let raw_recent = self.store.get_recent_filtered_thread_events(
                    &thread.id,
                    overview_limit,
                    include_tools,
                    include_thinking,
                    full,
                );
                let mut any_truncated = false;
                let formatted_recent: Vec<Value> = raw_recent
                    .into_iter()
                    .map(|e| {
                        if full {
                            serde_json::to_value(&e).unwrap_or(Value::Null)
                        } else {
                            let (ev, trunc) = compact_event(&e, OVERVIEW_TEXT_CHARS);
                            if trunc {
                                any_truncated = true;
                            }
                            ev
                        }
                    })
                    .collect();
                let (recent_events, dropped) =
                    take_newest_within_bytes(formatted_recent, overview_max_bytes);
                if dropped {
                    any_truncated = true;
                }

                let mut resp = serde_json::Map::new();
                resp.insert("mode".to_string(), json!("overview"));
                resp.insert(
                    "thread".to_string(),
                    json!({
                        "id": thread.id,
                        "title": thread.title,
                        "status": thread.status,
                        "cwd": thread.cwd,
                        "worktreePath": thread.worktree_path,
                        "branch": branch,
                        "parentThreadId": thread.parent_thread_id,
                        "providerInstanceName": thread.provider_instance_name,
                        "providerDriver": thread.provider_driver,
                        "model": thread.model,
                        "thinkingLevel": thread.thinking_level,
                        "runtimeMode": thread.runtime_mode,
                    }),
                );
                resp.insert("diffSummary".to_string(), diff_summary);
                resp.insert("stats".to_string(), json!(stats));
                resp.insert("subagents".to_string(), Value::Array(children));
                if any_truncated {
                    resp.insert("truncated".to_string(), Value::Bool(true));
                }
                resp.insert("recentEvents".to_string(), Value::Array(recent_events));
                Ok(tool_result(Value::Object(resp), false))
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
                // Preserve the caller's workspace, but attach siblings to the root,
                // including callers from older, nested conversations.
                let mut root_id = caller_thread_id.map(str::to_owned);
                let mut parent_id = caller.as_ref().and_then(|c| c.parent_thread_id.clone());
                let mut seen = std::collections::HashSet::new();
                while let Some(id) = parent_id {
                    if !seen.insert(id.clone()) {
                        return Err("Cyclic delegation ancestry".into());
                    }
                    parent_id = self.store.get_thread(&id).ok_or("Missing delegation parent")?.parent_thread_id;
                    root_id = Some(id);
                }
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
                        parent_thread_id: root_id,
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
                let stats = self.store.get_thread_summary_stats(tid);
                let last_assistant = self
                    .store
                    .get_latest_thread_event_by_kinds(tid, &["assistant_message"]);
                let last_msg = last_assistant
                    .as_ref()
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
                    "lastSeq": stats.last_seq,
                    "toolCalls": stats.tool_calls,
                    "lastMessage": last_msg,
                    "updatedAt": thread.updated_at,
                });
                if include_process || include_tools {
                    let recent = self.store.get_recent_filtered_thread_events(
                        tid,
                        DEFAULT_DELEGATE_PROCESS_LIMIT,
                        include_tools,
                        include_tools,
                        false,
                    );
                    let last_assistant_seq = last_assistant.as_ref().map(|e| e.seq);
                    let last_assistant_len = last_assistant
                        .as_ref()
                        .and_then(|e| e.payload.get("content"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.chars().count())
                        .unwrap_or(0);
                    let mut process_truncated = false;
                    let formatted: Vec<Value> = recent
                        .into_iter()
                        .map(|e| {
                            if Some(e.seq) == last_assistant_seq && last_assistant_len > 120 {
                                json!({
                                    "seq": e.seq,
                                    "kind": e.kind,
                                    "payload": { "sameAsLastMessage": true },
                                    "createdAt": e.created_at,
                                })
                            } else {
                                let (ev, trunc) = compact_event(&e, DELEGATE_TEXT_CHARS);
                                if trunc {
                                    process_truncated = true;
                                }
                                ev
                            }
                        })
                        .collect();
                    let (bounded, dropped) =
                        take_newest_within_bytes(formatted, DEFAULT_DELEGATE_PROCESS_MAX_BYTES);
                    if dropped {
                        process_truncated = true;
                    }
                    let obj = base.as_object_mut().unwrap();
                    obj.insert("process".to_string(), Value::Array(bounded));
                    if process_truncated {
                        obj.insert("processTruncated".to_string(), Value::Bool(true));
                    }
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
                let result = preview_html(
                    args.get("path").and_then(|v| v.as_str()),
                    args.get("html").and_then(|v| v.as_str()),
                    args.get("width").and_then(|v| v.as_u64()),
                    args.get("appearance").and_then(|v| v.as_str()),
                )
                .await?;
                let mut meta = json!({
                    "ok": true,
                    "contentHeight": result.content_height,
                    "width": result.width,
                    "console": result.console,
                });
                if let Some(note) = result.note {
                    meta.as_object_mut()
                        .unwrap()
                        .insert("note".to_string(), Value::String(note));
                }
                let mut content = vec![json!({
                    "type": "text",
                    "text": serde_json::to_string(&meta).unwrap_or_else(|_| meta.to_string()),
                })];
                if let Some(png) = result.png_base64 {
                    content.push(json!({
                        "type": "image",
                        "data": png,
                        "mimeType": "image/png",
                    }));
                }
                Ok(json!({ "content": content }))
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
                let timed =
                    tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), rx).await;
                let (val, timed_out) = match timed {
                    Ok(Ok(v)) => (v, false),
                    Ok(Err(_)) => (None, false),
                    Err(_) => {
                        self.sessions.cancel_secret(tid, &req_id, "timeout");
                        (None, true)
                    }
                };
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
                    None if timed_out => Ok(tool_result(
                        json!({ "ok": false, "requestId": req_id, "status": "timeout" }),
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

fn eager_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "list_instances",
            "description": "List provider instances, models, and cached usage.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "delegate_task",
            "description": "Only when requested, delegate via tavcode, never provider-native agents. Delegates share the root parent and report there automatically.",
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
                    "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device. Requires a cwd that exists there." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delegate_status",
            "description": "Only on explicit user request. Never poll or fetch after direct reports on your own. Default returns final report only; set includeProcess=true for text-only process or includeTools=true to include tool calls/thinking.",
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
            "description": "Find deferred tavcode tools (thread_*, html_preview/render, prepare_bash, request_secret, schedule_*, mcp_server_update, register_background_process). Exact tool name returns full schema; broad query returns compact candidates.",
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
                        "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device. Requires a cwd that exists there." }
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
                "description": "Never proactively read delegates after direct reports or poll without explicit user direction. Start with the latest 3 messages. Modes: 'status' (lightweight progress, no git/history), 'overview' (default; omits git changedFiles unless includeDiff=true), 'range' (paginated via afterSeq/nextSeq/hasMore). Default compacts text/tools; set full=true (e.g. afterSeq=seq-1, limit=1) for raw event.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "environmentId": { "type": "string" },
                        "mode": { "type": "string", "enum": ["status", "overview", "range"] },
                        "afterSeq": { "type": "number", "description": "Exclusive cursor for mode='range' (returns seq > afterSeq)." },
                        "offset": { "type": "number" },
                        "limit": { "type": "number" },
                        "maxBytes": { "type": "number", "description": "Optional UTF-8 byte budget for returned events." },
                        "includeTools": { "type": "boolean", "description": "Include summarized tool_call/tool_update/plan events (default false)." },
                        "includeThinking": { "type": "boolean", "description": "Include thinking events (default false)." },
                        "includeDiff": { "type": "boolean", "description": "For mode='overview', run git diff and include changedFiles (default false)." },
                        "full": { "type": "boolean", "description": "Return raw uncompacted event payloads instead of compact summaries (default false)." }
                    },
                    "additionalProperties": false
                }
            }),
            "thread read context history status progress",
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
