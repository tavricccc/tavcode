mod activity;
mod queue;
mod handoff;
pub mod waits;

use crate::acp::options::{
    build_custom_mcp_server, build_mcp_http_server, extract_context_usage, is_rate_limit_error, parse_session_options, quota_reset_at, trailing_quota_notice,
    runtime_mode_candidates, ParsedSessionOptions,
};
use crate::acp::{AcpClient, AcpEvent};
use crate::bash_script::claude_session_meta;
use crate::db::{now_iso, CreateThreadRecordInput, DaemonStore, ThreadPatch};
use crate::git::GitService;
use crate::instances::InstanceManager;
use crate::paths::DaemonPaths;
use crate::processes::ProcessTracker;
use crate::protocol::{ApprovalDecisionInput, CreateThreadInput, SendMessageInput};
use crate::runtimes::RuntimeManager;
use crate::scheduler::compute_next_cron_run;
use crate::shared::{
    exhausted_reset_at, has_recovered_quota, is_quota_exhausted, measured_after, strip_agent_notices,
};
use crate::subagent_report::{ReportReceipt, SubagentReport};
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
use tokio::sync::oneshot;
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverModelsResult {
    pub models: Vec<ProviderModelInfo>,
    pub current: Option<String>,
}

struct PendingApproval {
    rpc_id: Value,
    options: Vec<Value>,
}

struct PendingForm {
    rpc_id: Value,
    fields: Vec<FormField>,
    is_async: bool,
}

struct PendingSecret {
    tx: oneshot::Sender<Option<String>>,
}

#[derive(Debug, Clone, Default)]
struct PromptCapabilities {
    image: bool,
    audio: bool,
    embedded_context: bool,
    steering: bool,
}

const MAX_INLINE_TEXT_ATTACHMENT_BYTES: usize = 256 * 1024;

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

#[derive(Default)]
struct PromptIntro {
    first: bool,
    role: Option<bool>,
}

impl PromptIntro {
    fn next(previous: &mut Option<bool>, bot: bool, command: bool) -> Self {
        if command {
            return Self::default();
        }
        let last = previous.replace(bot);
        Self {
            first: last.is_none(),
            role: (last.unwrap_or(false) != bot).then_some(bot),
        }
    }
}

#[test]
fn bot_instructions_only_on_entry_and_role_changes() {
    let mut previous = None;
    assert!(!PromptIntro::next(&mut previous, true, true).first);
    let start = PromptIntro::next(&mut previous, true, false);
    assert!(start.first && start.role == Some(true));
    assert!(PromptIntro::next(&mut previous, true, false).role.is_none());
    assert!(PromptIntro::next(&mut previous, false, true).role.is_none());
    assert_eq!(PromptIntro::next(&mut previous, false, false).role, Some(false));
    assert_eq!(PromptIntro::next(&mut previous, true, false).role, Some(true));
}

fn build_first_turn_intro(thread: &Thread) -> String {
    let cwd = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    let thinking = serde_json::to_value(thread.thinking_level)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "medium".to_string());
    format!(
        "<runtime_info>tavcode · {}/{} ({}) · cwd={}\n\
Deferred MCP (tool_search/tool_call): thread_create/read/list/search/send/organize, wait_for_thread, wait_for_ci, notify_on_finish, wait_list/cancel, device_list, process_list/stop, html_preview/html_render, request_secret, schedule_task/list/update/run_now/cancel, mcp_server_update.\n\
Rules:\n\
- prepare_bash (deferred): before running long (>6000 bytes) or double-backslash Git Bash scripts on Windows, pass the original script as command and run the returned command in Bash through normal approvals. Never include secrets.\n\
- Delegate only when explicitly requested, exclusively through tavcode delegate_task. Never use provider-native subagents, agent CLIs or thread_create as a substitute. If already delegated, any authorized additional work must be a sibling reporting to the root.\n\
- Wait for automatic reports. After a direct report NEVER proactively read that delegate again. No polling, status checks or progress reads by any tool unless explicitly requested by the user. Never bulk-read agent histories without necessity. For essential missing context start with the latest 3 text messages only, then narrow by keyword. No tools, thinking or raw history unless specifically needed.\n\
- thread_create: only when user asks to open/hand off to a new independent thread.\n\
- thread_read: Even an explicit user-supplied thr_ ID is NOT permission to read bulk history. Only read when needed, start with overview limit=3. For specifically requested diagnostics use mode=\"status\", includeDiff=true or targeted afterSeq/nextSeq pagination, never full=true without necessity. A delegate notification is not a request to read.\n\
- thread_search: to find an earlier conversation the user mentions, omit threadId. Then read only what is needed.\n\
- To wait for another conversation: wait_for_thread. For GitHub CI of a pushed commit: wait_for_ci, never `gh run watch` or polling. Then end your turn; tavcode wakes you with the result.\n\
- notify_on_finish: when the user wants another model told once this conversation ends.\n\
- html_preview→html_render: for charts, comparisons, visuals, or visual/UI demos (never start a server for it).\n\
- request_secret: for any login, token, PIN, pairing code, or sudo password only the user can give (never ask in chat; use delivery=\"file\" for sudo -S).\n\
- schedule_task: when only asked to schedule, set the schedule without running the prompt immediately.\n\
- mcp_server_update: when user asks to add or change MCP servers for agents (never edit config files manually).\n\
- Link files as [name:line](file:///abs/path), images as ![alt](/abs/path).</runtime_info>",
        thread.provider_instance_name, thread.model, thinking, cwd
    )
}

fn build_turn_context_block(content: &str, store: &DaemonStore) -> String {
    let re = regex::Regex::new(r"\bthr_[a-zA-Z0-9]{6,}\b").unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut parts = Vec::new();
    for m in re.find_iter(content) {
        let ref_id = m.as_str();
        if !seen.insert(ref_id.to_string()) {
            continue;
        }
        if let Some(t) = store.get_thread(ref_id) {
            let safe_title = t.title.replace('"', "'");
            parts.push(format!(
                "<thread id=\"{}\" env=\"{}\" title=\"{}\" />",
                t.id, t.environment_id, safe_title
            ));
        } else {
            parts.push(format!("<thread id=\"{ref_id}\" />"));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("<tavcode_context>{}</tavcode_context>\n", parts.join(""))
    }
}

fn is_slash_command(content: &str) -> bool {
    let Some(rest) = content.strip_prefix('/') else {
        return false;
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphanumeric() || matches!(first, '_' | '.' | ':' | '-')) {
        return false;
    }
    for ch in chars {
        if ch.is_whitespace() {
            return true;
        }
        if !(ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-')) {
            return false;
        }
    }
    true
}

pub struct SessionCallbacks {
    pub on_thread_upsert: Arc<dyn Fn(Thread) + Send + Sync>,
    pub on_thread_deleted: Arc<dyn Fn(String) + Send + Sync>,
    pub on_thread_event: Arc<dyn Fn(ThreadEvent) + Send + Sync>,
}

pub struct SessionManager {
    store: Arc<DaemonStore>,
    paths: DaemonPaths,
    instances: Arc<InstanceManager>,
    runtimes: Arc<RuntimeManager>,
    git: Arc<GitService>,
    tracker: Arc<ProcessTracker>,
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

fn resume_item(content: String, attachments: Option<Vec<AttachmentInput>>, ts: &str) -> AutoResumeItem {
    AutoResumeItem {
        id: format!("ar_{}", Uuid::new_v4().simple()),
        attempted: None,
        content,
        attachments,
        created_at: ts.into(),
    }
}

impl SessionManager {
    pub fn new(
        store: Arc<DaemonStore>,
        paths: DaemonPaths,
        instances: Arc<InstanceManager>,
        runtimes: Arc<RuntimeManager>,
        git: Arc<GitService>,
        tracker: Arc<ProcessTracker>,
    ) -> Self {
        let manager = Self {
            store,
            paths,
            instances,
            runtimes,
            git,
            tracker,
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

    fn emit_thread_deleted(&self, thread_id: String) {
        if let Some(ref cb) = *self.callbacks.lock() {
            (cb.on_thread_deleted)(thread_id);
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

    pub async fn create_thread(
        self: &Arc<Self>,
        input: CreateThreadInput,
    ) -> Result<Thread, String> {
        let cwd = input.cwd.trim();
        if cwd.is_empty() {
            return Err("cwd is required".to_string());
        }
        // Checked before anything is saved: a path of another device would
        // otherwise fail later and stay behind as a project of this one.
        if !tokio::fs::metadata(cwd).await.is_ok_and(|m| m.is_dir()) {
            let device = self.store.get_app_settings().environment_name;
            return Err(format!("「{device}」上沒有這個資料夾：{cwd}"));
        }
        let instance = self
            .instances
            .get(&input.provider_instance_id)
            .ok_or_else(|| format!("Provider instance \"{}\" not found", input.provider_instance_id))?;

        let env_id = self.store.get_environment_id();
        let env_name = self.store.get_app_settings().environment_name;

        let project = if let Some(ref pid) = input.project_id {
            self.store.get_project(pid)
        } else if input.parent_thread_id.is_none()
            && !crate::project_paths::is_managed_worktree(cwd)
            && !Path::new(cwd).starts_with(&self.paths.worktrees_dir)
        {
            Some(self.store.ensure_project_for_cwd(&env_id, cwd))
        } else {
            None
        };

        let mut worktree_path: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut base_commit: Option<String> = None;

        if input.auto_pull == Some(true) {
            if let Ok(Some(notice)) = self.git.pull_if_clean(Path::new(cwd)).await {
                let _ = notice; // logged after creation if needed
            }
        }

        let temp_id = crate::protocol::make_short_thread_id();
        if input.isolation.as_deref() == Some("worktree") {
            let (wt, br) = self
                .git
                .create_worktree(Path::new(cwd), &self.paths.worktrees_dir, &temp_id)
                .await?;
            base_commit = self.git.get_head_commit(&wt).await;
            worktree_path = Some(wt.to_string_lossy().into_owned());
            branch = Some(br);
        } else if self.git.is_git_repo(Path::new(cwd)).await {
            branch = self.git.get_branch(Path::new(cwd)).await;
            base_commit = self.git.get_head_commit(Path::new(cwd)).await;
        }

        let model = input
            .model
            .filter(|s| !s.trim().is_empty())
            .or_else(|| instance.default_model.clone())
            .unwrap_or_else(|| "default".to_string());
        let title = input
            .title
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                input
                    .initial_prompt
                    .as_deref()
                    .map(|p| p.trim().chars().take(48).collect::<String>())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "新對話".to_string());

        let thread = self.store.create_thread(CreateThreadRecordInput {
            id: Some(temp_id),
            environment_id: env_id,
            environment_name: env_name,
            project_id: project.as_ref().map(|p| p.id.clone()),
            project_name: project.as_ref().map(|p| p.name.clone()),
            project_monogram: project.as_ref().map(|p| p.monogram.clone()),
            parent_thread_id: input.parent_thread_id.clone(),
            title,
            cwd: cwd.to_string(),
            worktree_path,
            branch,
            base_commit,
            provider_instance_id: instance.id.clone(),
            provider_instance_name: instance.name.clone(),
            provider_driver: instance.driver,
            provider_badge: instance.badge.clone(),
            model,
            thinking_level: input.thinking_level.unwrap_or(ThinkingLevel::Medium),
            runtime_mode: input.runtime_mode.unwrap_or(RuntimeMode::Auto),
            acp_session_id: None,
            status: Some(ThreadStatus::Idle),
        });
        if let Some(ref target) = input.report_to {
            self.store.set_report_target(&thread.id, target)?;
        }
        self.emit_thread_upsert(thread.clone());
        if let Some(ref pid) = thread.parent_thread_id {
            self.refresh_parent_after_child_change(pid).await;
        }

        if let Some(prompt) = input.initial_prompt.filter(|p| !p.trim().is_empty()) {
            let _ = self
                .send_message(
                    &thread.id,
                    SendMessageInput {
                        content: prompt,
                        expected_selection: None,
                        attachments: input.attachments,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: None,
                    },
                )
                .await?;
            return Ok(self.store.get_thread(&thread.id).unwrap_or(thread));
        }

        Ok(thread)
    }

    pub async fn patch_thread(
        &self,
        id: &str,
        provider_instance_id: Option<String>,
        title: Option<String>,
        unread: Option<bool>,
        model: Option<String>,
        thinking_level: Option<ThinkingLevel>,
        runtime_mode: Option<RuntimeMode>,
    ) -> Option<Thread> {
        let existing = self.store.get_thread(id)?;
        let mut patch = ThreadPatch {
            title,
            unread,
            model,
            thinking_level,
            runtime_mode,
            ..Default::default()
        };

        if let Some(ref next_inst_id) = provider_instance_id {
            if next_inst_id != &existing.provider_instance_id {
                if let Some(inst) = self.instances.get(next_inst_id) {
                    patch.provider_instance_id = Some(inst.id);
                    patch.provider_instance_name = Some(inst.name);
                    patch.provider_driver = Some(inst.driver);
                    patch.provider_badge = Some(inst.badge);
                    patch.acp_session_id = Some(None);
                    // Keep the original account on the schedule. The due loop pauses it
                    // until that account is selected again or the user cancels it.
                    // An agent that still works finishes first. The next message closes it.
                    let mut sessions = self.sessions.lock().await;
                    let working = self.active_turns.lock().contains(id)
                        || sessions.get(id).is_some_and(|s| s.busy || !s.activity.is_empty());
                    let idle = if working { None } else { sessions.remove(id) };
                    drop(sessions);
                    if !working {
                        self.record_current_session(&existing);
                    }
                    if let Some(live) = idle {
                        self.close_session(id, live).await;
                    }
                }
            }
        }

        let updated = self.store.update_thread(id, patch)?;
        self.emit_thread_upsert(updated.clone());
        Some(updated)
    }

    async fn close_session(&self, thread_id: &str, mut live: LiveSession) {
        self.flush_stream(thread_id, &mut live, Some("error"));
        self.end_activity(thread_id, &mut live);
        if let Some(pid) = live.client.pid() {
            self.tracker.unregister_session_root(pid);
        }
        live.client.dispose().await;
    }

    pub async fn send_message(
        self: &Arc<Self>,
        thread_id: &str,
        input: SendMessageInput,
    ) -> Result<SendMessageResult, String> {
        self.send_message_with_source(thread_id, input, None).await
    }

    pub async fn send_message_with_source(
        self: &Arc<Self>,
        thread_id: &str,
        input: SendMessageInput,
        source: Option<&str>,
    ) -> Result<SendMessageResult, String> {
        self.dispatch_turn(thread_id, input, source, None).await
    }

    async fn dispatch_turn(
        self: &Arc<Self>,
        thread_id: &str,
        input: SendMessageInput,
        source: Option<&str>,
        scheduled: Option<Vec<SendMessageInput>>,
    ) -> Result<SendMessageResult, String> {
        let mut thread = self
            .store
            .get_thread(thread_id)
            .ok_or_else(|| "Thread not found".to_string())?;

        // Check expectedSelection to prevent stale tab overrides
        if let Some(ref exp) = input.expected_selection {
            if exp.provider_instance_id != thread.provider_instance_id
                || exp.runtime_mode != thread.runtime_mode
                || exp.model != thread.model
                || exp.thinking_level != thread.thinking_level
            {
                return Err("對話設定已變更，請確認後再送出".to_string());
            }
        }

        // Apply optional inline selection overrides
        if input.provider_instance_id.is_some()
            || input.model.is_some()
            || input.thinking_level.is_some()
            || input.runtime_mode.is_some()
        {
            if let Some(updated) = self
                .patch_thread(
                    thread_id,
                    input.provider_instance_id.clone(),
                    None,
                    None,
                    input.model.clone(),
                    input.thinking_level,
                    input.runtime_mode,
                )
                .await
            {
                thread = updated;
            }
        }

        // Serialize claiming, publishing and enqueueing with the turn loop's dequeue.
        let event = {
            let steer = input.mode.as_deref() == Some("steer");
            let sessions = if steer { Some(self.sessions.lock().await) } else { None };
            let mut active = self.active_turns.lock();
            let busy = !active.insert(thread_id.to_string());
            if busy && scheduled.is_some() {
                return Err("對話仍在執行，排程已保留".into());
            }
            let mut payload = json!({
                "content": input.content, "attachments": input.attachments, "pending": busy, "mode": input.mode,
            });
            if let Some(src) = source {
                payload["source"] = json!(src);
            }
            let event = self.store.append_event(thread_id, "user_message", payload, None);
            self.emit_thread_event(event.clone());
            if busy {
                let mut queues = self.queued_messages.lock();
                let queue = queues.entry(thread_id.to_string()).or_default();
                if steer {
                    // Preserve arrival order within each priority, including during startup.
                    let pos = queue.partition_point(|(_, m)| m.mode.as_deref() == Some("steer"));
                    queue.insert(pos, (event.id.clone(), input));
                    if let Some(live) = sessions.as_ref().and_then(|map| map.get(thread_id)) {
                        live.steer_ready.notify_one();
                    }
                } else {
                    queue.push((event.id.clone(), input));
                }
                return Ok(SendMessageResult { thread, event, queued: true });
            }
            // Publish the remaining turns before the first can finish or a new send can overtake them.
            if let Some(followups) = scheduled.filter(|items| !items.is_empty()) {
                let mut queues = self.queued_messages.lock();
                let queue = queues.entry(thread_id.to_owned()).or_default();
                for next in followups {
                    let pending = self.store.append_event(thread_id, "user_message", json!({
                        "content": next.content, "attachments": next.attachments, "pending": true, "mode": "queue",
                    }), None);
                    queue.push((pending.id.clone(), next));
                    self.emit_thread_event(pending);
                }
            }
            self.stopped_threads.lock().remove(thread_id);
            event
        };

        let updated = self
            .store
            .update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    unread: Some(false),
                    auto_resume: thread.auto_resume.as_ref()
                        .filter(|ar| ar.provider_instance_id == thread.provider_instance_id)
                        .map(|_| None),
                    ..Default::default()
                },
            )
            .unwrap_or(thread);
        self.emit_thread_upsert(updated.clone());
        self.announce_child_run(thread_id).await;

        let mgr = self.clone();
        let tid = thread_id.to_string();
        let message_id = event.id.clone();
        tokio::spawn(async move {
            mgr.run_turn_loop(tid, message_id, input).await;
        });

        Ok(SendMessageResult {
            thread: updated,
            event,
            queued: false,
        })
    }

    /// Tells the parent of a subagent that it works again. Only the owner of a run announces
    /// it. Queued messages share that run and produce a single completion notification.
    async fn announce_child_run(&self, thread_id: &str) {
        let Some(child) = self.store.get_thread(thread_id) else { return };
        let Some(ref parent_id) = child.parent_thread_id else { return };
        self.emit_custom_event(parent_id, "subagent_spawned", json!({
            "childThreadId": child.id,
            "title": child.title,
            "providerInstanceName": child.provider_instance_name,
            "providerDriver": child.provider_driver,
            "providerBadge": child.provider_badge,
            "model": child.model,
        }));
        self.refresh_parent_after_child_change(parent_id).await;
    }

    async fn run_turn_loop(self: &Arc<Self>, thread_id: String, message_id: String, input: SendMessageInput) {
        let go_on = self.run_single_turn(&thread_id, &message_id, input).await;
        self.run_queue(&thread_id, go_on).await;
    }

    /// Runs what waits for the end of the last run, then gives up the conversation.
    async fn run_queue(self: &Arc<Self>, thread_id: &str, mut go_on: bool) {
        loop {
            let next = if go_on {
                let mut active = self.active_turns.lock();
                let mut q = self.queued_messages.lock();
                let popped = q.get_mut(thread_id).and_then(|list| {
                    if list.is_empty() {
                        None
                    } else {
                        Some(list.remove(0))
                    }
                });
                if popped.is_none() {
                    active.remove(thread_id);
                }
                popped
            } else {
                let mut active = self.active_turns.lock();
                self.cancel_waiting(thread_id);
                active.remove(thread_id);
                None
            };
            let Some((next_ev_id, next_input)) = next else {
                break;
            };
            self.announce_queued(thread_id, next_ev_id.clone()).await;
            if let Some(u) = self.store.update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(u);
            }
            go_on = self.run_single_turn(thread_id, &next_ev_id, next_input).await;
        }
        self.idle_changed.notify_one();
    }

    fn prompt_blocks(&self, thread: &Thread, input: &SendMessageInput, intro: PromptIntro, handoff: Option<&str>, caps: &PromptCapabilities) -> Vec<Value> {
        let mut text = String::new();
        if intro.first {
            text.push_str(&build_first_turn_intro(thread));
            text.push_str("\n\n");
        }
        text.push_str(handoff.unwrap_or(""));
        if !is_slash_command(&input.content) {
            match intro.role {
                Some(true) => text.push_str("<bot>Until the next runtime_info, answer briefly. For requested delegation, send only the goal, constraints and checks via delegate_task, then end the turn. Combine reports. Surface decisions, blockers and final results only.</bot>\n"),
                Some(false) => text.push_str("<runtime_info>Bot mode off. Resume normal replies.</runtime_info>\n"),
                None => {}
            }
            text.push_str(&build_turn_context_block(&input.content, &self.store));
        }
        text.push_str(&input.content);
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        if let Some(atts) = &input.attachments {
            blocks.extend(build_attachment_blocks(atts, caps));
        }
        blocks
    }

    async fn run_single_turn(
        self: &Arc<Self>,
        thread_id: &str,
        message_id: &str,
        input: SendMessageInput,
    ) -> bool {
        let Some(thread) = self.store.get_thread(thread_id) else {
            return false;
        };
        let Some(instance) = self.instances.get(&thread.provider_instance_id) else {
            self.fail_turn(thread_id, "Provider instance not found", None).await;
            return false;
        };

        let mut thread = thread;
        if let Some(path) = thread.worktree_path.as_deref().filter(|p| !Path::new(p).is_dir()) {
            let result = self.git.recover_worktree(
                Path::new(&thread.cwd), &self.paths.worktrees_dir, Path::new(path),
                thread.branch.as_deref(), thread_id,
            ).await;
            let (worktree, branch) = match result {
                Ok(pair) => pair,
                Err(e) => {
                    self.fail_turn(thread_id, &e, None).await;
                    self.notify_parent_thread(&thread, "error", &e).await;
                    return false;
                }
            };
            let live = self.sessions.lock().await.remove(thread_id);
            if let Some(mut live) = live {
                self.end_activity(thread_id, &mut live);
                live.client.dispose().await;
            }
            let fresh = thread.branch.as_deref() != Some(&branch);
            let patch = ThreadPatch {
                worktree_path: Some(Some(worktree.to_string_lossy().into_owned())),
                branch: Some(Some(branch.clone())),
                base_commit: if fresh { Some(self.git.get_head_commit(&worktree).await) } else { None },
                ..Default::default()
            };
            let Some(updated) = self.store.update_thread(thread_id, patch) else { return false };
            thread = updated;
            self.emit_thread_upsert(thread.clone());
            let message = if fresh {
                format!("原工作目錄和分支已移除，已從專案 HEAD 建立獨立分支 {branch}。")
            } else {
                format!("原工作目錄已移除，已重新開啟分支 {branch}。")
            };
            let notice = self.store.append_event(thread_id, "system_notice", json!({"content": message}), None);
            self.emit_thread_event(notice);
        }
        if thread.worktree_path.is_none() && !Path::new(&thread.cwd).is_dir() {
            let reason = format!("找不到專案目錄：{}", thread.cwd);
            self.fail_turn(thread_id, &reason, None).await;
            self.notify_parent_thread(&thread, "error", &reason).await;
            return false;
        }
        let work_dir = thread
            .worktree_path
            .clone()
            .unwrap_or_else(|| thread.cwd.clone());
        let turn_start_seq = self.store.get_latest_event_seq(thread_id);
        if self.stopped_threads.lock().contains(thread_id) { return false; }

        // Ensure live ACP session
        let (client, session_id, prompt_caps) =
            match self.ensure_live_session(&thread, &instance, &work_dir).await {
                Ok(triple) => triple,
                Err(e) => {
                    if self.stopped_threads.lock().remove(thread_id) {
                        return false;
                    }
                    self.fail_turn(thread_id, &e, None).await;
                    if let Some(updated) = self.store.get_thread(thread_id) {
                        self.notify_parent_thread(&updated, "error", &e).await;
                    }
                    return false;
                }
            };

        if self.stopped_threads.lock().contains(thread_id) { return false; }
        // Mark busy & determine first-turn intro injection
        let is_command = is_slash_command(&input.content);
        let (needs_intro, steer_ready) = {
            let mut map = self.sessions.lock().await;
            if let Some(s) = map.get_mut(thread_id) {
                self.prompt_began(s);
                s.assistant_buffer.clear();
                s.used_tool = false;
                let intro = PromptIntro::next(&mut s.prompted_as_bot, thread.bot, is_command);
                (intro, s.steer_ready.clone())
            } else {
                return false;
            }
        };

        let handoff = self.catch_up(&thread, message_id, is_command).await;
        if self.stopped_threads.lock().contains(thread_id) { return false; }
        let blocks = self.prompt_blocks(&thread, &input, needs_intro, handoff.as_deref(), &prompt_caps);
        let prompt = client.session_prompt(&session_id, blocks);
        tokio::pin!(prompt);
        // Only the turn owner sends ACP requests. A steer arriving during startup
        // is picked up after the first poll has written the original prompt.
        let mut can_steer = prompt_caps.steering;
        steer_ready.notify_one();
        let mut prompt_res = loop {
            tokio::select! {
                biased;
                result = &mut prompt => break result,
                _ = steer_ready.notified(), if can_steer => {
                    let next = self.queued_messages.lock().get_mut(thread_id).and_then(|q| {
                        // Agents take steered text literally, so a command waits to be the next prompt.
                        // Whatever was sent after it waits too, which keeps the order.
                        q.first().filter(|(_, m)| {
                            m.mode.as_deref() == Some("steer") && !is_slash_command(&m.content)
                        })?;
                        Some(q.remove(0))
                    });
                    let Some((id, msg)) = next else { continue };
                    let blocks = self.prompt_blocks(&thread, &msg, PromptIntro::default(), None, &prompt_caps);
                    let result = client.request("_session/steering", json!({
                        "sessionId": session_id, "prompt": blocks,
                        "_meta": {"steering": {"idleBehavior": "promptRequired"}}
                    }), 30_000).await;
                    let outcome = result.as_ref().ok().and_then(|v| v["outcome"].as_str());
                    let status = if matches!(outcome, Some("injected" | "startedNewTurn")) {
                        steer_ready.notify_one();
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.mark_sent(thread_id, s, id);
                            if outcome == Some("startedNewTurn") {
                                self.deliver_unread(thread_id, s);
                            }
                            continue;
                        }
                        // The session was stopped before the message could be read.
                        "cancelled"
                    } else if self.stopped_threads.lock().contains(thread_id) {
                        "cancelled"
                    } else if matches!(outcome, Some("promptRequired" | "failed"))
                        || result.as_ref().is_err_and(|e| e.ends_with("(-32601)"))
                    {
                        // An explicit refusal is safe to retry as the next prompt.
                        self.queued_messages.lock().entry(thread_id.to_owned()).or_default()
                            .insert(0, (id, msg));
                        can_steer = false;
                        continue;
                    } else {
                        // Transport failures do not prove non-delivery. Never replay blindly.
                        self.emit_custom_event(thread_id, "system_notice", json!({
                            "content": format!("無法確認引導訊息是否送達：{}", result.err().unwrap_or_else(|| "未知回應".into()))
                        }));
                        "cancelled"
                    };
                    self.emit_custom_event(thread_id, "status_change", json!({"messageId":id,"status":status}));
                }
            }
        };
        client.drain_updates().await;

        // Flush & finalize turn buffers
        let was_stopped = self.stopped_threads.lock().remove(thread_id);
        if let (false, Ok(_), Some(s)) = (was_stopped, &prompt_res, self.sessions.lock().await.get_mut(thread_id)) {
            if let Some(notice) = trailing_quota_notice(&s.assistant_buffer).map(str::to_owned) {
                // The notice is a failure, not work the agent did.
                let end = s.assistant_buffer.trim_end().rfind('\n').unwrap_or(0);
                s.assistant_buffer.truncate(end);
                prompt_res = Err(notice);
            }
        }
        let stop_reason = match &prompt_res {
            _ if was_stopped => "cancelled",
            Ok(result) => result["stopReason"].as_str().unwrap_or("end_turn"),
            Err(err) if err.to_lowercase().contains("cancel") => "cancelled",
            Err(_) => "error",
        };
        let (cleaned, used_tool) = {
            let mut map = self.sessions.lock().await;
            if let Some(s) = map.get_mut(thread_id) {
                self.settle_unread(thread_id, s, if prompt_res.is_ok() { "delivered" } else { "cancelled" });
                self.flush_stream(thread_id, s, Some(stop_reason));
                let answer = strip_agent_notices(&std::mem::take(&mut s.assistant_buffer));
                self.keep_up(thread_id, s, prompt_res.is_ok() || s.used_tool || !answer.trim().is_empty());
                self.prompt_ended(thread_id, s);
                (answer, s.used_tool)
            } else {
                (String::new(), false)
            }
        };
        if was_stopped { return false; }
        match prompt_res {
            Ok(res_val) => {
                self.early_resumes.lock().remove(thread_id);
                if let Some(ctx) = extract_context_usage(&res_val) {
                    let _ = self.store.update_thread(
                        thread_id,
                        ThreadPatch {
                            context_used: ctx.used,
                            context_max: ctx.max,
                            ..Default::default()
                        },
                    );
                }
                // Update diff summary
                let diff = self
                    .git
                    .get_diff_summary(&work_dir, thread.base_commit.as_deref())
                    .await;
                let (diff_added, diff_removed) = if diff.source != "unavailable" {
                    (Some(diff.added), Some(diff.removed))
                } else {
                    (None, None)
                };

                if self.store.get_app_settings().compact_completed_turns {
                    let _ = self.store.compact_thread_turn(thread_id, turn_start_seq, true);
                }

                let queued = self.queued_messages.lock().get(thread_id).is_some_and(|q| !q.is_empty());
                if let Some(updated) = self.store.update_thread(
                    thread_id,
                    ThreadPatch {
                        status: Some(if queued { ThreadStatus::Running } else { ThreadStatus::Idle }),
                        unread: Some(!queued),
                        diff_added,
                        diff_removed,
                        ..Default::default()
                    },
                ) {
                    self.emit_thread_upsert(updated.clone());
                    if queued { return true; }
                    let summary = if !cleaned.is_empty() {
                        cleaned.clone()
                    } else {
                        "Finished".to_string()
                    };
                    self.notify_parent_thread(&updated, "completed", &summary)
                        .await;
                }

                true
            }
            Err(err_msg) => {
                let rate_limited = is_rate_limit_error(&err_msg);
                if rate_limited {
                    // Command announcements, thoughts and incoming queue entries are not
                    // evidence that the agent received or acted on the original request.
                    self.schedule_interrupted_turn(&thread, input, used_tool || !cleaned.trim().is_empty(), &err_msg);
                }
                self.fail_turn(
                    thread_id,
                    &err_msg,
                    rate_limited.then_some("rate_limit"),
                )
                .await;
                if let Some(updated) = self.store.get_thread(thread_id) {
                    self.notify_parent_thread(&updated, "error", &err_msg).await;
                }
                false
            }
        }
    }

    async fn fail_turn(&self, thread_id: &str, message: &str, reason: Option<&str>) {
        let mut payload = json!({ "message": message });
        if let Some(r) = reason {
            payload["reason"] = json!(r);
        }
        let ev = self.store.append_event(thread_id, "error", payload, None);
        self.emit_thread_event(ev);
        if let Some(updated) = self.store.update_thread(
            thread_id,
            ThreadPatch {
                status: Some(ThreadStatus::Error),
                unread: Some(true),
                ..Default::default()
            },
        ) {
            self.emit_thread_upsert(updated);
        }
    }

    async fn ensure_live_session(
        self: &Arc<Self>,
        thread: &Thread,
        instance: &ProviderInstance,
        work_dir: &str,
    ) -> Result<(Arc<AcpClient>, String, PromptCapabilities), String> {
        let outdated = {
            let mut map = self.sessions.lock().await;
            match map.get(&thread.id) {
                Some(s) if s.provider_instance_id != instance.id => map.remove(&thread.id),
                _ => None,
            }
        };
        if let Some(live) = outdated {
            self.close_session(&thread.id, live).await;
        }
        let existing_live = {
            let map = self.sessions.lock().await;
            map.get(&thread.id).and_then(|s| {
                if s.client.is_running() && s.provider_instance_id == instance.id {
                    let needs_reconfig = s.configured_model != thread.model
                        || s.configured_thinking != thread.thinking_level
                        || s.configured_mode != thread.runtime_mode;
                    Some((
                        s.client.clone(),
                        s.session_id.clone(),
                        s.options.clone(),
                        s.prompt_capabilities.clone(),
                        needs_reconfig,
                    ))
                } else {
                    None
                }
            })
        };
        if let Some((client, session_id, mut opts, caps, needs_reconfig)) = existing_live {
            if needs_reconfig {
                let changed = configure_acp_session(
                    &client,
                    &session_id,
                    &mut opts,
                    &thread.model,
                    thread.thinking_level,
                    thread.runtime_mode,
                )
                .await;
                self.report_model_failure(&thread.id, &thread.model, changed);
                let mut map = self.sessions.lock().await;
                if let Some(s) = map.get_mut(&thread.id) {
                    s.options = opts;
                    s.configured_model = thread.model.clone();
                    s.configured_thinking = thread.thinking_level;
                    s.configured_mode = thread.runtime_mode;
                }
            }
            return Ok((client, session_id, caps));
        }

        let (client, mut event_rx, init_res) = self.launch_agent(instance, work_dir).await?;
        if let Some(pid) = client.pid() {
            self.tracker
                .register_session_root(&thread.id, &thread.title, pid);
        }
        let supports_load = can_load_session(&init_res);
        let prompt_caps_val = init_res
            .get("agentCapabilities")
            .and_then(|c| c.get("promptCapabilities"));
        let prompt_caps = PromptCapabilities {
            steering: init_res.pointer("/_meta/steering/supported") == Some(&Value::Bool(true)),
            image: prompt_caps_val
                .and_then(|p| p.get("image"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            audio: prompt_caps_val
                .and_then(|p| p.get("audio"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            embedded_context: prompt_caps_val
                .and_then(|p| p.get("embeddedContext"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        };

        let mcp_servers = self.mcp_servers(&thread.id);
        // After other accounts had the conversation, this one goes on in its earlier session.
        let known_session = thread.acp_session_id.clone().or_else(|| {
            self.store.get_agent_session(&thread.id, &instance.id).map(|s| s.session_id)
        });
        let loaded = match (known_session, supports_load) {
            (Some(prev_sid), true) => match client.session_load(&prev_sid, work_dir, mcp_servers.clone()).await {
                Ok(raw) => Some((prev_sid, raw)),
                Err(e) => {
                    eprintln!("[acp] could not reopen session {prev_sid}: {e}");
                    None
                }
            },
            _ => None,
        };
        let continues = loaded.is_some() && thread.acp_session_id.is_some();
        let (session_id, raw_session) = match loaded {
            Some(session) => session,
            None => match client.session_new(work_dir, mcp_servers).await {
                Ok(session) => session,
                Err(e) => {
                    client.dispose().await;
                    return Err(e);
                }
            },
        };

        // session/load replays the transcript before its response. It is already in
        // our database. Keep session metadata without replaying messages.
        let mut initial_title = raw_session.get("title").cloned();
        let mut initial_commands = raw_session.get("availableCommands").filter(|v| v.is_array()).cloned();
        while let Ok(event) = event_rx.try_recv() {
            if let AcpEvent::Update(p) = event {
                if p.get("sessionId").and_then(Value::as_str).is_some_and(|id| id != session_id) {
                    continue;
                }
                if p.pointer("/update/sessionUpdate").and_then(Value::as_str) == Some("session_info_update") {
                    if let Some(title) = p.pointer("/update/title").filter(|v| v.is_string()) {
                        initial_title = Some(title.clone());
                    }
                } else if p.pointer("/update/sessionUpdate").and_then(Value::as_str) == Some("available_commands_update") {
                    if let Some(commands) = p.pointer("/update/availableCommands").filter(|v| v.is_array()) {
                        initial_commands = Some(commands.clone());
                    }
                }
            }
        }
        if let Some(title) = initial_title {
            self.apply_agent_title(&thread.id, &title);
        }
        let mut opts = parse_session_options(&raw_session);
        if !opts.models.is_empty() {
            self.instances
                .record_models(&instance.id, opts.models.clone(), opts.current.as_deref());
        }

        // Apply model, thinkingLevel, runtimeMode if supported
        let changed = configure_acp_session(
            &client,
            &session_id,
            &mut opts,
            &thread.model,
            thread.thinking_level,
            thread.runtime_mode,
        )
        .await;
        self.report_model_failure(&thread.id, &thread.model, changed);

        let mut live = LiveSession {
            client: client.clone(),
            session_id: session_id.clone(),
            provider_instance_id: instance.id.clone(),
            driver: instance.driver,
            options: opts,
            prompt_capabilities: prompt_caps.clone(),
            configured_model: thread.model.clone(),
            configured_thinking: thread.thinking_level,
            configured_mode: thread.runtime_mode,
            last_activity: std::time::Instant::now(),
            busy: false,
            steer_ready: Default::default(),
            prompted_as_bot: None,
            knowledge: if continues { Knowledge::UpToDate } else { Knowledge::Behind },
            pending_approvals: HashMap::new(),
            pending_forms: HashMap::new(),
            stream: None,
            stream_text: String::new(),
            assistant_buffer: String::new(),
            used_tool: false,
            commands: None,
            activity: Activity::default(),
        };
        if let Some(commands) = initial_commands {
            self.publish_commands(&thread.id, &mut live, &commands);
        }
        self.sessions.lock().await.insert(thread.id.clone(), live);

        // ACP draft subagents share the transport. Never merge their output
        // (including tool calls and thought chunks) into the root transcript.
        let owner = Arc::downgrade(&client);
        let root_session = session_id.clone();
        let mgr = self.clone();
        let tid = thread.id.clone();
        tokio::spawn(async move {
            let mut announced = std::collections::HashSet::new();
            while let Some(ev) = event_rx.recv().await {
                if let AcpEvent::Barrier(done) = &ev {
                    done.notify_one();
                    continue;
                }
                if !mgr.sessions.lock().await.get(&tid).is_some_and(|s| owner.ptr_eq(&Arc::downgrade(&s.client))) {
                    break;
                }
                if let AcpEvent::Update(params) = &ev {
                    let kind = params.pointer("/update/sessionUpdate").and_then(Value::as_str);
                    if matches!(kind, Some("subagent_update" | "subagent_spawned" | "subagent_state_update")) {
                        let id = params.pointer("/update/subagentSessionId").or_else(|| params.pointer("/update/sessionId"));
                        if let Some(id) = id.and_then(Value::as_str) {
                            if announced.insert(id.to_owned()) {
                                let notice = mgr.store.append_event(&tid, "system_notice", json!({
                                    "content": "偵測到供應商內建子代理，未透過 tavcode 委派。",
                                    "reason": "provider_subagent",
                                    "sessionId": id,
                                }), None);
                                mgr.emit_thread_event(notice);
                            }
                        }
                        continue;
                    }
                    if params.get("sessionId").and_then(Value::as_str).is_some_and(|id| id != root_session) {
                        continue;
                    }
                }
                mgr.handle_acp_event(&tid, ev).await;
            }
        });

        Ok((client, session_id, prompt_caps))
    }

    /// Starts the process of an account and greets it. Also returns what it can do.
    async fn launch_agent(
        &self,
        instance: &ProviderInstance,
        work_dir: &str,
    ) -> Result<(Arc<AcpClient>, tokio::sync::mpsc::UnboundedReceiver<AcpEvent>, Value), String> {
        let (command, mut args) = self
            .runtimes
            .resolve_executable(instance.driver, instance.command.as_deref())
            .ok_or_else(|| format!("ACP runtime for \"{}\" is not installed", instance.driver.as_str()))?;
        args.extend(instance.launch_args.iter().flatten().cloned());
        let env = self.instances.build_env(instance, None);
        let session_meta = (instance.driver == DriverKind::Claude && cfg!(windows)).then(claude_session_meta);
        let (client, events) = AcpClient::spawn(&command, &args, work_dir, &env, session_meta)?;
        match client.initialize(instance.driver).await {
            Ok(init) => Ok((client, events, init)),
            Err(e) => {
                client.dispose().await;
                Err(e)
            }
        }
    }

    /// The MCP servers of every agent, with tavcode's own first.
    fn mcp_servers(&self, thread_id: &str) -> Vec<Value> {
        let own = build_mcp_http_server(&self.mcp_endpoint_url.lock(), &self.issue_mcp_token(thread_id));
        let custom = self.store.get_custom_mcp_servers();
        std::iter::once(own)
            .chain(custom.iter().filter(|s| s.enabled != Some(false)).map(build_custom_mcp_server))
            .collect()
    }

    fn report_model_failure(&self, thread_id: &str, model: &str, changed: Result<(), String>) {
        if let Err(e) = changed {
            self.emit_custom_event(thread_id, "system_notice", json!({
                "content": format!("無法切換到模型 {model}，仍使用原本的模型：{e}"), "reason": "model_unchanged",
            }));
        }
    }

    // Commit each uninterrupted run in place. Reusing its id lets both clients
    // replace the live text even when a tool or queued message arrived meanwhile.
    fn flush_stream(&self, thread_id: &str, live: &mut LiveSession, stop_reason: Option<&str>) {
        let Some(stream) = live.stream.take() else { return };
        let text = std::mem::take(&mut live.stream_text);
        let (kind, payload) = if stream.kind == "assistant_delta" {
            let mut payload = json!({"content":strip_agent_notices(&text), "_streamKey":stream.id,
                // The row is saved when the answer ends; clients also show when it began.
                "_streamStartedAt":stream.created_at});
            if let Some(reason) = stop_reason {
                payload["stopReason"] = json!(reason);
            }
            if let Some(phase) = &live.activity.phase {
                payload["phase"] = json!(phase);
            }
            ("assistant_message", payload)
        } else {
            ("thinking_delta", json!({"text":text, "_streamKey":stream.id}))
        };
        let event = self.store.append_event(thread_id, kind, payload, Some(stream.id));
        self.emit_thread_event(event);
    }

    fn publish_commands(&self, thread_id: &str, live: &mut LiveSession, commands: &Value) {
        if !commands.is_array() || live.commands.as_ref() == Some(commands) {
            return;
        }
        live.commands = Some(commands.clone());
        self.emit_custom_event(thread_id, "status_change", json!({
            "status": "commands", "providerInstanceId": live.provider_instance_id, "commands": commands,
        }));
    }

    fn apply_agent_title(&self, thread_id: &str, value: &Value) {
        let Some(raw) = value.as_str() else { return };
        let title = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if matches!(title.to_ascii_lowercase().as_str(), "" | "new thread" | "new chat" | "untitled" | "新對話") {
            return;
        }
        let title: String = title.chars().take(120).collect();
        match self.store.apply_agent_title(thread_id, &title) {
            Ok(Some(thread)) => self.emit_thread_upsert(thread),
            Ok(None) => {}
            Err(err) => eprintln!("[acp] failed to update thread title: {err}"),
        }
    }

    async fn handle_acp_event(self: &Arc<Self>, thread_id: &str, event: AcpEvent) {
        match event {
            AcpEvent::Update(params) => {
                let update = params.get("update").unwrap_or(&params);
                let kind_str = update
                    .get("sessionUpdate")
                    .or_else(|| update.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                let handled = self.sessions.lock().await.get_mut(thread_id)
                    .is_some_and(|s| self.observe(thread_id, s, kind_str, update));
                if handled {
                    return;
                }
                if kind_str == "session_info_update" {
                    self.apply_agent_title(thread_id, &update["title"]);
                    return;
                }
                let kind = match kind_str {
                    "agent_message_chunk" => Some("assistant_delta"),
                    "agent_thought_chunk" => Some("thinking_delta"),
                    _ => None,
                };
                if kind.is_some() || matches!(kind_str, "tool_call" | "tool_call_update" | "plan" | "available_commands_update") {
                    let mut map = self.sessions.lock().await;
                    let Some(s) = map.get_mut(thread_id) else { return };
                    // Metadata must not split a streaming answer into separate messages.
                    if kind_str == "available_commands_update" {
                        self.publish_commands(thread_id, s, &update["availableCommands"]);
                        return;
                    }
                    if s.busy && matches!(kind_str, "tool_call" | "tool_call_update") {
                        s.used_tool = true;
                    }
                    // A previous tool can report progress in the middle of a sentence.
                    let phase = update.pointer("/_meta/jetbrains/air/phase").and_then(Value::as_str);
                    let new_phase = phase.is_some() && s.activity.phase.is_some() && phase != s.activity.phase.as_deref();
                    if kind_str != "tool_call_update"
                        && s.stream.as_ref().is_some_and(|ev| Some(ev.kind.as_str()) != kind || new_phase)
                    {
                        self.flush_stream(thread_id, s, None);
                    }
                    if kind_str == "tool_call" {
                        s.activity.phase = None;
                    }
                    if let Some(kind) = kind {
                        let content = &update["content"];
                        let text = match content["type"].as_str() {
                            Some("image") => save_agent_image(content),
                            _ => content["text"].as_str().unwrap_or("").to_owned(),
                        };
                        // Adapter banners arrive as one complete chunk.
                        let banner = kind == "assistant_delta"
                            && !text.trim().is_empty()
                            && strip_agent_notices(&text).is_empty();
                        if text.is_empty() || banner || !self.begin_own_work(thread_id, s) { return; }
                        let text = text.as_str();
                        if kind == "assistant_delta" && phase.is_some() {
                            s.activity.phase = phase.map(str::to_owned);
                        }
                        // Shown as the turn's error instead of as part of the answer.
                        if kind == "assistant_delta" && text.trim().lines().count() == 1
                            && trailing_quota_notice(text).is_some()
                        {
                            s.assistant_buffer.push('\n');
                            s.assistant_buffer.push_str(text);
                            return;
                        }
                        let stream = s.stream.get_or_insert_with(|| {
                            let id = format!("evt_{}", &Uuid::new_v4().simple().to_string()[..12]);
                            ThreadEvent {
                                seq: 0, thread_id: thread_id.to_owned(), kind: kind.to_owned(),
                                payload: json!({"_streamKey":id, "_chunk":0}), id, created_at: now_iso(),
                            }
                        });
                        stream.payload["_chunk"] = json!(stream.payload["_chunk"].as_u64().unwrap_or(0) + 1);
                        s.stream_text.push_str(text);
                        if kind == "assistant_delta" { s.assistant_buffer.push_str(text); }
                        let mut ev = stream.clone();
                        ev.payload["text"] = json!(text);
                        self.emit_thread_event(ev);
                        return;
                    }
                }
                match kind_str {
                    "config_option_update" => {
                        if update.get("configOptions").is_some() {
                            let parsed = parse_session_options(update);
                            if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                                if parsed.model.is_some() {
                                    s.options.model = parsed.model;
                                }
                                if parsed.mode.is_some() {
                                    s.options.mode = parsed.mode;
                                }
                                if parsed.effort.is_some() {
                                    s.options.effort = parsed.effort;
                                }
                                if !parsed.models.is_empty() {
                                    s.options.models = parsed.models;
                                }
                                if parsed.current.is_some() {
                                    s.options.current = parsed.current;
                                }
                            }
                        }
                    }
                    "tool_call" => {
                        let ev = self.store.append_event(
                            thread_id,
                            "tool_call",
                            update.clone(),
                            None,
                        );
                        self.emit_thread_event(ev);
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.note_file_delivery(thread_id, s, update);
                        }
                    }
                    "tool_call_update" => {
                        let ev = self.store.append_event(
                            thread_id,
                            "tool_update",
                            update.clone(),
                            None,
                        );
                        self.emit_thread_event(ev);
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.note_file_delivery(thread_id, s, update);
                            self.read_after_tools(thread_id, s, update);
                        }
                    }
                    "plan" => {
                        let ev = self.store.append_event(thread_id, "plan", update.clone(), None);
                        self.emit_thread_event(ev);
                    }
                    "usage_update" => {
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.read_after_answer(thread_id, s, update);
                        }
                        if let Some(ctx) = extract_context_usage(update) {
                            if let Some(updated) = self.store.update_thread(
                                thread_id,
                                ThreadPatch {
                                    context_used: ctx.used,
                                    context_max: ctx.max,
                                    ..Default::default()
                                },
                            ) {
                                self.emit_thread_upsert(updated);
                            }
                        }
                    }
                    _ => {}
                }
            }
            AcpEvent::PermissionRequest {
                request_id,
                rpc_id,
                params,
            } => {
                let options = params
                    .get("options")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let is_full_access = self
                    .store
                    .get_thread(thread_id)
                    .is_some_and(|t| t.runtime_mode == RuntimeMode::FullAccess);
                if is_full_access {
                    let allow_opt = options
                        .iter()
                        .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some("allow_always"))
                        .or_else(|| {
                            options
                                .iter()
                                .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some("allow_once"))
                        })
                        .or_else(|| {
                            options.iter().find(|o| {
                                o.get("kind")
                                    .and_then(|v| v.as_str())
                                    .is_some_and(|k| k.starts_with("allow"))
                            })
                        })
                        .and_then(|o| o.get("optionId").and_then(|v| v.as_str()))
                        .map(String::from);
                    let outcome = if let Some(oid) = allow_opt {
                        json!({ "outcome": "selected", "optionId": oid })
                    } else {
                        json!({ "outcome": "cancelled" })
                    };
                    if let Some(live) = self.sessions.lock().await.get(thread_id) {
                        live.client.respond_permission(rpc_id, outcome);
                    }
                    return;
                }
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        self.begin_own_work(thread_id, s);
                        s.pending_approvals.insert(
                            request_id.clone(),
                            PendingApproval {
                                rpc_id,
                                options: options.clone(),
                            },
                        );
                    }
                }
                let ev = self.store.append_event(
                    thread_id,
                    "approval_request",
                    json!({
                        "requestId": request_id,
                        "toolCall": params.get("toolCall"),
                        "options": options,
                    }),
                    None,
                );
                self.emit_thread_event(ev);
                if let Some(updated) = self.store.update_thread(
                    thread_id,
                    ThreadPatch {
                        status: Some(ThreadStatus::NeedsApproval),
                        unread: Some(true),
                        ..Default::default()
                    },
                ) {
                    self.emit_thread_upsert(updated);
                }
            }
            AcpEvent::FormRequest { rpc_id, params } => {
                let request_id = Uuid::new_v4().to_string();
                let message = params
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let fields: Vec<FormField> = parse_form_fields(params.get("requestedSchema"));
                if fields.is_empty() {
                    if let Some(s) = self.sessions.lock().await.get(thread_id) {
                        s.client.respond_form(rpc_id, json!({ "action": "cancel" }));
                    }
                    return;
                }
                let is_async = params
                    .get("_meta")
                    .and_then(|m| m.get("codex"))
                    .and_then(|c| c.get("delivery"))
                    .and_then(|d| d.as_str())
                    == Some("async");
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        self.begin_own_work(thread_id, s);
                        s.pending_forms.insert(
                            request_id.clone(),
                            PendingForm {
                                rpc_id,
                                fields: fields.clone(),
                                is_async,
                            },
                        );
                    }
                }
                self.set_question(thread_id, &request_id, true);
                let ev = self.store.append_event(
                    thread_id,
                    "form_request",
                    json!({
                        "requestId": request_id,
                        "fields": fields,
                        "async": is_async,
                        "message": message,
                    }),
                    None,
                );
                self.emit_thread_event(ev);
                if !is_async {
                    if let Some(updated) = self.store.update_thread(
                        thread_id,
                        ThreadPatch {
                            status: Some(ThreadStatus::NeedsApproval),
                            unread: Some(true),
                            ..Default::default()
                        },
                    ) {
                        self.emit_thread_upsert(updated);
                    }
                }
            }
            AcpEvent::FormCancel(cancel_rpc_id) => {
                let mut cancelled_id = None;
                let mut still_waiting = false;
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        if let Some((k, _)) = s
                            .pending_forms
                            .iter()
                            .find(|(_, f)| f.rpc_id == cancel_rpc_id)
                        {
                            cancelled_id = Some(k.clone());
                        }
                        if let Some(ref k) = cancelled_id {
                            s.pending_forms.remove(k);
                        }
                        still_waiting = !s.pending_approvals.is_empty()
                            || s.pending_forms.values().any(|f| !f.is_async);
                    }
                }
                if let Some(rid) = cancelled_id {
                    self.set_question(thread_id, &rid, false);
                    let ev = self.store.append_event(
                        thread_id,
                        "form_resolved",
                        json!({ "requestId": rid, "status": "cancelled" }),
                        None,
                    );
                    self.emit_thread_event(ev);
                    if !still_waiting {
                        if let Some(updated) = self.store.update_thread(
                            thread_id,
                            ThreadPatch {
                                status: Some(ThreadStatus::Running),
                                ..Default::default()
                            },
                        ) {
                            self.emit_thread_upsert(updated);
                        }
                    }
                }
            }
            AcpEvent::Barrier(done) => done.notify_one(),
            AcpEvent::Stderr(_) => {}
            AcpEvent::Exit(_) => {
                if let Some(mut live) = self.sessions.lock().await.remove(thread_id) {
                    let worked = live.used_tool || !live.assistant_buffer.trim().is_empty();
                    self.flush_stream(thread_id, &mut live, Some("error"));
                    self.end_activity(thread_id, &mut live);
                    self.keep_up(thread_id, &mut live, worked);
                    if let Some(pid) = live.client.pid() {
                        self.tracker.unregister_session_root(pid);
                    }
                }
            }
        }
    }

    pub async fn stop_session(self: &Arc<Self>, thread_id: &str, reason: &str) -> Option<Thread> {
        self.store.get_thread(thread_id)?;
        self.stopped_threads.lock().insert(thread_id.to_string());
        self.cancel_waiting(thread_id);
        self.skip_notes(thread_id);
        self.cancel_waits(thread_id);
        let live_opt = self.sessions.lock().await.remove(thread_id);
        if let Some(mut live) = live_opt {
            let worked = live.used_tool || !live.assistant_buffer.trim().is_empty();
            self.flush_stream(thread_id, &mut live, Some("cancelled"));
            self.end_activity(thread_id, &mut live);
            self.keep_up(thread_id, &mut live, worked);
            live.client.session_cancel(&live.session_id);
            for (req_id, pending) in live.pending_approvals {
                live.client
                    .respond_permission(pending.rpc_id, json!({ "outcome": "cancelled" }));
                let ev = self.store.append_event(
                    thread_id,
                    "approval_resolved",
                    json!({ "requestId": req_id, "decision": "cancelled" }),
                    None,
                );
                self.emit_thread_event(ev);
            }
            for (req_id, form) in live.pending_forms {
                live.client
                    .respond_form(form.rpc_id, json!({ "action": "cancel" }));
                let ev = self.store.append_event(
                    thread_id,
                    "form_resolved",
                    json!({ "requestId": req_id, "status": "cancelled" }),
                    None,
                );
                self.emit_thread_event(ev);
            }
            if let Some(pid) = live.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            live.client.dispose().await;
        }
        // Cancel pending secrets
        if let Some(map) = self.pending_secrets.lock().remove(thread_id) {
            for (req_id, sec) in map {
                let _ = sec.tx.send(None);
                self.set_question(thread_id, &req_id, false);
                let ev = self.store.append_event(
                    thread_id,
                    "secret_resolved",
                    json!({ "requestId": req_id, "status": "cancelled" }),
                    None,
                );
                self.emit_thread_event(ev);
            }
        }
        let ev = self.store.append_event(
            thread_id,
            "status_change",
            json!({ "status": "stopped", "reason": reason }),
            None,
        );
        self.emit_thread_event(ev);
        let updated = self.store.update_thread(
            thread_id,
            ThreadPatch {
                status: Some(ThreadStatus::Stopped),
                ..Default::default()
            },
        )?;
        self.emit_thread_upsert(updated.clone());
        self.notify_parent_thread(&updated, "stopped", reason).await;
        Some(updated)
    }

    pub async fn approve(&self, thread_id: &str, input: ApprovalDecisionInput) -> bool {
        let still_waiting = {
            let mut map = self.sessions.lock().await;
            let Some(live) = map.get_mut(thread_id) else {
                return false;
            };
            let Some(pending) = live.pending_approvals.remove(&input.request_id) else {
                return false;
            };
            let selected_id = input.option_id.or_else(|| {
                let wanted = match input.decision.as_str() {
                    "approve_always" => "allow_always",
                    "approve" => "allow_once",
                    "deny_always" => "reject_always",
                    _ => "reject_once",
                };
                pending
                    .options
                    .iter()
                    .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some(wanted))
                    .and_then(|o| o.get("optionId").and_then(|v| v.as_str()))
                    .map(String::from)
            });
            let outcome = if let Some(oid) = selected_id {
                json!({ "outcome": "selected", "optionId": oid })
            } else {
                json!({ "outcome": "cancelled" })
            };
            live.client.respond_permission(pending.rpc_id, outcome);
            !live.pending_approvals.is_empty()
                || live.pending_forms.values().any(|f| !f.is_async)
        };

        let ev = self.store.append_event(
            thread_id,
            "approval_resolved",
            json!({ "requestId": input.request_id, "decision": input.decision }),
            None,
        );
        self.emit_thread_event(ev);
        if !still_waiting {
            if let Some(updated) = self.store.update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        true
    }

    pub async fn answer_form(&self, thread_id: &str, reply: FormReply) -> bool {
        let still_waiting = {
            let mut map = self.sessions.lock().await;
            let Some(live) = map.get_mut(thread_id) else {
                return false;
            };
            let Some(form) = live.pending_forms.remove(&reply.request_id) else {
                return false;
            };
            let payload = if reply.action == "accept" {
                json!({ "action": "accept", "content": reply.content.unwrap_or_default() })
            } else if reply.action == "decline" || reply.action == "cancel" {
                json!({ "action": reply.action })
            } else {
                live.pending_forms.insert(reply.request_id, form);
                return false;
            };
            let _ = form.fields;
            let _ = form.is_async;
            live.client.respond_form(form.rpc_id, payload);
            !live.pending_approvals.is_empty()
                || live.pending_forms.values().any(|f| !f.is_async)
        };

        self.set_question(thread_id, &reply.request_id, false);
        let status = match reply.action.as_str() {
            "accept" => "submitted",
            "decline" => "declined",
            _ => "cancelled",
        };
        let ev = self.store.append_event(
            thread_id,
            "form_resolved",
            json!({ "requestId": reply.request_id, "status": status }),
            None,
        );
        self.emit_thread_event(ev);
        if !still_waiting {
            if let Some(updated) = self.store.update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        true
    }

    pub fn request_secret(
        &self,
        thread_id: &str,
        label: &str,
        description: Option<&str>,
    ) -> (String, oneshot::Receiver<Option<String>>) {
        let request_id = format!("sec_{}", Uuid::new_v4().simple());
        let (tx, rx) = oneshot::channel();
        self.pending_secrets
            .lock()
            .entry(thread_id.to_string())
            .or_default()
            .insert(request_id.clone(), PendingSecret { tx });
        self.set_question(thread_id, &request_id, true);
        let ev = self.store.append_event(
            thread_id,
            "secret_request",
            json!({
                "requestId": request_id,
                "label": label,
                "description": description,
            }),
            None,
        );
        self.emit_thread_event(ev);
        (request_id, rx)
    }

    pub fn submit_secret(&self, thread_id: &str, input: SecretSubmissionInput) -> bool {
        let pending = {
            let mut outer = self.pending_secrets.lock();
            outer
                .get_mut(thread_id)
                .and_then(|m| m.remove(&input.request_id))
        };
        let Some(sec) = pending else {
            return false;
        };
        let value = if input.cancelled == Some(true) {
            None
        } else {
            input.value
        };
        let status = if value.is_some() {
            "submitted"
        } else {
            "cancelled"
        };
        let _ = sec.tx.send(value);
        self.set_question(thread_id, &input.request_id, false);
        let ev = self.store.append_event(
            thread_id,
            "secret_resolved",
            json!({ "requestId": input.request_id, "status": status }),
            None,
        );
        self.emit_thread_event(ev);
        true
    }

    pub fn cancel_secret(&self, thread_id: &str, request_id: &str, status: &str) {
        let removed = {
            let mut outer = self.pending_secrets.lock();
            outer
                .get_mut(thread_id)
                .and_then(|m| m.remove(request_id))
                .is_some()
        };
        if removed {
            self.set_question(thread_id, request_id, false);
            let ev = self.store.append_event(
                thread_id,
                "secret_resolved",
                json!({ "requestId": request_id, "status": status }),
                None,
            );
            self.emit_thread_event(ev);
        }
    }

    /// Tells every device whether the user has something to answer.
    fn set_question(&self, thread_id: &str, request_id: &str, open: bool) {
        if self.store.set_question(thread_id, request_id, open) {
            self.publish_thread(thread_id);
        }
    }

    pub fn set_bot(&self, id: &str, enabled: bool) -> Result<Option<Thread>, String> {
        let updated = self.store.set_bot(id, enabled).map_err(|e| e.to_string())?;
        if let Some(thread) = &updated {
            self.emit_thread_upsert(thread.clone());
        }
        Ok(updated)
    }

    pub fn organize_thread(
        &self,
        thread_id: &str,
        action: &str,
        title: Option<&str>,
    ) -> Result<Option<Thread>, String> {
        let Some(_existing) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        let patch = match action {
            "settle" => ThreadPatch {
                settled: Some(true),
                unread: Some(false),
                ..Default::default()
            },
            "unsettle" => ThreadPatch {
                settled: Some(false),
                ..Default::default()
            },
            "dismiss" => ThreadPatch {
                dismissed: Some(true),
                unread: Some(false),
                ..Default::default()
            },
            "rename" => {
                let t = title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "title is required for rename".to_string())?;
                ThreadPatch {
                    title: Some(t.to_string()),
                    ..Default::default()
                }
            }
            other => return Err(format!("Unknown organize action: {other}")),
        };
        let updated = self.store.update_thread(thread_id, patch);
        if let Some(ref u) = updated {
            self.emit_thread_upsert(u.clone());
        }
        Ok(updated)
    }

    pub async fn delete_thread(&self, thread_id: &str) -> bool {
        let existing = self.store.get_thread(thread_id);
        if let Some(live) = self.sessions.lock().await.remove(thread_id) {
            live.client.dispose().await;
        }
        self.store.set_background_tasks(thread_id, Vec::new());
        self.active_turns.lock().remove(thread_id);
        self.queued_messages.lock().remove(thread_id);
        self.pending_secrets.lock().remove(thread_id);

        if let Some(ref t) = existing {
            if let Some(ref wt) = t.worktree_path {
                let wt_key = std::fs::canonicalize(wt)
                    .map(|p| crate::git::strip_win_verbatim(&p))
                    .unwrap_or_else(|_| std::path::PathBuf::from(wt));
                let shared_by_other = self
                    .store
                    .list_threads(&crate::db::ThreadListFilter::default())
                    .into_iter()
                    .any(|other| {
                        other.id != t.id
                            && other.worktree_path.as_deref().map(|ow| {
                                std::fs::canonicalize(ow)
                                    .map(|p| crate::git::strip_win_verbatim(&p))
                                    .unwrap_or_else(|_| std::path::PathBuf::from(ow))
                                    == wt_key
                            }) == Some(true)
                    });
                if !shared_by_other {
                    let _ = self
                        .git
                        .cleanup_managed_worktree(
                            Path::new(&t.cwd),
                            &self.paths.worktrees_dir,
                            Path::new(wt),
                            t.branch.as_deref(),
                        )
                        .await;
                }
            }
        }
        let deleted = self.store.delete_thread(thread_id);
        if deleted {
            self.emit_thread_deleted(thread_id.to_string());
            if let Some(ref pid) = existing.as_ref().and_then(|t| t.parent_thread_id.clone()) {
                self.refresh_parent_after_child_change(pid).await;
            }
        }
        deleted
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

    fn schedule_interrupted_turn(&self, thread: &Thread, input: SendMessageInput, worked: bool, error: &str) {
        let snapshots = self.store.list_usage_snapshots();
        let snap = snapshots.iter().find(|s| s.provider_instance_id == thread.provider_instance_id);
        let now = Utc::now();
        let resume_at = quota_reset_at(error, &now.with_timezone(&Local))
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .or_else(|| exhausted_reset_at(snap, now.timestamp_millis(), &thread.model))
            .unwrap_or_default();
        let ts = now_iso();
        let retry = if worked || (input.content.trim().is_empty() && input.attachments.as_ref().is_none_or(Vec::is_empty)) {
            ("請繼續未完成的工作".to_owned(), None)
        } else {
            (input.content, input.attachments)
        };
        // Move pending messages in their actual delivery order, including steer.
        // Keep the queue intact until the replacement schedule has been saved.
        let mut queues = self.queued_messages.lock();
        let mut items = vec![resume_item(retry.0, retry.1, &ts)];
        items[0].attempted = Some(true);
        if let Some(queue) = queues.get(&thread.id) {
            items.extend(queue.iter().map(|(_, msg)| resume_item(msg.content.clone(), msg.attachments.clone(), &ts)));
        }
        let Some(current) = self.store.get_thread(&thread.id) else { return };
        if current.provider_instance_id != thread.provider_instance_id { return; }
        if let Some(schedule) = current.auto_resume {
            if schedule.provider_instance_id != thread.provider_instance_id { return; }
            items.extend(schedule.items);
        }
        let schedule = ThreadAutoResume {
            automatic: None, snoozed_until: None,
            resume_at, reason: "limit_reached".into(), detail: Some(error.to_owned()),
            provider_instance_id: thread.provider_instance_id.clone(), items,
            // A failed early resume waits for the reset time instead of retrying on every probe.
            retry_count: self.early_resumes.lock().remove(&thread.id).then_some(1), created_at: ts.clone(), updated_at: ts,
        };
        if let Some(updated) = self.store.update_thread(&thread.id, ThreadPatch {
            auto_resume: Some(Some(schedule)), ..Default::default()
        }) {
            for (id, _) in queues.remove(&thread.id).unwrap_or_default() {
                self.emit_custom_event(&thread.id, "status_change", json!({"messageId":id, "status":"withdrawn"}));
            }
            self.emit_thread_upsert(updated);
        }
    }

    pub fn queue_auto_resume(
        &self,
        thread_id: &str,
        content: &str,
        attachments: Option<Vec<AttachmentInput>>,
        reason: Option<&str>,
        resume_at: Option<&str>,
        detail: Option<&str>,
    ) -> Result<Option<Thread>, String> {
        let busy = self.resuming.lock();
        if busy.contains(thread_id) { return Err("排程正在送出，請稍後再試".into()); }
        let Some(thread) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        if thread.auto_resume.as_ref().is_some_and(|ar| ar.provider_instance_id != thread.provider_instance_id) {
            return Err("已有其他供應商的暫停排程，請先切回或取消".into());
        }
        let ts = now_iso();
        let next_resume = resume_at
            .filter(|at| DateTime::parse_from_rfc3339(at).is_ok())
            .map(String::from)
            .unwrap_or_else(|| (Utc::now() + Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let item = resume_item(content.to_owned(), attachments, &ts);
        let mut schedule = thread.auto_resume.unwrap_or(ThreadAutoResume {
            automatic: None, snoozed_until: None,
            resume_at: next_resume.clone(),
            reason: reason.unwrap_or("manual").to_string(),
            detail: detail.map(String::from),
            provider_instance_id: thread.provider_instance_id.clone(),
            items: vec![],
            retry_count: None,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        });
        // The daemon keeps the time of a quota up to date, and an app may still show an older one.
        if schedule.reason == "manual" && resume_at.is_some() {
            schedule.resume_at = next_resume;
        }
        schedule.updated_at = ts;
        if let Some(d) = detail {
            schedule.detail = Some(d.to_string());
        }
        schedule.items.push(item);

        let updated = self.store.update_thread(
            thread_id,
            ThreadPatch {
                auto_resume: Some(Some(schedule)),
                ..Default::default()
            },
        );
        if let Some(ref u) = updated {
            self.emit_thread_upsert(u.clone());
        }
        Ok(updated)
    }

    pub fn cancel_auto_resume(&self, thread_id: &str) -> Option<Thread> {
        let busy = self.resuming.lock();
        if busy.contains(thread_id) { return None; }
        let updated = self.store.update_thread(
            thread_id,
            ThreadPatch {
                auto_resume: Some(None),
                ..Default::default()
            },
        )?;
        self.emit_thread_upsert(updated.clone());
        Some(updated)
    }

    pub fn remove_auto_resume_item(&self, thread_id: &str, item_id: &str) -> Option<Thread> {
        let busy = self.resuming.lock();
        if busy.contains(thread_id) { return None; }
        let thread = self.store.get_thread(thread_id)?;
        let mut ar = thread.auto_resume?;
        let orig_len = ar.items.len();
        ar.items.retain(|i| i.id != item_id);
        if ar.items.len() == orig_len {
            return None;
        }
        ar.updated_at = now_iso();
        let next = if ar.items.is_empty() { None } else { Some(ar) };
        let updated = self.store.update_thread(
            thread_id,
            ThreadPatch {
                auto_resume: Some(next),
                ..Default::default()
            },
        )?;
        self.emit_thread_upsert(updated.clone());
        Some(updated)
    }

    async fn resume_automatically(self: &Arc<Self>, id: &str, version: &str) -> Result<(), String> {
        if !self.resuming.lock().insert(id.to_owned()) { return Ok(()); }
        let current = self.store.get_thread(id).and_then(|t| t.auto_resume);
        let result = if current.is_some_and(|ar| ar.updated_at == version && !ar.snoozed()
            && (ar.reason == "manual" || ar.automatic.unwrap_or_else(|| self.store.get_app_settings().auto_resume_enabled)))
        {
            self.send_schedule(id).await.map(|_| ())
        } else {
            self.early_resumes.lock().remove(id);
            Ok(())
        };
        self.resuming.lock().remove(id);
        result
    }

    pub async fn trigger_auto_resume_now(self: &Arc<Self>, thread_id: &str) -> Result<Option<Thread>, String> {
        if !self.resuming.lock().insert(thread_id.to_owned()) {
            return Ok(self.store.get_thread(thread_id));
        }
        let result = self.send_schedule(thread_id).await;
        self.resuming.lock().remove(thread_id);
        result
    }

    async fn send_schedule(self: &Arc<Self>, thread_id: &str) -> Result<Option<Thread>, String> {
        let Some(thread) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        let Some(ar) = thread.auto_resume else {
            return Ok(Some(thread));
        };
        if thread.provider_instance_id != ar.provider_instance_id {
            return Err("請先切回排程使用的供應商".into());
        }
        if self.active_turns.lock().contains(thread_id) {
            return Err("對話仍在執行，排程已保留".into());
        }
        let (first, rest) = queue::scheduled_turns(ar.items, ar.reason == "limit_reached")
            .ok_or("排程沒有可送出的訊息")?;
        self.dispatch_turn(thread_id, first, None, Some(rest)).await?;
        Ok(self.store.get_thread(thread_id))
    }

    /// Accounts whose quota decides when a conversation goes on.
    pub fn accounts_waited_for(&self) -> std::collections::HashSet<String> {
        self.store
            .list_auto_resume_threads()
            .into_iter()
            .filter_map(|thread| thread.auto_resume)
            .filter(|resume| resume.reason != "manual")
            .map(|resume| resume.provider_instance_id)
            .collect()
    }

    pub fn reconcile_auto_resumes_with_usage(self: &Arc<Self>, usage: &[ProviderUsageSnapshot]) {
        let now_ms = Utc::now().timestamp_millis();
        let global_enabled = self.store.get_app_settings().auto_resume_enabled;
        for thread in self.store.list_auto_resume_threads() {
            let Some(ar) = thread.auto_resume.clone() else { continue };
            if ar.reason == "manual" || ar.provider_instance_id != thread.provider_instance_id { continue; }
            let snap = usage
                .iter()
                .find(|u| u.provider_instance_id == ar.provider_instance_id);
            let busy = matches!(
                thread.status,
                ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
            );
            if !ar.resume_at.is_empty() && ar.automatic.unwrap_or(global_enabled)
                && !ar.snoozed()
                && !busy
                && ar.retry_count.is_none()
                && snap.is_some_and(|s| measured_after(s, &ar.updated_at) && has_recovered_quota(s, &thread.model))
            {
                self.early_resumes.lock().insert(thread.id.clone());
                let sessions = self.clone();
                tokio::spawn(async move {
                    if sessions.resume_automatically(&thread.id, &ar.updated_at).await.is_err() {
                        sessions.early_resumes.lock().remove(&thread.id);
                    }
                });
                continue;
            }
            if let Some(reset_at) = exhausted_reset_at(snap, now_ms, &thread.model) {
                if ar.resume_at != reset_at {
                    self.postpone_auto_resume(&thread.id, reset_at, None);
                }
            }
        }
    }

    /// Moves a schedule, unless it was sent or cancelled in the meantime.
    fn postpone_auto_resume(&self, thread_id: &str, resume_at: String, detail: Option<String>) {
        let busy = self.resuming.lock();
        if busy.contains(thread_id) { return; }
        let Some(mut schedule) = self.store.get_thread(thread_id).and_then(|thread| thread.auto_resume) else { return };
        schedule.resume_at = resume_at;
        schedule.updated_at = now_iso();
        if detail.is_some() {
            schedule.detail = detail;
        }
        let patch = ThreadPatch { auto_resume: Some(Some(schedule)), ..Default::default() };
        if let Some(updated) = self.store.update_thread(thread_id, patch) {
            self.emit_thread_upsert(updated);
        }
    }

    /// Schedules whose time has come and that nothing holds back.
    fn due_auto_resumes(&self) -> Vec<(Thread, ThreadAutoResume)> {
        let now = Utc::now();
        let enabled = self.store.get_app_settings().auto_resume_enabled;
        self.store
            .list_auto_resume_threads()
            .into_iter()
            .filter_map(|thread| {
                let schedule = thread.auto_resume.clone()?;
                let ready = !schedule.resume_at.is_empty() && (schedule.reason == "manual" || schedule.automatic.unwrap_or(enabled))
                    && !schedule.snoozed()
                    && schedule.provider_instance_id == thread.provider_instance_id
                    && !matches!(
                        thread.status,
                        ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
                    )
                    && !self.active_turns.lock().contains(&thread.id)
                    // A time that cannot be read would otherwise wait forever.
                    && DateTime::parse_from_rfc3339(&schedule.resume_at).map_or(true, |at| at <= now);
                ready.then_some((thread, schedule))
            })
            .collect()
    }

    /// Accounts to read again before their conversations go on.
    pub fn accounts_due(&self) -> HashSet<String> {
        self.due_auto_resumes()
            .into_iter()
            .filter(|(_, schedule)| schedule.reason != "manual")
            .map(|(_, schedule)| schedule.provider_instance_id)
            .collect()
    }

    /// Sends what is due. A quota that is still used up moves its schedule instead of failing the turn.
    pub async fn run_due_auto_resumes(self: &Arc<Self>) {
        let after = |minutes| (Utc::now() + Duration::minutes(minutes)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let usage = self.store.list_usage_snapshots();
        for (thread, schedule) in self.due_auto_resumes() {
            if schedule.reason != "manual" {
                let snap = usage.iter().find(|s| s.provider_instance_id == schedule.provider_instance_id);
                if let Some(reset_at) = exhausted_reset_at(snap, Utc::now().timestamp_millis(), &thread.model) {
                    self.postpone_auto_resume(&thread.id, reset_at, None);
                    continue;
                }
                // The last reading is from before the reset. Give a new one a moment to arrive.
                let overdue = DateTime::parse_from_rfc3339(&schedule.resume_at)
                    .map_or(i64::MAX, |at| (Utc::now() - at.to_utc()).num_seconds());
                if overdue < 90 && snap.is_some_and(|s| s.available && !measured_after(s, &schedule.resume_at)) {
                    continue;
                }
                // Providers can be a little late with a reset they announced.
                if snap.is_some_and(|s| measured_after(s, &schedule.resume_at) && is_quota_exhausted(s, &thread.model)) {
                    self.postpone_auto_resume(&thread.id, after(1), None);
                    continue;
                }
            }
            if let Err(error) = self.resume_automatically(&thread.id, &schedule.updated_at).await {
                self.postpone_auto_resume(&thread.id, after(5), Some(format!("自動送出失敗：{error}")));
            }
        }
    }

    /// Acts on a quota somebody asked to read again: sends when there is room, or corrects the time.
    pub async fn check_auto_resume(
        self: &Arc<Self>,
        thread_id: &str,
        asked_at: &str,
        snap: Option<&ProviderUsageSnapshot>,
    ) -> Result<Option<Thread>, String> {
        let Some(thread) = self.store.get_thread(thread_id) else { return Ok(None) };
        // The new reading may already have sent it.
        if thread.auto_resume.is_none() {
            return Ok(Some(thread));
        }
        let snap = snap.filter(|s| measured_after(s, asked_at)).ok_or("暫時讀不到額度，請稍後再試")?;
        if has_recovered_quota(snap, &thread.model) {
            self.early_resumes.lock().insert(thread_id.to_owned());
            let sent = self.trigger_auto_resume_now(thread_id).await;
            if sent.is_err() {
                self.early_resumes.lock().remove(thread_id);
            }
            return sent;
        }
        if let Some(reset_at) = exhausted_reset_at(Some(snap), Utc::now().timestamp_millis(), &thread.model) {
            self.postpone_auto_resume(thread_id, reset_at, None);
        }
        Ok(self.store.get_thread(thread_id))
    }

    pub async fn run_due_scheduled_tasks(self: &Arc<Self>) {
        let due = self.store.list_due_scheduled_tasks(&now_iso());
        for task in due {
            let next_run = task.cron.as_deref().and_then(|expr| {
                compute_next_cron_run(expr, Local::now())
                    .map(|dt| dt.with_timezone(&Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            });
            let _ = self.run_scheduled_task(&task, next_run.as_deref()).await;
        }
    }

    /// Counts the run first, so a failure cannot repeat it.
    pub async fn run_scheduled_task(
        self: &Arc<Self>,
        task: &ScheduledTaskRecord,
        next_run: Option<&str>,
    ) -> Result<SendMessageResult, String> {
        let _ = self.store.mark_scheduled_task_run(&task.id, next_run);
        self.send_message(
            &task.thread_id,
            SendMessageInput {
                content: task.prompt.clone(),
                expected_selection: None,
                attachments: None,
                model: None,
                thinking_level: None,
                runtime_mode: None,
                provider_instance_id: None,
                mode: None,
            },
        )
        .await
    }

    pub async fn discover_models(
        &self,
        instance_id: &str,
        cwd: &str,
    ) -> Result<DiscoverModelsResult, String> {
        let instance = self
            .instances
            .get(instance_id)
            .ok_or_else(|| format!("Provider instance \"{instance_id}\" not found"))?;
        let (client, _events, _) = self.launch_agent(&instance, cwd).await?;
        let session_res = client.session_new(cwd, vec![]).await;
        client.dispose().await;
        let (_, raw) = session_res?;
        let opts = parse_session_options(&raw);
        if !opts.models.is_empty() {
            self.instances
                .record_models(&instance.id, opts.models.clone(), opts.current.as_deref());
        }
        Ok(DiscoverModelsResult {
            models: opts.models,
            current: opts.current,
        })
    }

    pub async fn close_idle_sessions_now(&self) -> u64 {
        self.release_idle(std::time::Duration::ZERO).await.0
    }

    pub async fn check_idle_sessions(&self) -> Option<std::time::Instant> {
        let minutes = self.store.get_app_settings().agent_idle_shutdown_minutes;
        if minutes == 0 { return None; }
        self.release_idle(std::time::Duration::from_secs(minutes.saturating_mul(60))).await.1
    }

    async fn release_idle(&self, cutoff: std::time::Duration) -> (u64, Option<std::time::Instant>) {
        let mut next = None;
        let expired: Vec<_> = {
            let mut sessions = self.sessions.lock().await;
            // busy is false during session configuration and between queued turns.
            let active = self.active_turns.lock();
            let secrets = self.pending_secrets.lock();
            let now = std::time::Instant::now();
            let mut ids = Vec::new();
            for (id, s) in sessions.iter() {
                if s.busy || !s.activity.is_empty() || active.contains(id) || secrets.contains_key(id)
                    || !s.pending_approvals.is_empty() || !s.pending_forms.is_empty()
                {
                    continue;
                }
                let Some(deadline) = s.last_activity.checked_add(cutoff) else { continue };
                if deadline <= now {
                    ids.push(id.clone());
                } else if next.is_none_or(|t| deadline < t) {
                    next = Some(deadline);
                }
            }
            let mut tokens = self.mcp_tokens.lock();
            ids.into_iter().filter_map(|id| {
                tokens.retain(|_, owner| owner != &id);
                sessions.remove(&id)
            }).collect()
        };
        let count = expired.len() as u64;
        for session in expired {
            if let Some(pid) = session.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            session.client.dispose().await;
        }
        (count, next)
    }

    pub async fn shutdown_all(&self) {
        let all: Vec<(String, LiveSession)> = self.sessions.lock().await.drain().collect();
        for (thread_id, mut s) in all {
            // What was already on screen must still be there after a restart.
            self.flush_stream(&thread_id, &mut s, Some("error"));
            self.end_activity(&thread_id, &mut s);
            if let Some(pid) = s.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            s.client.dispose().await;
        }
    }

    async fn refresh_parent_after_child_change(&self, parent_id: &str) -> Option<Thread> {
        let mut parent = self.store.recompute_subagent_counts(parent_id)?;
        if parent.status == ThreadStatus::WaitingSubagent {
            let has_active_child = self.store.list_child_threads(parent_id).iter().any(|c| {
                matches!(
                    c.status,
                    ThreadStatus::Running
                        | ThreadStatus::NeedsApproval
                        | ThreadStatus::WaitingSubagent
                )
            });
            let parent_busy = self
                .sessions
                .lock()
                .await
                .get(parent_id)
                .map(|s| s.busy || s.activity.own_turn.is_some())
                .unwrap_or(false);
            if !has_active_child && !parent_busy {
                if let Some(u) = self.store.update_thread(
                    parent_id,
                    ThreadPatch {
                        status: Some(ThreadStatus::Idle),
                        ..Default::default()
                    },
                ) {
                    parent = u;
                }
            }
        }
        self.emit_thread_upsert(parent.clone());
        Some(parent)
    }

    fn notify_parent_thread<'a>(
        self: &'a Arc<Self>,
        child: &'a Thread,
        outcome: &'a str,
        summary: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let mut report = SubagentReport::new(child, outcome, summary);
            if let Some(ref parent_id) = child.parent_thread_id {
                self.receive_report(parent_id, &report).await;
            } else if let Some(target) = self.store.get_report_target(&child.id) {
                report.report_id = Some(Uuid::new_v4().simple().to_string());
                match self.store.queue_report(&target, &report) {
                    Ok(()) => self.report_queued.notify_one(),
                    Err(e) => eprintln!("[reports] {e}"),
                }
            }
        })
    }

    /// Takes a report from a paired device. The same report may arrive more than once.
    pub async fn receive_remote_report(
        self: &Arc<Self>,
        from: &EnvironmentPeer,
        parent_id: &str,
        mut report: SubagentReport,
    ) -> ReportReceipt {
        if self.store.get_thread(parent_id).is_none() {
            return ReportReceipt::Gone;
        }
        let has = |kind, field, value: &str| self.store.has_event_with(parent_id, kind, field, value);
        if !has("subagent_spawned", "childThreadId", &report.child_thread_id) {
            return ReportReceipt::Unknown;
        }
        let _receiving = self.receiving_report.lock().await;
        if !report.report_id.as_deref().is_some_and(|id| has("subagent_completed", "reportId", id)) {
            report.environment_id = Some(from.id.clone());
            report.environment_name = Some(from.name.clone());
            self.receive_report(parent_id, &report).await;
        }
        ReportReceipt::Accepted
    }

    /// Records how a child's run ended and wakes the parent.
    pub async fn receive_report(self: &Arc<Self>, parent_id: &str, report: &SubagentReport) {
        let Some(parent) = self.store.get_thread(parent_id) else {
            return;
        };
        self.emit_custom_event(parent_id, "subagent_completed", json!(report.for_event()));
        let refreshed = self
            .refresh_parent_after_child_change(parent_id)
            .await
            .unwrap_or(parent);
        if refreshed.status == ThreadStatus::Stopped {
            return;
        }
        let note = report.note();
        let mgr = self.clone();
        let parent_id = parent_id.to_string();
        tokio::spawn(async move {
            let _ = mgr
                .send_message_with_source(
                    &parent_id,
                    SendMessageInput {
                        content: note,
                        expected_selection: None,
                        attachments: None,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: Some("queue".to_string()),
                    },
                    Some("subagent"),
                )
                .await;
        });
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

    pub async fn clean_expired_merged_worktrees(&self) -> u64 {
        let settings = self.store.get_app_settings();
        if !settings.auto_clean_merged_worktrees {
            return 0;
        }
        let max_age_days = settings.auto_clean_worktree_days;
        if max_age_days == 0 {
            return 0;
        }
        let cutoff = Utc::now() - Duration::days(max_age_days as i64);
        let all_threads = self
            .store
            .list_threads(&crate::db::ThreadListFilter::default());

        // Count how many threads reference each canonicalized worktree path so we never remove a shared one
        let mut wt_ref_counts: HashMap<std::path::PathBuf, usize> = HashMap::new();
        for t in &all_threads {
            if let Some(ref wt) = t.worktree_path {
                let key = std::fs::canonicalize(wt)
                    .map(|p| crate::git::strip_win_verbatim(&p))
                    .unwrap_or_else(|_| std::path::PathBuf::from(wt));
                *wt_ref_counts.entry(key).or_insert(0) += 1;
            }
        }

        let mut cleaned = 0u64;
        for candidate in all_threads {
            let Some(ref wt) = candidate.worktree_path else {
                continue;
            };
            if matches!(
                candidate.status,
                ThreadStatus::Running
                    | ThreadStatus::WaitingSubagent
                    | ThreadStatus::NeedsApproval
            ) {
                continue;
            }
            let ts_str = if !candidate.last_message_at.is_empty() {
                candidate.last_message_at.as_str()
            } else {
                candidate.updated_at.as_str()
            };
            let Ok(ts) = DateTime::parse_from_rfc3339(ts_str) else {
                continue;
            };
            if ts.with_timezone(&Utc) > cutoff {
                continue;
            }
            let wt_key = std::fs::canonicalize(wt)
                .map(|p| crate::git::strip_win_verbatim(&p))
                .unwrap_or_else(|_| std::path::PathBuf::from(wt));
            if wt_ref_counts.get(&wt_key).copied().unwrap_or(0) > 1 {
                continue;
            }
            if self.active_turns.lock().contains(&candidate.id)
                || self.sessions.lock().await.contains_key(&candidate.id)
            {
                continue;
            }
            // Re-fetch right before removal to avoid stale status
            let Some(current) = self.store.get_thread(&candidate.id) else {
                continue;
            };
            let Some(ref current_wt) = current.worktree_path else {
                continue;
            };
            if matches!(
                current.status,
                ThreadStatus::Running
                    | ThreadStatus::WaitingSubagent
                    | ThreadStatus::NeedsApproval
            ) {
                continue;
            }
            let res = self
                .git
                .cleanup_managed_worktree(
                    Path::new(&current.cwd),
                    &self.paths.worktrees_dir,
                    Path::new(current_wt),
                    current.branch.as_deref(),
                )
                .await;
            if !res.worktree_removed && !res.branch_deleted {
                continue;
            }
            cleaned += 1;
            if let Some(updated) = self.store.update_thread(
                &current.id,
                ThreadPatch {
                    worktree_path: if res.worktree_removed {
                        Some(None)
                    } else {
                        None
                    },
                    branch: if res.branch_deleted { Some(None) } else { None },
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        cleaned
    }
}

fn is_embeddable_text_mime(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.starts_with("text/")
        || matches!(
            m.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/typescript"
                | "application/x-yaml"
                | "application/yaml"
                | "application/toml"
                | "application/sql"
                | "application/x-sh"
                | "image/svg+xml"
        )
}

/// Keeps an image from the agent beside the uploads and returns the Markdown that shows it.
fn save_agent_image(content: &Value) -> String {
    let save = || -> Result<String, String> {
        let data = content["data"].as_str().ok_or("no data")?;
        let bytes = STANDARD.decode(data).map_err(|e| e.to_string())?;
        let extension = match content["mimeType"].as_str().unwrap_or("image/png") {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/svg+xml" => "svg",
            _ => "png",
        };
        let folder = &Uuid::new_v4().simple().to_string()[..12];
        let dir = crate::maintenance::get_temp_uploads_dir().join(folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("agent-image.{extension}"));
        std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
        Ok(file.to_string_lossy().replace('\\', "/"))
    };
    match save() {
        Ok(path) => format!("\n\n![image]({path})\n\n"),
        Err(e) => {
            eprintln!("[tavcode-daemon] could not save an image from the agent: {e}");
            "\n\n（無法儲存代理傳來的圖片）\n\n".to_owned()
        }
    }
}

fn build_attachment_blocks(
    attachments: &[AttachmentInput],
    caps: &PromptCapabilities,
) -> Vec<Value> {
    let mut blocks = Vec::new();
    for att in attachments {
        let mime = if att.mime_type.is_empty() {
            "application/octet-stream"
        } else {
            att.mime_type.as_str()
        };

        if mime.starts_with("image/") && caps.image {
            let b64 = att
                .data_url
                .as_deref()
                .map(|d| d.split_once(',').map(|(_, r)| r).unwrap_or(d).to_string())
                .or_else(|| {
                    att.path
                        .as_deref()
                        .and_then(|p| std::fs::read(p).ok())
                        .map(|b| STANDARD.encode(b))
                });
            if let Some(data) = b64.filter(|s| !s.is_empty()) {
                blocks.push(json!({
                    "type": "image",
                    "mimeType": mime,
                    "data": data,
                }));
                continue;
            }
        }

        if mime.starts_with("audio/") && caps.audio {
            let b64 = att
                .data_url
                .as_deref()
                .map(|d| d.split_once(',').map(|(_, r)| r).unwrap_or(d).to_string())
                .or_else(|| {
                    att.path
                        .as_deref()
                        .and_then(|p| std::fs::read(p).ok())
                        .map(|b| STANDARD.encode(b))
                });
            if let Some(data) = b64.filter(|s| !s.is_empty()) {
                blocks.push(json!({
                    "type": "audio",
                    "mimeType": mime,
                    "data": data,
                }));
                continue;
            }
        }

        let mut file_path = att
            .path
            .as_deref()
            .filter(|p| Path::new(p).is_file())
            .map(std::path::PathBuf::from);
        let mut raw_bytes: Option<Vec<u8>> = None;

        if let Some(ref fp) = file_path {
            if caps.embedded_context {
                if let Ok(meta) = std::fs::metadata(fp) {
                    if meta.len() as usize <= MAX_INLINE_TEXT_ATTACHMENT_BYTES {
                        raw_bytes = std::fs::read(fp).ok();
                    }
                }
            }
        } else if let Some(ref data_url) = att.data_url {
            let b64 = data_url.split_once(',').map(|(_, r)| r).unwrap_or(data_url);
            if let Ok(bytes) = STANDARD.decode(b64) {
                let dir = std::env::temp_dir()
                    .join("tavcode-uploads")
                    .join(&Uuid::new_v4().simple().to_string()[..12]);
                let _ = std::fs::create_dir_all(&dir);
                let safe_name = Path::new(&att.name)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("attachment");
                let fp = dir.join(safe_name);
                if std::fs::write(&fp, &bytes).is_ok() {
                    file_path = Some(fp);
                    raw_bytes = Some(bytes);
                }
            }
        }

        let Some(fp) = file_path else { continue };
        let uri = url::Url::from_file_path(&fp)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| fp.to_string_lossy().into_owned());

        if caps.embedded_context && is_embeddable_text_mime(mime) {
            if let Some(ref bytes) = raw_bytes {
                if bytes.len() <= MAX_INLINE_TEXT_ATTACHMENT_BYTES && !bytes.contains(&0) {
                    if let Ok(text) = std::str::from_utf8(bytes) {
                        blocks.push(json!({
                            "type": "resource",
                            "resource": {
                                "uri": uri,
                                "mimeType": mime,
                                "text": text,
                            }
                        }));
                        continue;
                    }
                }
            }
        }

        let name = if !att.name.is_empty() {
            att.name.clone()
        } else {
            fp.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("attachment")
                .to_string()
        };
        blocks.push(json!({
            "type": "resource_link",
            "uri": uri,
            "name": name,
            "mimeType": mime,
        }));
    }
    blocks
}

fn can_load_session(init: &Value) -> bool {
    init.pointer("/agentCapabilities/loadSession").and_then(Value::as_bool).unwrap_or(false)
}

/// Fails only when the model could not be changed: agents may lack the other two choices.
async fn configure_acp_session(
    client: &AcpClient,
    session_id: &str,
    opts: &mut ParsedSessionOptions,
    model_id: &str,
    level: ThinkingLevel,
    mode: RuntimeMode,
) -> Result<(), String> {
    let set = |id: String, value: String| async move {
        let params = json!({ "sessionId": session_id, "configId": id, "value": value });
        client.request("session/set_config_option", params, 15_000).await
    };
    let mut model_change = Ok(());
    if !model_id.is_empty()
        && opts.current.as_deref() != Some(model_id)
        && (model_id != "default" || opts.models.iter().any(|m| m.id == model_id))
    {
        if let Some(ref m_opt) = opts.model {
            model_change = set(m_opt.id.clone(), model_id.into()).await.map(|_| ());
        } else if opts.has_legacy_models {
            model_change = client.session_set_model(session_id, model_id).await;
        }
        if model_change.is_ok() {
            opts.current = Some(model_id.into());
        }
    }

    if let Some(ref mut eff) = opts.effort {
        let lvl_str = level.as_str();
        if eff.current_value.as_deref() != Some(lvl_str)
            && eff.options.iter().any(|o| o.value == lvl_str)
            && set(eff.id.clone(), lvl_str.into()).await.is_ok()
        {
            eff.current_value = Some(lvl_str.into());
        }
    }

    let candidates = runtime_mode_candidates(mode);
    if let Some(ref mut mode_opt) = opts.mode {
        if let Some(&wanted) = candidates
            .iter()
            .find(|&&c| mode_opt.options.iter().any(|o| o.value == c))
        {
            if mode_opt.current_value.as_deref() != Some(wanted) && set(mode_opt.id.clone(), wanted.into()).await.is_ok() {
                mode_opt.current_value = Some(wanted.into());
            }
        }
        return model_change;
    }
    if let Some(&wanted) = candidates.iter().find(|&&c| opts.legacy_modes.iter().any(|m| m == c)) {
        if opts.legacy_current_mode.as_deref() != Some(wanted) {
            let params = json!({ "sessionId": session_id, "modeId": wanted });
            if client.request("session/set_mode", params, 15_000).await.is_ok() {
                opts.legacy_current_mode = Some(wanted.into());
            }
        }
    }
    model_change
}

fn parse_form_fields(schema: Option<&Value>) -> Vec<FormField> {
    let Some(obj) = schema.and_then(|v| v.as_object()) else {
        return vec![];
    };
    if obj.get("type").and_then(|v| v.as_str()) != Some("object") {
        return vec![];
    }
    let Some(props) = obj.get("properties").and_then(|v| v.as_object()) else {
        return vec![];
    };
    let required: HashSet<String> = obj
        .get("required")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let mut fields = Vec::new();
    for (id, field) in props {
        let Some(fobj) = field.as_object() else { return vec![] };
        let Some(ftype) = fobj.get("type").and_then(|v| v.as_str()) else { return vec![] };
        if !matches!(ftype, "string" | "boolean" | "number" | "integer") {
            return vec![];
        }
        if ftype == "string" && fobj.get("format").and_then(|v| v.as_str()) == Some("password") {
            return vec![];
        }
        let mut options = Vec::new();
        if ftype == "string" {
            if let Some(one_of) = fobj.get("oneOf").and_then(|v| v.as_array()) {
                for opt in one_of {
                    if let Some(val) = opt.get("const").and_then(|v| v.as_str()) {
                        options.push(FormOption {
                            value: val.to_string(),
                            label: opt
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or(val)
                                .to_string(),
                            description: opt
                                .get("description")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                        });
                    }
                }
            } else if let Some(en) = fobj.get("enum").and_then(|v| v.as_array()) {
                let names = fobj.get("enumNames").and_then(|v| v.as_array());
                for (i, item) in en.iter().enumerate() {
                    if let Some(val) = item.as_str() {
                        let label = names
                            .and_then(|a| a.get(i))
                            .and_then(|v| v.as_str())
                            .unwrap_or(val);
                        options.push(FormOption {
                            value: val.to_string(),
                            label: label.to_string(),
                            description: None,
                        });
                    }
                }
            }
        }
        let title = fobj
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        fields.push(FormField {
            id: id.clone(),
            title,
            description: fobj
                .get("description")
                .and_then(|v| v.as_str())
                .map(String::from),
            field_type: Some(ftype.to_string()),
            required: required.contains(id),
            default_value: fobj.get("default").cloned(),
            minimum: fobj.get("minimum").and_then(|v| v.as_f64()),
            maximum: fobj.get("maximum").and_then(|v| v.as_f64()),
            options,
        });
    }
    fields
}
