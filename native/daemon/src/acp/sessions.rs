use crate::acp::options::{
    build_mcp_http_server, extract_context_usage, is_rate_limit_error, parse_session_options,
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
use crate::shared::{exhausted_reset_at, strip_agent_notices};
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

struct LiveSession {
    client: Arc<AcpClient>,
    session_id: String,
    provider_instance_id: String,
    #[allow(dead_code)]
    options: ParsedSessionOptions,
    last_activity: std::time::Instant,
    busy: bool,
    pending_approvals: HashMap<String, PendingApproval>,
    pending_forms: HashMap<String, PendingForm>,
    live_events: Vec<ThreadEvent>,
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
        Self {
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
        }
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
        let map = self.sessions.lock().await;
        map.get(thread_id)
            .map(|s| s.live_events.clone())
            .unwrap_or_default()
    }

    pub async fn get_active_thread_ids(&self) -> HashSet<String> {
        let map = self.sessions.lock().await;
        map.iter()
            .filter(|(_, s)| s.busy)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub async fn get_session_counts(&self) -> (u64, u64) {
        let map = self.sessions.lock().await;
        let mut active = 0u64;
        let mut idle = 0u64;
        for s in map.values() {
            if s.busy {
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
        let instance = self
            .instances
            .get(&input.provider_instance_id)
            .ok_or_else(|| format!("Provider instance \"{}\" not found", input.provider_instance_id))?;

        let env_id = self.store.get_environment_id();
        let env_name = self.store.get_app_settings().environment_name;

        let project = if let Some(ref pid) = input.project_id {
            self.store.get_project(pid)
        } else if input.parent_thread_id.is_none() {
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
        self.emit_thread_upsert(thread.clone());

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
                    // Changing provider pauses any existing quota retry
                    if existing.auto_resume.is_some() {
                        patch.auto_resume = Some(None);
                    }
                    // Dispose existing session if bound to old provider
                    if let Some(live) = self.sessions.lock().await.remove(id) {
                        live.client.dispose().await;
                    }
                }
            }
        }

        let updated = self.store.update_thread(id, patch)?;
        self.emit_thread_upsert(updated.clone());
        Some(updated)
    }

    pub async fn send_message(
        self: &Arc<Self>,
        thread_id: &str,
        input: SendMessageInput,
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

        // Check if session is currently busy -> queue
        let is_busy = {
            let map = self.sessions.lock().await;
            map.get(thread_id).map(|s| s.busy).unwrap_or(false)
        };

        let event = self.store.append_event(
            thread_id,
            "user_message",
            json!({
                "content": input.content,
                "attachments": input.attachments,
                "pending": is_busy,
            }),
            None,
        );
        self.emit_thread_event(event.clone());

        if is_busy {
            self.queued_messages
                .lock()
                .entry(thread_id.to_string())
                .or_default()
                .push((event.id.clone(), input));
            return Ok(SendMessageResult {
                thread,
                event,
                queued: true,
            });
        }

        let updated = self
            .store
            .update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    unread: Some(false),
                    auto_resume: Some(None),
                    ..Default::default()
                },
            )
            .unwrap_or(thread);
        self.emit_thread_upsert(updated.clone());

        let mgr = self.clone();
        let tid = thread_id.to_string();
        let ev_id = event.id.clone();
        tokio::spawn(async move {
            mgr.run_turn_loop(tid, ev_id, input).await;
        });

        Ok(SendMessageResult {
            thread: updated,
            event,
            queued: false,
        })
    }

    async fn run_turn_loop(self: &Arc<Self>, thread_id: String, mut user_event_id: String, mut input: SendMessageInput) {
        loop {
            let next = self.run_single_turn(&thread_id, &user_event_id, input).await;
            let Some((next_ev_id, next_input)) = next else {
                break;
            };
            let ev = self.store.append_event(
                &thread_id,
                "status_change",
                json!({ "status": "delivered", "messageId": next_ev_id }),
                None,
            );
            self.emit_thread_event(ev);
            user_event_id = next_ev_id;
            input = next_input;
        }
    }

    async fn run_single_turn(
        self: &Arc<Self>,
        thread_id: &str,
        user_event_id: &str,
        input: SendMessageInput,
    ) -> Option<(String, SendMessageInput)> {
        let thread = self.store.get_thread(thread_id)?;
        let Some(instance) = self.instances.get(&thread.provider_instance_id) else {
            self.fail_turn(thread_id, "Provider instance not found").await;
            return None;
        };

        let work_dir = thread
            .worktree_path
            .clone()
            .unwrap_or_else(|| thread.cwd.clone());
        let turn_start_seq = self.store.get_latest_event_seq(thread_id);

        // Ensure live ACP session
        let (client, session_id) = match self.ensure_live_session(&thread, &instance, &work_dir).await {
            Ok(pair) => pair,
            Err(e) => {
                self.fail_turn(thread_id, &e).await;
                return None;
            }
        };

        // Mark busy
        {
            let mut map = self.sessions.lock().await;
            if let Some(s) = map.get_mut(thread_id) {
                s.busy = true;
                s.last_activity = std::time::Instant::now();
                s.live_events.clear();
            }
        }

        // Build prompt content blocks
        let mut blocks = vec![json!({ "type": "text", "text": input.content })];
        if let Some(ref atts) = input.attachments {
            for att in atts {
                if att.mime_type.starts_with("image/") {
                    if let Some(ref data_url) = att.data_url {
                        let b64 = data_url
                            .split_once(',')
                            .map(|(_, d)| d)
                            .unwrap_or(data_url);
                        blocks.push(json!({
                            "type": "image",
                            "mimeType": att.mime_type,
                            "data": b64,
                        }));
                    } else if let Some(ref path) = att.path {
                        if let Ok(bytes) = std::fs::read(path) {
                            blocks.push(json!({
                                "type": "image",
                                "mimeType": att.mime_type,
                                "data": STANDARD.encode(bytes),
                            }));
                        }
                    }
                }
            }
        }

        let prompt_res = client.session_prompt(&session_id, blocks).await;

        // Flush & finalize turn
        let (final_text, was_stopped) = {
            let mut map = self.sessions.lock().await;
            if let Some(s) = map.get_mut(thread_id) {
                s.busy = false;
                s.last_activity = std::time::Instant::now();
                let mut acc = String::new();
                for ev in s.live_events.drain(..) {
                    if ev.kind == "assistant_delta" {
                        if let Some(t) = ev.payload.get("text").and_then(|v| v.as_str()) {
                            acc.push_str(t);
                        }
                    }
                }
                (acc, false)
            } else {
                (String::new(), true)
            }
        };

        match prompt_res {
            Ok(res_val) => {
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
                let cleaned = strip_agent_notices(&final_text);
                if !cleaned.is_empty() {
                    let ev = self.store.append_event(
                        thread_id,
                        "assistant_message",
                        json!({ "content": cleaned }),
                        None,
                    );
                    self.emit_thread_event(ev);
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

                let next_status = if was_stopped {
                    ThreadStatus::Stopped
                } else {
                    ThreadStatus::Idle
                };
                if let Some(updated) = self.store.update_thread(
                    thread_id,
                    ThreadPatch {
                        status: Some(next_status),
                        unread: Some(true),
                        diff_added,
                        diff_removed,
                        ..Default::default()
                    },
                ) {
                    self.emit_thread_upsert(updated);
                }

                // Drain next queued message if any
                let mut q = self.queued_messages.lock();
                q.get_mut(thread_id).and_then(|list| {
                    if list.is_empty() {
                        None
                    } else {
                        Some(list.remove(0))
                    }
                })
            }
            Err(err_msg) => {
                if is_rate_limit_error(&err_msg) && self.store.get_app_settings().auto_resume_enabled
                {
                    let resume_at = (Utc::now() + Duration::minutes(15))
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    let _ = self.queue_auto_resume(
                        thread_id,
                        &input.content,
                        input.attachments,
                        Some("limit_reached"),
                        Some(&resume_at),
                        Some(&err_msg),
                    );
                }
                let _ = user_event_id;
                self.fail_turn(thread_id, &err_msg).await;
                None
            }
        }
    }

    async fn fail_turn(&self, thread_id: &str, message: &str) {
        let ev = self.store.append_event(
            thread_id,
            "error",
            json!({ "message": message }),
            None,
        );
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
    ) -> Result<(Arc<AcpClient>, String), String> {
        {
            let map = self.sessions.lock().await;
            if let Some(s) = map.get(&thread.id) {
                if s.client.is_running() && s.provider_instance_id == instance.id {
                    return Ok((s.client.clone(), s.session_id.clone()));
                }
            }
        }

        let (command, mut args) = self
            .runtimes
            .resolve_executable(instance.driver, instance.command.as_deref())
            .ok_or_else(|| {
                format!(
                    "ACP runtime for \"{}\" is not installed",
                    instance.driver.as_str()
                )
            })?;
        if let Some(ref extra) = instance.launch_args {
            args.extend(extra.clone());
        }
        let env = self.instances.build_env(instance, None);
        let session_meta = if instance.driver == DriverKind::Claude && cfg!(windows) {
            Some(claude_session_meta())
        } else {
            None
        };

        let (client, mut event_rx) =
            AcpClient::spawn(&command, &args, work_dir, &env, session_meta)?;
        if let Some(pid) = client.pid() {
            self.tracker
                .register_session_root(&thread.id, &thread.title, pid);
        }

        let init_res = client.initialize().await?;
        let supports_load = init_res
            .get("agentCapabilities")
            .and_then(|c| c.get("loadSession"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mcp_url = self.mcp_endpoint_url.lock().clone();
        let token = self.issue_mcp_token(&thread.id);
        let mut mcp_servers = vec![build_mcp_http_server(&mcp_url, &token)];
        for custom in self.store.get_custom_mcp_servers() {
            if custom.enabled == Some(false) {
                continue;
            }
            if let Ok(v) = serde_json::to_value(custom) {
                mcp_servers.push(v);
            }
        }

        let (session_id, raw_session) = if let (Some(ref prev_sid), true) =
            (&thread.acp_session_id, supports_load)
        {
            match client
                .session_load(prev_sid, work_dir, mcp_servers.clone())
                .await
            {
                Ok(raw) => (prev_sid.clone(), raw),
                Err(_) => client.session_new(work_dir, mcp_servers).await?,
            }
        } else {
            client.session_new(work_dir, mcp_servers).await?
        };

        let opts = parse_session_options(&raw_session);
        if !opts.models.is_empty() {
            self.instances
                .record_models(&instance.id, opts.models.clone(), opts.current.as_deref());
        }

        // Apply model, thinkingLevel, runtimeMode if supported
        let _ = configure_acp_session(
            &client,
            &session_id,
            &opts,
            &thread.model,
            thread.thinking_level,
            thread.runtime_mode,
        )
        .await;

        let _ = self.store.update_thread(
            &thread.id,
            ThreadPatch {
                acp_session_id: Some(Some(session_id.clone())),
                ..Default::default()
            },
        );

        let live = LiveSession {
            client: client.clone(),
            session_id: session_id.clone(),
            provider_instance_id: instance.id.clone(),
            options: opts,
            last_activity: std::time::Instant::now(),
            busy: false,
            pending_approvals: HashMap::new(),
            pending_forms: HashMap::new(),
            live_events: Vec::new(),
        };
        self.sessions.lock().await.insert(thread.id.clone(), live);

        // Spawn ACP event pump for this thread
        let mgr = self.clone();
        let tid = thread.id.clone();
        tokio::spawn(async move {
            while let Some(ev) = event_rx.recv().await {
                mgr.handle_acp_event(&tid, ev).await;
            }
        });

        Ok((client, session_id))
    }

    async fn handle_acp_event(&self, thread_id: &str, event: AcpEvent) {
        match event {
            AcpEvent::Update(params) => {
                let update = params.get("update").unwrap_or(&params);
                let kind_str = update
                    .get("sessionUpdate")
                    .or_else(|| update.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                match kind_str {
                    "agent_message_chunk" => {
                        let text = update
                            .get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if !text.is_empty() {
                            let ev = self.store.append_event(
                                thread_id,
                                "assistant_delta",
                                json!({ "text": text }),
                                None,
                            );
                            if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                                s.live_events.push(ev.clone());
                            }
                            self.emit_thread_event(ev);
                        }
                    }
                    "agent_thought_chunk" => {
                        let text = update
                            .get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if !text.is_empty() {
                            let ev = self.store.append_event(
                                thread_id,
                                "thinking_delta",
                                json!({ "text": text }),
                                None,
                            );
                            self.emit_thread_event(ev);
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
                    }
                    "tool_call_update" => {
                        let ev = self.store.append_event(
                            thread_id,
                            "tool_update",
                            update.clone(),
                            None,
                        );
                        self.emit_thread_event(ev);
                    }
                    "plan" => {
                        let ev = self.store.append_event(thread_id, "plan", update.clone(), None);
                        self.emit_thread_event(ev);
                    }
                    "usage_update" => {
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
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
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
            }
            AcpEvent::FormCancel(cancel_rpc_id) => {
                let mut cancelled_id = None;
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
                    }
                }
                if let Some(rid) = cancelled_id {
                    let ev = self.store.append_event(
                        thread_id,
                        "form_resolved",
                        json!({ "requestId": rid, "status": "cancelled" }),
                        None,
                    );
                    self.emit_thread_event(ev);
                }
            }
            AcpEvent::Stderr(_) => {}
            AcpEvent::Exit(_) => {
                if let Some(live) = self.sessions.lock().await.remove(thread_id) {
                    if let Some(pid) = live.client.pid() {
                        self.tracker.unregister_session_root(pid);
                    }
                }
            }
        }
    }

    pub async fn stop_session(&self, thread_id: &str, reason: &str) -> Option<Thread> {
        self.store.get_thread(thread_id)?;
        let live_opt = self.sessions.lock().await.remove(thread_id);
        if let Some(live) = live_opt {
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
        Some(updated)
    }

    pub async fn approve(&self, thread_id: &str, input: ApprovalDecisionInput) -> bool {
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
        drop(map);

        let ev = self.store.append_event(
            thread_id,
            "approval_resolved",
            json!({ "requestId": input.request_id, "decision": input.decision }),
            None,
        );
        self.emit_thread_event(ev);
        if let Some(updated) = self.store.update_thread(
            thread_id,
            ThreadPatch {
                status: Some(ThreadStatus::Running),
                ..Default::default()
            },
        ) {
            self.emit_thread_upsert(updated);
        }
        true
    }

    pub async fn answer_form(&self, thread_id: &str, reply: FormReply) -> bool {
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
            return false;
        };
        let _ = form.fields;
        let _ = form.is_async;
        live.client.respond_form(form.rpc_id, payload);
        drop(map);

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
        let ev = self.store.append_event(
            thread_id,
            "secret_resolved",
            json!({ "requestId": input.request_id, "status": status }),
            None,
        );
        self.emit_thread_event(ev);
        true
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
        self.queued_messages.lock().remove(thread_id);
        self.pending_secrets.lock().remove(thread_id);

        if let Some(ref t) = existing {
            if let Some(ref wt) = t.worktree_path {
                let _ = self.git.remove_worktree(Path::new(&t.cwd), Path::new(wt)).await;
            }
        }
        let deleted = self.store.delete_thread(thread_id);
        if deleted {
            self.emit_thread_deleted(thread_id.to_string());
        }
        deleted
    }

    pub fn withdraw_queued_message(
        &self,
        thread_id: &str,
        event_id: &str,
    ) -> Option<(String, String)> {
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
        Some((event_id.to_string(), removed.1.content))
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
        let Some(thread) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        let ts = now_iso();
        let next_resume = resume_at
            .map(String::from)
            .unwrap_or_else(|| (Utc::now() + Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let item = AutoResumeItem {
            id: format!("ar_{}", Uuid::new_v4().simple()),
            attempted: None,
            content: content.to_string(),
            attachments,
            created_at: ts.clone(),
        };
        let mut schedule = thread.auto_resume.unwrap_or(ThreadAutoResume {
            resume_at: next_resume.clone(),
            reason: reason.unwrap_or("manual").to_string(),
            detail: detail.map(String::from),
            provider_instance_id: thread.provider_instance_id.clone(),
            items: vec![],
            retry_count: None,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        });
        schedule.resume_at = next_resume;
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
        let thread = self.store.get_thread(thread_id)?;
        let mut ar = thread.auto_resume?;
        let orig_len = ar.items.len();
        ar.items.retain(|i| i.id != item_id);
        if ar.items.len() == orig_len {
            return None;
        }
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

    pub async fn trigger_auto_resume_now(self: &Arc<Self>, thread_id: &str) -> Result<Option<Thread>, String> {
        let Some(thread) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        let Some(ar) = thread.auto_resume else {
            return Ok(Some(thread));
        };
        let combined = ar
            .items
            .iter()
            .map(|i| i.content.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let _ = self.cancel_auto_resume(thread_id);
        if !combined.is_empty() {
            let _ = self
                .send_message(
                    thread_id,
                    SendMessageInput {
                        content: combined,
                        expected_selection: None,
                        attachments: None,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: None,
                    },
                )
                .await?;
        }
        Ok(self.store.get_thread(thread_id))
    }

    pub fn reconcile_auto_resumes_with_usage(&self, usage: &[ProviderUsageSnapshot]) {
        let now_ms = Utc::now().timestamp_millis();
        for thread in self.store.list_auto_resume_threads() {
            let Some(mut ar) = thread.auto_resume.clone() else { continue };
            let snap = usage
                .iter()
                .find(|u| u.provider_instance_id == ar.provider_instance_id);
            if let Some(reset_at) = exhausted_reset_at(snap, now_ms) {
                if ar.resume_at != reset_at {
                    ar.resume_at = reset_at;
                    ar.updated_at = now_iso();
                    if let Some(u) = self.store.update_thread(
                        &thread.id,
                        ThreadPatch {
                            auto_resume: Some(Some(ar)),
                            ..Default::default()
                        },
                    ) {
                        self.emit_thread_upsert(u);
                    }
                }
            }
        }
    }

    pub async fn run_due_auto_resumes(self: &Arc<Self>) {
        let now = Utc::now();
        for thread in self.store.list_auto_resume_threads() {
            let Some(ref ar) = thread.auto_resume else { continue };
            if let Ok(dt) = DateTime::parse_from_rfc3339(&ar.resume_at) {
                if dt.with_timezone(&Utc) <= now {
                    let _ = self.trigger_auto_resume_now(&thread.id).await;
                }
            }
        }
    }

    pub async fn run_due_scheduled_tasks(self: &Arc<Self>) {
        let due = self.store.list_due_scheduled_tasks(&now_iso());
        for task in due {
            let next_run = task.cron.as_deref().and_then(|expr| {
                compute_next_cron_run(expr, Local::now())
                    .map(|dt| dt.with_timezone(&Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            });
            let _ = self
                .store
                .mark_scheduled_task_run(&task.id, next_run.as_deref());
            let _ = self
                .send_message(
                    &task.thread_id,
                    SendMessageInput {
                        content: task.prompt,
                        expected_selection: None,
                        attachments: None,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: None,
                    },
                )
                .await;
        }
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
        let (command, mut args) = self
            .runtimes
            .resolve_executable(instance.driver, instance.command.as_deref())
            .ok_or_else(|| {
                format!(
                    "ACP runtime for \"{}\" is not installed",
                    instance.driver.as_str()
                )
            })?;
        if let Some(ref extra) = instance.launch_args {
            args.extend(extra.clone());
        }
        let env = self.instances.build_env(&instance, None);
        let (client, _rx) = AcpClient::spawn(&command, &args, cwd, &env, None)?;
        let init_res = client.initialize().await;
        if let Err(e) = init_res {
            client.dispose().await;
            return Err(e);
        }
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
        let mut to_close = Vec::new();
        {
            let mut map = self.sessions.lock().await;
            let keys: Vec<String> = map
                .iter()
                .filter(|(_, s)| !s.busy)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(s) = map.remove(&k) {
                    to_close.push(s);
                }
            }
        }
        let count = to_close.len() as u64;
        for s in to_close {
            if let Some(pid) = s.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            s.client.dispose().await;
        }
        count
    }

    pub async fn check_idle_sessions(&self) {
        let idle_mins = self.store.get_app_settings().agent_idle_shutdown_minutes;
        if idle_mins == 0 {
            return;
        }
        let cutoff = std::time::Duration::from_secs(idle_mins * 60);
        let mut expired = Vec::new();
        {
            let mut map = self.sessions.lock().await;
            let keys: Vec<String> = map
                .iter()
                .filter(|(_, s)| !s.busy && s.last_activity.elapsed() >= cutoff)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(s) = map.remove(&k) {
                    expired.push(s);
                }
            }
        }
        for s in expired {
            if let Some(pid) = s.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            s.client.dispose().await;
        }
    }

    pub async fn shutdown_all(&self) {
        let all: Vec<LiveSession> = {
            let mut map = self.sessions.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        for s in all {
            if let Some(pid) = s.client.pid() {
                self.tracker.unregister_session_root(pid);
            }
            s.client.dispose().await;
        }
    }
}

async fn configure_acp_session(
    client: &AcpClient,
    session_id: &str,
    opts: &ParsedSessionOptions,
    model_id: &str,
    level: ThinkingLevel,
    mode: RuntimeMode,
) -> Result<(), String> {
    if !model_id.is_empty()
        && opts.current.as_deref() != Some(model_id)
        && (model_id != "default" || opts.models.iter().any(|m| m.id == model_id))
    {
        if let Some(ref m_opt) = opts.model {
            let _ = client
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": session_id, "configId": m_opt.id, "value": model_id }),
                    15_000,
                )
                .await;
        } else if opts.has_legacy_models {
            let _ = client.session_set_model(session_id, model_id).await;
        }
    }

    if let Some(ref eff) = opts.effort {
        let lvl_str = level.as_str();
        if eff.current_value.as_deref() != Some(lvl_str)
            && eff.options.iter().any(|o| o.value == lvl_str)
        {
            let _ = client
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": session_id, "configId": eff.id, "value": lvl_str }),
                    15_000,
                )
                .await;
        }
    }

    let candidates = runtime_mode_candidates(mode);
    if let Some(ref mode_opt) = opts.mode {
        if let Some(&wanted) = candidates
            .iter()
            .find(|&&c| mode_opt.options.iter().any(|o| o.value == c))
        {
            if mode_opt.current_value.as_deref() != Some(wanted) {
                let _ = client
                    .request(
                        "session/set_config_option",
                        json!({ "sessionId": session_id, "configId": mode_opt.id, "value": wanted }),
                        15_000,
                    )
                    .await;
            }
        }
        return Ok(());
    }
    if !opts.legacy_modes.is_empty() {
        if let Some(&wanted) = candidates
            .iter()
            .find(|&&c| opts.legacy_modes.iter().any(|m| m == c))
        {
            if opts.legacy_current_mode.as_deref() != Some(wanted) {
                let _ = client
                    .request(
                        "session/set_mode",
                        json!({ "sessionId": session_id, "modeId": wanted }),
                        15_000,
                    )
                    .await;
            }
        }
    }
    Ok(())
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
