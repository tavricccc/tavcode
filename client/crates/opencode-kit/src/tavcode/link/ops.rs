//! Typed REST operations on [`Link`] and local tavcode daemon start/stop helpers.

use std::sync::Arc;

use serde_json::{Value, json};
use tavcode_client_core::api::ApiClient;
use tavcode_client_core::connection::is_verified_loopback_http_url;
use tavcode_client_core::protocol::{
    ApprovalDecisionInput, CreateThreadInput, RuntimeMode, SecretSubmissionInput, SendMessageInput,
    ThinkingLevel, ThreadStatus,
};
use tavcode_client_core::ws::WsCommand;

use super::{
    Link, map_api_error, norm_path, run_on_runtime, runtime, stub_thread, stubs_for,
};
use crate::client::{MessagePageRequest, SessionQuery};
use crate::model::{
    Delivery, LocationInfo, ModelRef, Pending, SessionInfo, WireMessagePage,
};
use crate::project::WireProject;
use crate::prompt::Prompt;
use crate::tavcode::live::Live;
use crate::tavcode::prompt::{build_input, resolve_attachments};
use crate::tavcode::rows::is_working;
use crate::tavcode::{catalog, media, pending, session};
use crate::wire_error::{WireError, WireKind};

impl Link {
    /// Reads the newest page (populating `Live` and subscribing) or an older page projected alone.
    pub async fn read_message_page(self: &Arc<Self>, req: &MessagePageRequest) -> Result<WireMessagePage, WireError> {
        let _ = self.ensure_bootstrap().await;
        let session = req.session.clone();
        let cursor = req.cursor.clone();
        let one = req.one;

        if let Some(cur) = cursor {
            if one {
                let st = self.lock_state();
                if let Some(msg) = st.lives.get(&session).and_then(|l| l.message(&cur)) {
                    let stubs = stubs_for(std::slice::from_ref(&msg));
                    return Ok(WireMessagePage { messages: vec![msg], stubs, next_cursor: None });
                }
                return Err(WireError::session_not_found("GET", &format!("/api/threads/{session}/history")));
            }
            let before = cur.parse::<i64>().ok().filter(|&n| n > 0).ok_or_else(|| {
                WireError::new(
                    "GET",
                    &format!("/api/threads/{session}/history"),
                    WireKind::Status {
                        status: 400,
                        tag: Some("InvalidCursorError".into()),
                        message: Some("Invalid cursor".into()),
                    },
                )
            })?;
            let api = self.api.clone();
            let sid = session.clone();
            let page = run_on_runtime(async move { api.history_page(&sid, Some(before), None, None).await })
                .await?
                .map_err(|e| map_api_error("GET", &format!("/api/threads/{session}/history"), e))?;
            let thread = self
                .lock_state()
                .threads
                .iter()
                .find(|t| t.id == session)
                .cloned()
                .unwrap_or_else(|| stub_thread(&session));
            let messages = Live::new(thread, page.events).messages();
            let stubs = stubs_for(&messages);
            let next_cursor = (page.before > 0).then(|| page.before.to_string());
            return Ok(WireMessagePage { messages, stubs, next_cursor });
        }

        let api = self.api.clone();
        let sid = session.clone();
        let page = run_on_runtime(async move { api.history_page(&sid, None, None, None).await })
            .await?
            .map_err(|e| map_api_error("GET", &format!("/api/threads/{session}/history"), e))?;
        let messages = {
            let mut st = self.lock_state();
            let thread = st
                .threads
                .iter()
                .find(|t| t.id == session)
                .cloned()
                .unwrap_or_else(|| stub_thread(&session));
            let live = Live::new(thread, page.events);
            let seq = live.last_seq();
            let messages = live.messages();
            st.lives.insert(session.clone(), live);
            if let Some(cmd) = &st.ws_cmd {
                let _ = cmd.send(WsCommand::SubscribeThread { thread_id: session.clone(), after_seq: seq });
            }
            messages
        };
        let stubs = stubs_for(&messages);
        let next_cursor = (page.before > 0).then(|| page.before.to_string());
        Ok(WireMessagePage { messages, stubs, next_cursor })
    }

    pub async fn fetch_sessions(self: &Arc<Self>, query: &SessionQuery) -> Result<Vec<SessionInfo>, WireError> {
        self.ensure_bootstrap().await?;
        let st = self.lock_state();
        let search = query.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
        let dir_norm = query.directory.as_deref().map(norm_path);
        let mut out: Vec<SessionInfo> = st
            .threads
            .iter()
            .filter(|t| t.parent_thread_id.is_none())
            .filter(|t| query.archived.is_none_or(|a| t.settled == a))
            .filter(|t| query.project.as_deref().is_none_or(|p| t.project_id.as_deref() == Some(p)))
            .filter(|t| {
                dir_norm.as_deref().is_none_or(|want| {
                    norm_path(&t.cwd) == want
                        || t.worktree_path.as_deref().is_some_and(|w| norm_path(w) == want)
                })
            })
            .filter(|t| {
                search.as_deref().is_none_or(|q| {
                    t.title.to_lowercase().contains(q)
                        || t.id.to_lowercase().contains(q)
                        || t.cwd.to_lowercase().contains(q)
                })
            })
            .map(session::info)
            .collect();
        out.sort_by(|a, b| b.updated.cmp(&a.updated));
        if let Some(limit) = query.limit {
            out.truncate(limit);
        }
        Ok(out)
    }

    pub async fn fetch_session(self: &Arc<Self>, id: &str) -> Result<SessionInfo, WireError> {
        self.ensure_bootstrap().await?;
        self.lock_state()
            .threads
            .iter()
            .find(|t| t.id == id)
            .map(session::info)
            .ok_or_else(|| WireError::session_not_found("GET", &format!("/api/threads/{id}")))
    }

    pub async fn listed_session(self: &Arc<Self>, id: &str) -> Result<Option<SessionInfo>, WireError> {
        self.ensure_bootstrap().await?;
        Ok(self.lock_state().threads.iter().find(|t| t.id == id).map(session::info))
    }

    pub async fn fetch_children(self: &Arc<Self>, parent: &str) -> Result<Vec<SessionInfo>, WireError> {
        self.ensure_bootstrap().await?;
        let mut out: Vec<SessionInfo> = self
            .lock_state()
            .threads
            .iter()
            .filter(|t| t.parent_thread_id.as_deref() == Some(parent))
            .map(session::info)
            .collect();
        out.sort_by(|a, b| b.updated.cmp(&a.updated));
        Ok(out)
    }

    pub async fn wire_projects(self: &Arc<Self>) -> Result<Vec<WireProject>, WireError> {
        self.ensure_bootstrap().await?;
        let values: Vec<Value> = self.lock_state().projects.iter().map(session::project).collect();
        let bytes = serde_json::to_vec(&json!({ "data": values }))
            .map_err(|e| WireError::new("GET", "/api/bootstrap", WireKind::Other(e.to_string())))?;
        crate::project::parse_projects_wire_bytes(&bytes)
            .map_err(|e| WireError::new("GET", "/api/bootstrap", WireKind::Shape(e)))
    }

    pub async fn projects(self: &Arc<Self>, scope: &str) -> Result<Vec<crate::model::Project>, WireError> {
        let raw = self.wire_projects().await?;
        Ok(crate::project::with_project_scope(scope, || crate::project::commit_projects(raw)))
    }

    pub async fn active_sessions(self: &Arc<Self>) -> Result<Vec<String>, WireError> {
        self.ensure_bootstrap().await?;
        Ok(self.lock_state().threads.iter().filter(|t| is_working(t)).map(|t| t.id.clone()).collect())
    }

    pub async fn pending_requests(self: &Arc<Self>, session: &str, forms: bool) -> Result<Vec<Pending>, WireError> {
        let needs_load = {
            let st = self.lock_state();
            !st.lives.contains_key(session)
                && st
                    .threads
                    .iter()
                    .any(|t| t.id == session && (t.status == ThreadStatus::NeedsApproval || t.asks))
        };
        if needs_load {
            let _ = self.read_message_page(&MessagePageRequest::newest(session)).await;
        }
        let st = self.lock_state();
        let Some(live) = st.lives.get(session) else { return Ok(Vec::new()) };
        Ok(live
            .requests()
            .into_iter()
            .filter(|(_, ty, _)| if forms { *ty != "permission.asked" } else { *ty == "permission.asked" })
            .filter_map(|(_, ty, v)| pending::parse(ty, &v))
            .collect())
    }

    pub fn inbox(&self, session: &str) -> Vec<Value> {
        self.lock_state().lives.get(session).map(Live::inbox).unwrap_or_default()
    }

    pub async fn default_directory(self: &Arc<Self>) -> String {
        {
            let st = self.lock_state();
            if !st.home.is_empty() {
                return st.home.clone();
            }
        }
        if is_verified_loopback_http_url(&self.base)
            && let Some(home) = rune_core::dirs::home_from(|k| std::env::var_os(k))
        {
            let s = home.to_string_lossy().into_owned();
            if !s.is_empty() {
                self.lock_state().home = s.clone();
                return s;
            }
        }
        let api = self.api.clone();
        if let Ok(Ok(listing)) = run_on_runtime(async move { api.browse_dirs("", false, None).await }).await
            && !listing.dir.is_empty()
        {
            self.lock_state().home = listing.dir.clone();
            return listing.dir;
        }
        String::new()
    }

    pub async fn resolve_location(self: &Arc<Self>, directory: &str) -> Result<LocationInfo, WireError> {
        let api = self.api.clone();
        let dir = directory.to_owned();
        let project = run_on_runtime(async move { api.create_project(&dir, None).await })
            .await?
            .map_err(|e| map_api_error("POST", "/api/projects", e))?;
        {
            let mut st = self.lock_state();
            if let Some(slot) = st.projects.iter_mut().find(|p| p.id == project.id) {
                *slot = project.clone();
            } else {
                st.projects.insert(0, project.clone());
            }
        }
        Ok(LocationInfo {
            directory: project.path.clone(),
            project_id: project.id,
            project_directory: project.path.clone(),
            canonical: project.path,
        })
    }

    pub async fn create_session(
        self: &Arc<Self>,
        id: Option<&str>,
        directory: &str,
        isolation: Option<&str>,
        agent: Option<&str>,
        model: Option<&ModelRef>,
    ) -> Result<SessionInfo, WireError> {
        self.ensure_bootstrap().await?;
        let provider_instance_id = model
            .map(|m| m.provider.as_str())
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                let st = self.lock_state();
                st.instances
                    .iter()
                    .find(|i| i.enabled)
                    .or_else(|| st.instances.first())
                    .map(|i| i.id.clone())
            })
            .ok_or_else(|| {
                WireError::new("POST", "/api/threads", WireKind::Other("No provider account configured".into()))
            })?;
        let input = CreateThreadInput {
            id: id.map(str::to_owned),
            environment_id: None,
            project_id: None,
            parent_thread_id: None,
            title: None,
            cwd: directory.to_owned(),
            isolation: isolation.map(str::to_owned),
            provider_instance_id,
            model: model.map(|m| m.id.clone()).filter(|s| !s.is_empty()),
            thinking_level: model.and_then(|m| ThinkingLevel::from_str_opt(&m.variant)),
            runtime_mode: agent.and_then(RuntimeMode::from_str_opt),
            initial_prompt: None,
            attachments: None,
            auto_pull: None,
        };
        let api = self.api.clone();
        let thread = run_on_runtime(async move { api.create_thread(&input, None).await })
            .await?
            .map_err(|e| map_api_error("POST", "/api/threads", e))?;
        let info = session::info(&thread);
        let mut st = self.lock_state();
        if let Some(slot) = st.threads.iter_mut().find(|t| t.id == thread.id) {
            *slot = thread;
        } else {
            st.threads.insert(0, thread);
        }
        Ok(info)
    }

    pub async fn send_prompt_full(
        self: &Arc<Self>,
        session: &str,
        prompt: &Prompt,
        include_selection: bool,
    ) -> Result<Option<String>, WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        let prompt_owned = prompt.clone();
        let path = format!("/api/threads/{session}/messages");
        run_on_runtime(async move {
            let attachments = resolve_attachments(&api, &prompt_owned).await?;
            let input = build_input(&prompt_owned, attachments, include_selection);
            api.send_message(&sid, &input, None)
                .await
                .map_err(|e| map_api_error("POST", &format!("/api/threads/{sid}/messages"), e))?;
            Ok::<Option<String>, WireError>(prompt_owned.id)
        })
        .await?
        .map_err(|e| if e.path.is_empty() { WireError::new("POST", &path, e.kind) } else { e })
    }

    pub async fn send_text(
        self: &Arc<Self>,
        session: &str,
        text: &str,
        id: Option<&str>,
        model: Option<&ModelRef>,
    ) -> Result<(), WireError> {
        let input = SendMessageInput {
            id: id.filter(|s| !s.is_empty()).map(str::to_owned),
            content: text.to_owned(),
            expected_selection: None,
            attachments: None,
            model: model.map(|m| m.id.clone()).filter(|s| !s.is_empty()),
            thinking_level: model.and_then(|m| ThinkingLevel::from_str_opt(&m.variant)),
            runtime_mode: None,
            provider_instance_id: model.map(|m| m.provider.clone()).filter(|s| !s.is_empty()),
            mode: None,
        };
        let api = self.api.clone();
        let sid = session.to_owned();
        run_on_runtime(async move { api.send_message(&sid, &input, None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/messages"), e))?;
        Ok(())
    }

    pub async fn stop(self: &Arc<Self>, session: &str) -> Result<Option<bool>, WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        run_on_runtime(async move { api.stop_thread(&sid, None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/stop"), e))?;
        Ok(Some(true))
    }

    pub async fn reply_permission(self: &Arc<Self>, session: &str, request: &str, decision: &str) -> Result<(), WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        let input = ApprovalDecisionInput {
            request_id: request.to_owned(),
            decision: pending::decision(decision).to_owned(),
            option_id: None,
        };
        run_on_runtime(async move { api.approve(&sid, &input, None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/approve"), e))?;
        Ok(())
    }

    pub async fn reply_form(self: &Arc<Self>, session: &str, form: &str, answer: Option<Value>) -> Result<(), WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        if pending::is_secret(form) {
            let input = match answer {
                Some(ref ans) => SecretSubmissionInput {
                    request_id: form.to_owned(),
                    value: pending::secret_value(ans),
                    cancelled: None,
                },
                None => SecretSubmissionInput {
                    request_id: form.to_owned(),
                    value: None,
                    cancelled: Some(true),
                },
            };
            run_on_runtime(async move { api.submit_secret(&sid, &input, None).await })
                .await?
                .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/secret"), e))?;
            return Ok(());
        }
        let reply = pending::form_reply(form, answer.as_ref());
        run_on_runtime(async move { api.answer_form(&sid, &reply, None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/form"), e))?;
        Ok(())
    }

    pub async fn withdraw_queued(self: &Arc<Self>, session: &str, item: &str) -> Result<(), WireError> {
        let api = self.api.clone();
        let (sid, eid) = (session.to_owned(), item.to_owned());
        run_on_runtime(async move { api.withdraw_queued_message(&sid, &eid, None).await })
            .await?
            .map_err(|e| map_api_error("DELETE", &format!("/api/threads/{session}/queue/{item}"), e))?;
        Ok(())
    }

    pub async fn set_delivery(self: &Arc<Self>, session: &str, item: &str, delivery: Delivery) -> Result<(), WireError> {
        if delivery != Delivery::Steer {
            return Err(WireError::unsupported("PATCH", &format!("/api/threads/{session}/queue/{item}")));
        }
        let api = self.api.clone();
        let (sid, eid) = (session.to_owned(), item.to_owned());
        run_on_runtime(async move { api.change_queue(&sid, &eid, "send", None, None).await })
            .await?
            .map_err(|e| map_api_error("PATCH", &format!("/api/threads/{session}/queue/{item}"), e))?;
        Ok(())
    }

    pub async fn rename(self: &Arc<Self>, session: &str, title: &str) -> Result<(), WireError> {
        let trimmed = title.trim();
        let api = self.api.clone();
        let sid = session.to_owned();
        if trimmed.is_empty() {
            run_on_runtime(async move { api.organize_thread(&sid, "rename", None, None).await })
                .await?
                .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/organize"), e))?;
            return Ok(());
        }
        let title_owned = trimmed.to_owned();
        run_on_runtime(async move { api.organize_thread(&sid, "rename", Some(&title_owned), None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/organize"), e))?;
        Ok(())
    }

    pub async fn set_archived(self: &Arc<Self>, session: &str, archived: bool) -> Result<(), WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        let action = if archived { "settle" } else { "unsettle" };
        run_on_runtime(async move { api.organize_thread(&sid, action, None, None).await })
            .await?
            .map_err(|e| map_api_error("POST", &format!("/api/threads/{session}/organize"), e))?;
        Ok(())
    }

    pub async fn view(self: &Arc<Self>, session: &str) -> Result<(), WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        run_on_runtime(async move { api.update_thread(&sid, &json!({ "unread": false }), None).await })
            .await?
            .map_err(|e| map_api_error("PATCH", &format!("/api/threads/{session}"), e))?;
        Ok(())
    }

    pub async fn delete(self: &Arc<Self>, session: &str) -> Result<(), WireError> {
        let api = self.api.clone();
        let sid = session.to_owned();
        run_on_runtime(async move { api.delete_thread(&sid, None).await })
            .await?
            .map_err(|e| map_api_error("DELETE", &format!("/api/threads/{session}"), e))?;
        let mut st = self.lock_state();
        st.threads.retain(|t| t.id != session);
        st.lives.remove(session);
        Ok(())
    }

    pub async fn media(self: &Arc<Self>, hash: &str) -> Result<Vec<u8>, WireError> {
        let Some(src) = media::source(hash) else {
            return Err(WireError::session_not_found("GET", &format!("/api/media/{hash}")));
        };
        let api = self.api.clone();
        let (thread, event, path) = (src.thread, src.event, src.path);
        let (bytes, _) = run_on_runtime(async move {
            api.get_file_bytes(&thread, Some(&event), &path, None, None, |_| {}).await
        })
        .await?
        .map_err(|e| map_api_error("GET", &format!("/api/media/{hash}"), e))?;
        Ok(bytes)
    }

    pub async fn health(self: &Arc<Self>) -> Result<tavcode_client_core::protocol::DaemonHealthResponse, WireError> {
        let api = self.api.clone();
        run_on_runtime(async move { api.health(None).await })
            .await?
            .map_err(|e| map_api_error("GET", "/api/health", e))
    }

    pub async fn catalog_providers(self: &Arc<Self>) -> Result<Value, WireError> {
        self.ensure_bootstrap().await?;
        Ok(json!({ "data": catalog::providers(&self.lock_state().instances) }))
    }

    pub async fn catalog_models(self: &Arc<Self>) -> Result<Value, WireError> {
        self.ensure_bootstrap().await?;
        Ok(json!({ "data": catalog::models(&self.lock_state().instances) }))
    }

    pub fn catalog_agents(&self) -> Value {
        json!({ "data": catalog::agents() })
    }
}

/// Ensures the local tavcode daemon is running (starting `tavcode-daemon` detached if needed)
/// and returns its [`Server`] handle plus optional PID and version.
pub fn ensure_local_daemon(
    timeout: std::time::Duration,
) -> Result<(crate::client::Server, Option<u32>, Option<String>), String> {
    let cfg = tavcode_client_core::connection::DaemonConfig::from_env();
    let api = ApiClient::new(cfg.base_url.clone(), cfg.auth_token.clone());
    let res = runtime().block_on(tavcode_client_core::daemon::ensure_daemon_started(&api, &cfg, timeout));
    if res.already_running || res.started {
        let mut server = crate::client::Server::anonymous(&res.url);
        if !cfg.is_local_loopback()
            && let Some(token) = cfg.auth_token.as_deref()
        {
            server = server.with_password(token);
        }
        let version = res.health.and_then(|h| h.version);
        Ok((server, res.pid, version))
    } else {
        Err(res.error.unwrap_or_else(|| format!("Cannot reach local daemon at {}", res.url)))
    }
}

/// Stops the local tavcode daemon via `POST /api/shutdown`.
pub fn stop_local_daemon(for_update: bool) -> Result<(), String> {
    let cfg = tavcode_client_core::connection::DaemonConfig::from_env();
    let api = ApiClient::new(cfg.base_url.clone(), cfg.auth_token.clone());
    runtime()
        .block_on(tavcode_client_core::daemon::stop_local_daemon(&api, &cfg, for_update))
        .map_err(|e| e.to_string())
}
