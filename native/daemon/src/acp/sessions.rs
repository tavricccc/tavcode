mod activity;
mod queue;
mod handoff;
pub mod waits;
mod prompt;
mod turns;
mod live;
mod agent_events;
mod answers;
mod schedules;
mod reports;
mod pending;
mod secrets;
mod threads;

use prompt::*;
pub use live::*;
use answers::*;
pub use secrets::{SecretAnswer, SecretWait};
use secrets::PendingSecret;

use crate::acp::options::{
    build_custom_mcp_server, build_mcp_http_server, check_agent_version, extract_context_usage,
    is_rate_limit_error, mode_needs_restart, opencode_config_content, parse_session_options, quota_reset_at, runtime_mode_candidates, session_meta_for,
    trailing_quota_notice, ParsedSessionOptions,
};
use crate::acp::{AcpClient, AcpEvent};
use crate::db::{now_iso, CreateThreadRecordInput, DaemonStore, ThreadPatch};
use crate::git::GitService;
use crate::instances::InstanceManager;
use crate::paths::DaemonPaths;
use crate::protocol::{ApprovalDecisionInput, CreateThreadInput, SendMessageInput};
use crate::runtimes::RuntimeManager;
use crate::scheduler::compute_next_cron_run;
use crate::shared::{
    exhausted_reset_at, has_recovered_quota, is_quota_exhausted, measured_after, strip_agent_notices,
};
use crate::subagent_report::{ReportReceipt, ReportTarget, SubagentReport};
use crate::toolchain::{get_env, set_env};
use crate::types::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Duration, Local, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

use activity::Activity;
use handoff::Knowledge;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageResult {
    pub thread: Thread,
    pub event: ThreadEvent,
    pub queued: bool,
}

#[derive(Debug, Clone, Default)]
struct PromptCapabilities {
    image: bool,
    audio: bool,
    embedded_context: bool,
    steering: bool,
}

struct LiveSession {
    client: Arc<AcpClient>,
    session_id: String,
    provider_instance_id: String,
    driver: DriverKind,
    options: ParsedSessionOptions,
    prompt_capabilities: PromptCapabilities,
    configured_model: String,
    configured_thinking: ThinkingLevel,
    configured_mode: RuntimeMode,
    last_activity: std::time::Instant,
    busy: bool,
    steer_ready: Arc<tokio::sync::Notify>,
    // None before the first ordinary message. Commands must stay at byte zero.
    prompted_as_bot: Option<bool>,
    knowledge: Knowledge,
    pending_approvals: HashMap<String, PendingApproval>,
    pending_forms: HashMap<String, PendingForm>,
    stream: Option<ThreadEvent>,
    stream_text: String,
    assistant_buffer: String,
    used_tool: bool,
    commands: Option<Value>,
    activity: Activity,
}

pub struct SessionCallbacks {
    pub on_thread_upsert: Arc<dyn Fn(Thread) + Send + Sync>,
    pub on_thread_deleted: Arc<dyn Fn(String, Option<DriverKind>) + Send + Sync>,
    pub on_thread_event: Arc<dyn Fn(ThreadEvent) + Send + Sync>,
}

pub struct SessionManager {
    store: Arc<DaemonStore>,
    paths: DaemonPaths,
    instances: Arc<InstanceManager>,
    runtimes: Arc<RuntimeManager>,
    git: Arc<GitService>,
    callbacks: Mutex<Option<SessionCallbacks>>,
    mcp_endpoint_url: Mutex<String>,
    sessions: Arc<tokio::sync::Mutex<HashMap<String, LiveSession>>>,
    pending_secrets: Arc<Mutex<HashMap<String, HashMap<String, PendingSecret>>>>,
    queued_messages: Arc<Mutex<HashMap<String, Vec<(String, SendMessageInput)>>>>,
    mcp_tokens: Arc<Mutex<HashMap<String, String>>>,
    stopped_threads: Arc<Mutex<HashSet<String>>>,
    active_turns: Arc<Mutex<HashSet<String>>>,
    pub(crate) idle_changed: tokio::sync::Notify,
    /// A report for another device was queued.
    pub(crate) report_queued: tokio::sync::Notify,
    /// Held while checking for a repeated report and saving a new one.
    receiving_report: tokio::sync::Mutex<()>,
    /// Threads resumed before their reset time because quota looked available.
    early_resumes: Mutex<HashSet<String>>,
    /// Schedules being sent right now, so two triggers cannot send one twice.
    resuming: Mutex<HashSet<String>>,
    looks: tokio::sync::Mutex<waits::Looks>,
    /// Conversations whose previous agent writes its notes now, and how to do without them.
    handoffs: Mutex<HashMap<String, (String, Arc<tokio::sync::Notify>)>>,
}

impl SessionManager {
    pub fn new(
        store: Arc<DaemonStore>,
        paths: DaemonPaths,
        instances: Arc<InstanceManager>,
        runtimes: Arc<RuntimeManager>,
        git: Arc<GitService>,
        ) -> Self {
        let manager = Self {
            store,
            paths,
            instances,
            runtimes,
            git,
            callbacks: Mutex::new(None),
            mcp_endpoint_url: Mutex::new("http://127.0.0.1:4380/mcp".to_string()),
            sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            pending_secrets: Arc::new(Mutex::new(HashMap::new())),
            queued_messages: Arc::new(Mutex::new(HashMap::new())),
            mcp_tokens: Arc::new(Mutex::new(HashMap::new())),
            stopped_threads: Arc::new(Mutex::new(HashSet::new())),
            active_turns: Arc::new(Mutex::new(HashSet::new())),
            idle_changed: Default::default(),
            report_queued: Default::default(),
            receiving_report: Default::default(),
            early_resumes: Mutex::new(HashSet::new()),
            resuming: Mutex::new(HashSet::new()),
            looks: Default::default(),
            handoffs: Default::default(),
        };
        manager.restore_waits();
        manager
    }

    pub fn issue_mcp_token(&self, thread_id: &str) -> String {
        let mut map = self.mcp_tokens.lock();
        if let Some((tok, _)) = map.iter().find(|(_, tid)| tid.as_str() == thread_id) {
            return tok.clone();
        }
        let tok = format!("mcp_{}", Uuid::new_v4().simple());
        map.insert(tok.clone(), thread_id.to_string());
        tok
    }

    pub fn resolve_caller_thread_id(&self, token: &str) -> Option<String> {
        self.mcp_tokens.lock().get(token).cloned()
    }

    pub fn emit_custom_event(&self, thread_id: &str, kind: &str, payload: Value) -> ThreadEvent {
        let ev = self.store.append_event(thread_id, kind, payload, None);
        self.emit_thread_event(ev.clone());
        ev
    }

    pub fn set_callbacks(&self, cb: SessionCallbacks) {
        *self.callbacks.lock() = Some(cb);
    }

    pub fn set_mcp_endpoint_url(&self, url: String) {
        *self.mcp_endpoint_url.lock() = url;
    }

    /// Keeps the line counts of the list in step with the changes that are shown.
    pub fn record_diff(&self, thread: &Thread, diff: &crate::git::DiffSummaryResult) {
        if diff.source == "unavailable"
            || (thread.diff_added, thread.diff_removed) == (diff.added, diff.removed)
        {
            return;
        }
        if let Some(updated) = self.store.set_diff_counts(&thread.id, diff.added, diff.removed) {
            self.emit_thread_upsert(updated);
        }
    }

    fn emit_thread_upsert(&self, thread: Thread) {
        if let Some(ref cb) = *self.callbacks.lock() {
            (cb.on_thread_upsert)(thread);
        }
    }

    fn emit_thread_deleted(&self, thread_id: String, driver: Option<DriverKind>) {
        if let Some(ref cb) = *self.callbacks.lock() {
            (cb.on_thread_deleted)(thread_id, driver);
        }
    }

    fn emit_thread_event(&self, event: ThreadEvent) {
        if let Some(ref cb) = *self.callbacks.lock() {
            (cb.on_thread_event)(event);
        }
    }

    pub async fn get_live_turn_events(&self, thread_id: &str) -> Vec<ThreadEvent> {
        if !self.active_turns.lock().contains(thread_id) {
            return Vec::new();
        }
        let map = self.sessions.lock().await;
        map.get(thread_id)
            .and_then(|s| {
                let mut ev = s.stream.clone()?;
                ev.payload["text"] = json!(s.stream_text);
                ev.payload["_snapshot"] = json!(true);
                Some(vec![ev])
            })
            .unwrap_or_default()
    }

    pub async fn get_active_thread_ids(&self) -> HashSet<String> {
        let map = self.sessions.lock().await;
        map.iter()
            .filter(|(_, s)| s.busy || s.activity.own_turn.is_some())
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub async fn get_session_counts(&self) -> (u64, u64) {
        let map = self.sessions.lock().await;
        let mut active = 0u64;
        let mut idle = 0u64;
        for s in map.values() {
            if s.busy || !s.activity.is_empty() {
                active += 1;
            } else {
                idle += 1;
            }
        }
        (active, idle)
    }

    async fn close_session(&self, thread_id: &str, mut live: LiveSession) {
        self.flush_stream(thread_id, &mut live, Some("error"));
        self.end_activity(thread_id, &mut live);
        live.client.dispose().await;
    }

    fn cancel_waiting(&self, thread_id: &str) {
        let queued = self.queued_messages.lock().remove(thread_id).unwrap_or_default();
        for (id, _) in queued {
            let event = self.store.append_event(thread_id, "status_change",
                json!({"messageId":id,"status":"cancelled"}), None);
            self.emit_thread_event(event);
        }
    }

    pub fn withdraw_queued_message(
        &self,
        thread_id: &str,
        event_id: &str,
    ) -> Option<SendMessageInput> {
        let removed = {
            let mut q = self.queued_messages.lock();
            let list = q.get_mut(thread_id)?;
            let pos = list.iter().position(|(id, _)| id == event_id)?;
            list.remove(pos)
        };
        let ev = self.store.append_event(
            thread_id,
            "status_change",
            json!({ "status": "withdrawn", "messageId": event_id }),
            None,
        );
        self.emit_thread_event(ev);
        Some(removed.1)
    }

    pub async fn check_auto_compact(&self) -> u64 {
        let settings = self.store.get_app_settings();
        if !settings.compact_completed_turns {
            return 0;
        }
        let active = self.get_active_thread_ids().await;
        let report = self.store.compact_all(&active, false, false);
        report.events_compacted + report.events_removed
    }
}

