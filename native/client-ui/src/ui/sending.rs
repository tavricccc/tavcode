use super::*;

pub fn composer_key(target: Option<&str>) -> String {
    target.unwrap_or("new").to_string()
}

/// When the agent gets a message.
pub(crate) enum Due {
    Now,
    /// It works already. The mode says whether the message guides that work or waits for its end.
    Busy(String),
    /// Once the quota is there again.
    Scheduled,
}

/// A message on its way to the computer.
pub(crate) struct OutgoingMessage {
    pub(super) started: Instant,
    pub(super) draft: String,
    /// What the conversation will have, so that it is drawn like every other message from the start.
    pub(super) event: ThreadEvent,
    pub(super) scheduled: bool,
    pub(super) echoed: bool,
}

impl OutgoingMessage {
    pub(super) fn new(key: &str, draft: String, content: &str, attachments: Option<&[AttachmentInput]>, due: Due) -> Self {
        let scheduled = matches!(due, Due::Scheduled);
        let mode = if let Due::Busy(mode) = due { Some(mode) } else { None };
        let payload = [
            ("content", serde_json::json!(content)),
            ("attachments", serde_json::json!(attachments)),
            ("pending", serde_json::json!(scheduled || mode.is_some())),
            ("mode", serde_json::json!(mode)),
        ];
        let event = ThreadEvent {
            seq: 0,
            id: format!("outgoing-{key}"),
            thread_id: key.to_owned(),
            kind: "user_message".into(),
            payload: payload.into_iter().map(|(name, value)| (name.to_owned(), value)).collect(),
            created_at: String::new(),
        };
        Self { started: Instant::now(), draft, event, scheduled, echoed: false }
    }

    pub(super) fn content(&self) -> &str {
        crate::timeline::event_text_ref(&self.event)
    }

    pub(super) fn restore(&self, current: &str) -> String {
        if self.echoed || self.draft.is_empty() {
            current.to_owned()
        } else if current.is_empty() {
            self.draft.clone()
        } else {
            format!("{}\n\n{current}", self.draft)
        }
    }
}

#[test]
fn failed_send_keeps_both_the_original_message_and_the_next_draft() {
    let mut message = OutgoingMessage::new("t", "上一則".into(), "上一則", None, Due::Now);
    assert_eq!(message.restore(""), "上一則");
    assert_eq!(message.restore("下一則"), "上一則\n\n下一則");
    message.echoed = true;
    assert_eq!(message.restore("下一則"), "下一則");
}

#[test]
fn an_outgoing_message_waits_only_while_the_agent_cannot_take_it() {
    let waits = |due| queue::waiting(&OutgoingMessage::new("t", String::new(), "內容", None, due).event);
    assert!(!waits(Due::Now));
    assert!(waits(Due::Busy("steer".into())));
    assert!(waits(Due::Busy("queue".into())));
    assert!(waits(Due::Scheduled));
}

impl TavcodeApp {
    pub(crate) fn update_thread_model(
        &mut self,
        target_thread_id: Option<&str>,
        provider_instance_id: Option<String>,
        model: Option<String>,
        thinking_level: Option<ThinkingLevel>,
        runtime_mode: Option<RuntimeMode>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tid) = target_thread_id {
            let mut patch = serde_json::Map::new();
            if let Some(ref pid) = provider_instance_id {
                patch.insert("providerInstanceId".into(), json!(pid));
            }
            if let Some(ref m) = model {
                patch.insert("model".into(), json!(m));
            }
            if let Some(th) = thinking_level {
                patch.insert("thinkingLevel".into(), json!(th));
            }
            if let Some(rm) = runtime_mode {
                patch.insert("runtimeMode".into(), json!(rm));
            }
            let env = self.threads.iter().find(|t| t.id == tid).map(|t| t.environment_id.clone());
            let account = provider_instance_id.as_ref().and_then(|pid| {
                self.instances_for(env.as_deref()).iter().find(|i| i.id == *pid).cloned()
            });
            if let Some(thr) = self.threads.iter_mut().find(|t| t.id == tid) {
                if let Some(ref pid) = provider_instance_id {
                    thr.provider_instance_id = pid.clone();
                    if let Some(inst) = &account {
                        thr.provider_driver = inst.driver;
                        thr.provider_instance_name = inst.display_name.clone();
                        thr.provider_badge = inst.badge.clone();
                    }
                }
                if let Some(ref m) = model {
                    thr.model = m.clone();
                }
                if let Some(th) = thinking_level {
                    thr.thinking_level = th;
                }
                if let Some(rm) = runtime_mode {
                    thr.runtime_mode = rm;
                }
                let env_id = thr.environment_id.clone();
                if let Ok(base) = self.base_url_for_env(&env_id) {
                    let api = self.api.clone();
                    let tx = self.ui_tx.clone();
                    let id_owned = tid.to_string();
                    let body = serde_json::Value::Object(patch);
                    self.rt.spawn(async move {
                        if let Ok(updated) = api.update_thread(&id_owned, &body, base.as_deref()).await {
                            let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                        }
                    });
                }
            }
            if self.active_thread_id.as_deref() == Some(tid) && !self.has_open_draft() {
                if let Some(pid) = provider_instance_id {
                    self.selected_provider_instance_id = Some(pid);
                }
                if let Some(m) = model {
                    self.selected_model = m;
                }
                if let Some(th) = thinking_level {
                    self.selected_thinking = th;
                }
                if let Some(rm) = runtime_mode {
                    self.selected_runtime_mode = rm;
                }
            }
        } else {
            if let Some(pid) = provider_instance_id {
                self.selected_provider_instance_id = Some(pid);
            }
            if let Some(m) = model {
                self.selected_model = m;
            }
            if let Some(th) = thinking_level {
                self.selected_thinking = th;
            }
            if let Some(rm) = runtime_mode {
                self.selected_runtime_mode = rm;
            }
        }
        cx.notify();
    }

    pub(crate) fn quota_exhausted_reset_at(
        &self,
        provider_instance_id: Option<&str>,
        environment_id: Option<&str>,
    ) -> Option<String> {
        let env = environment_id.filter(|id| !id.is_empty())
            .or_else(|| self.primary_environment.as_ref().map(|e| e.id.as_str()))?;
        modals::usage::exhausted_reset_at(&self.usage, env, provider_instance_id?, chrono::Utc::now())
    }

    pub(crate) fn will_schedule_send(
        &self,
        thread: Option<&Thread>,
        provider_instance_id: Option<&str>,
        environment_id: Option<&str>,
    ) -> bool {
        if thread.is_some_and(|thr| thr.auto_resume.as_ref().is_some_and(|ar| ar.provider_instance_id == thr.provider_instance_id)) {
            return true;
        }
        self.auto_resume_for(environment_id)
            && self
                .quota_exhausted_reset_at(provider_instance_id, environment_id)
                .is_some()
    }

    /// The message that opens a conversation which has nothing else to show yet.
    pub(super) fn first_message(&self, thread_id: Option<&str>) -> Option<&OutgoingMessage> {
        let Some(id) = thread_id else {
            let created = self.first_message.as_ref().filter(|(id, _)| id.is_none());
            return self.sending.get("new").or(created.map(|(_, message)| message));
        };
        let (_, message) = self.first_message.as_ref().filter(|(known, _)| known.as_deref() == Some(id))?;
        let shown = self.events_by_thread.get(id).is_some_and(|events| events.iter().any(|e| e.kind == "user_message"));
        (!shown).then_some(message)
    }

    /// How far above its place the reply box still is, on its way down from the new chat page.
    pub(super) fn composer_lift(&self, thread_id: Option<&str>, bottom: f32, cx: &App) -> f32 {
        const MOVE: Duration = Duration::from_millis(340);
        let message = match (&self.first_message, thread_id) {
            (Some((Some(known), message)), Some(id)) if known == id => message,
            (_, None) => match self.first_message(None) {
                Some(message) => message,
                None => return 0.0,
            },
            _ => return 0.0,
        };
        let (from, passed) = (self.draft_composer_bottom.get(), message.started.elapsed());
        if from <= 0.0 || passed >= MOVE || self.phone.active() || cx.reduce_motion() {
            return 0.0;
        }
        (bottom - from).max(0.0) * (1.0 - slide::curve(passed.as_secs_f32() / MOVE.as_secs_f32()))
    }

    /// The message on its way that `thread_id` does not have yet.
    pub(super) fn outgoing(&self, thread_id: &str) -> Option<&OutgoingMessage> {
        self.sending.get(thread_id).filter(|message| !message.echoed)
    }

    /// `text` is what the reply box has, and `content` what goes to the agent.
    fn begin_send(
        &mut self,
        key: &str,
        text: &str,
        content: &str,
        attachments: Option<&[AttachmentInput]>,
        due: Due,
        cx: &mut Context<Self>,
    ) {
        let mut draft = String::new();
        if let Some(input) = self.composer_input_existing((key != "new").then_some(key))
            && input.read(cx).text().trim() == text.trim()
        {
            draft = input.read(cx).text().to_owned();
            input.update(cx, |i, cx| i.clear(cx));
        }
        self.sending.insert(key.to_owned(), OutgoingMessage::new(key, draft, content, attachments, due));
        cx.notify();
    }

    /// Sends a message strictly to `target_thread_id` (or creates a new thread when `None`),
    /// so split panes and subagent composers never misroute into another thread.
    pub(crate) fn send_message_for_thread(
        &mut self,
        target_thread_id: Option<String>,
        content: String,
        cx: &mut Context<Self>,
    ) {
        if self.settings.notifications_enabled {
            platform().prepare_notifications();
        }
        if self.offline.active() {
            self.toast("目前離線，連上電腦後才能傳送", true);
            cx.notify();
            return;
        }
        let target_key = composer_key(target_thread_id.as_deref());
        if self.sending.contains_key(&target_key) { return; }
        if self.try_local_command(target_thread_id.as_deref(), &content, cx) {
            return;
        }
        let has_uploading = self.attachments_for(&target_key).iter().any(|(id, file)| {
            file.path.is_none() && file.data_url.is_none() && content.contains(&attachment_marker(*id))
        });
        if has_uploading {
            self.toast("附件還在上傳", false);
            cx.notify();
            return;
        }
        let sent_text = content.clone();
        let mut content = content;
        // Preserve draft and attachments until validation & network send actually succeed.
        let (sent_attachment_ids, attachments) = match self.pending_attachments_by_key.get(&target_key) {
            Some(list) if !list.is_empty() => {
                let ids: Vec<u64> = list.iter().map(|(id, _)| *id).collect();
                let mut items = Vec::new();
                for (id, file) in list {
                    let marker = attachment_marker(*id);
                    if !content.contains(&marker) { continue; }
                    let path = file.path.as_deref().unwrap_or_default();
                    // Other files go by their path in the text, as in the web app.
                    if !file.mime_type.starts_with("image/") {
                        content = content.replace(&marker, &format!(" {} ", attachments::file_token(path, &file.name)));
                        continue;
                    }
                    content = content.replace(&marker, &format!(" {path} "));
                    // The data URL is only for instant preview. Send the uploaded path once.
                    items.push(AttachmentInput {
                        name: file.name.clone(), mime_type: file.mime_type.clone(),
                        path: file.path.clone(), data_url: if file.path.is_none() { file.data_url.clone() } else { None },
                    });
                }
                if content.trim().is_empty() && items.is_empty() { return; }
                (ids, (!items.is_empty()).then_some(items))
            }
            _ => (Vec::new(), None),
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();

        if let Some(tid) = target_thread_id {
            let Some(thread) = self.threads.iter().find(|t| t.id == tid).cloned() else {
                self.toast("找不到目標對話，已中止送出", true);
                cx.notify();
                return;
            };
            let base = match self.base_url_for_env(&thread.environment_id) {
                Ok(b) => b,
                Err(err) => {
                    self.toast(err, true);
                    cx.notify();
                    return;
                }
            };
            let active_schedule_reset = thread
                .auto_resume
                .as_ref()
                .filter(|ar| ar.provider_instance_id == thread.provider_instance_id)
                .map(|ar| ar.resume_at.clone());
            let standby_reset = if active_schedule_reset.is_none()
                && self.auto_resume_for(Some(&thread.environment_id))
            {
                self.quota_exhausted_reset_at(
                    Some(&thread.provider_instance_id),
                    Some(&thread.environment_id),
                )
            } else {
                None
            };
            let resume_at = active_schedule_reset.or(standby_reset);
            let is_running = matches!(
                thread.status,
                ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent
            );
            let mode = is_running.then(|| self.send_mode_for(&target_key).to_string());
            let due = match &mode {
                _ if resume_at.is_some() => Due::Scheduled,
                Some(mode) => Due::Busy(mode.clone()),
                None => Due::Now,
            };
            self.begin_send(&target_key, &sent_text, &content, attachments.as_deref(), due, cx);
            // Whoever sends wants to see the message and its reply, wherever they had scrolled to.
            self.timeline_state.follow_newest(&tid);
            if let Some(resume_at) = resume_at {
                let reason = if thread.auto_resume.is_some() {
                    None
                } else {
                    Some("quota_exhausted")
                };
                self.rt.spawn(async move {
                    match api
                        .queue_auto_resume(
                            &tid,
                            &content,
                            attachments.as_deref(),
                            reason,
                            Some(&resume_at),
                            base.as_deref(),
                        )
                        .await
                    {
                        Ok(updated) => {
                            let _ = ui_tx.send(UiSignal::MessageSent {
                                target_key,
                                accepted: None,
                                sent_attachment_ids,
                            });
                            let _ = ui_tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                        }
                        Err(e) => {
                            let _ = ui_tx.send(UiSignal::SendFailed(
                                target_key,
                                format!("排定送出失敗：{e}"),
                            ));
                        }
                    }
                });
                return;
            }
            let input = SendMessageInput {
                id: None,
                content,
                expected_selection: Some(ExpectedSelection {
                    provider_instance_id: thread.provider_instance_id.clone(),
                    runtime_mode: thread.runtime_mode,
                    model: thread.model.clone(),
                    thinking_level: thread.thinking_level,
                }),
                attachments,
                model: Some(thread.model.clone()),
                thinking_level: Some(thread.thinking_level),
                runtime_mode: Some(thread.runtime_mode),
                provider_instance_id: Some(thread.provider_instance_id.clone()),
                mode,
            };
            self.rt.spawn(async move {
                match api.send_message(&tid, &input, base.as_deref()).await {
                    Ok(mut response) => {
                        let _ = ui_tx.send(UiSignal::MessageSent {
                            target_key,
                            accepted: response.get_mut("event").and_then(|value| {
                                serde_json::from_value(value.take()).ok()
                            }),
                            sent_attachment_ids,
                        });
                    }
                    Err(e) => {
                        let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("傳送失敗：{e}")));
                    }
                }
            });
        } else {
            let env_id = self.draft_env().map(str::to_string);
            let accounts = self.instances_for(env_id.as_deref());
            let Some(inst_id) = self
                .selected_provider_instance_id
                .clone()
                .filter(|id| accounts.iter().any(|i| i.enabled && i.id == *id))
            else {
                self.toast("執行裝置上沒有可用的服務供應商", true);
                cx.notify();
                return;
            };
            if self.new_thread_cwd.trim().is_empty() {
                self.toast("請先選擇專案或資料夾", true);
                cx.notify();
                return;
            }
            let base = match env_id.as_deref().map(|eid| self.base_url_for_env(eid)) {
                Some(Ok(b)) => b,
                Some(Err(err)) => {
                    self.toast(err, true);
                    cx.notify();
                    return;
                }
                None => None,
            };
            self.begin_send(&target_key, &sent_text, &content, attachments.as_deref(), Due::Now, cx);
            let standby_reset = if self.auto_resume_for(env_id.as_deref()) {
                self.quota_exhausted_reset_at(Some(&inst_id), env_id.as_deref())
            } else {
                None
            };
            if let Some(resume_at) = standby_reset {
                let title: String = content.trim().chars().take(60).collect();
                let input = CreateThreadInput {
                    id: None,
                    auto_pull: Some(self.modal_state.auto_pull),
                    environment_id: env_id,
                    project_id: None,
                    parent_thread_id: None,
                    title: Some(if title.is_empty() { "排定對話".to_string() } else { title }),
                    cwd: self.new_thread_cwd.clone(),
                    isolation: Some(if self.new_thread_worktree {
                        "worktree".to_string()
                    } else {
                        "shared".to_string()
                    }),
                    provider_instance_id: inst_id,
                    model: Some(self.selected_model.clone()),
                    thinking_level: Some(self.selected_thinking),
                    runtime_mode: Some(self.selected_runtime_mode),
                    initial_prompt: None,
                    attachments: None,
                };
                self.rt.spawn(async move {
                    match api.create_thread(&input, base.as_deref()).await {
                        Ok(thread) => {
                            let queued = api
                                .queue_auto_resume(
                                    &thread.id,
                                    &content,
                                    attachments.as_deref(),
                                    Some("quota_exhausted"),
                                    Some(&resume_at),
                                    base.as_deref(),
                                )
                                .await;
                            match queued {
                                Ok(thread) => {
                                    let _ = ui_tx.send(UiSignal::MessageSent {
                                        target_key,
                                        accepted: None,
                                        sent_attachment_ids,
                                    });
                                    let _ = ui_tx.send(UiSignal::ThreadCreated(Box::new(thread)));
                                }
                                Err(e) => {
                                    // The words stay in the reply box, so an empty conversation has no use.
                                    let _ = api.delete_thread(&thread.id, base.as_deref()).await;
                                    let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("排定送出失敗：{e}")));
                                }
                            }
                        }
                        Err(e) => {
                            let _ = ui_tx.send(UiSignal::SendFailed(
                                target_key,
                                format!("建立排定對話失敗：{e}"),
                            ));
                        }
                    }
                });
                return;
            }
            let input = CreateThreadInput {
                id: None,
                auto_pull: Some(self.modal_state.auto_pull),
                environment_id: env_id,
                project_id: None,
                parent_thread_id: None,
                title: None,
                cwd: self.new_thread_cwd.clone(),
                isolation: Some(if self.new_thread_worktree {
                    "worktree".to_string()
                } else {
                    "shared".to_string()
                }),
                provider_instance_id: inst_id,
                model: Some(self.selected_model.clone()),
                thinking_level: Some(self.selected_thinking),
                runtime_mode: Some(self.selected_runtime_mode),
                initial_prompt: Some(content),
                attachments,
            };
            self.rt.spawn(async move {
                match api.create_thread(&input, base.as_deref()).await {
                    Ok(thread) => {
                        let _ = ui_tx.send(UiSignal::MessageSent {
                            target_key,
                            accepted: None,
                            sent_attachment_ids,
                        });
                        let _ = ui_tx.send(UiSignal::ThreadCreated(Box::new(thread)));
                    }
                    Err(e) => {
                        let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("建立對話失敗：{e}")));
                    }
                }
            });
        }
    }

    pub(crate) fn attach_files_for_target(&mut self, target_thread_id: Option<String>, cx: &mut Context<Self>) {
        self.pick_attachments(target_thread_id, false, cx);
    }

    pub(super) fn pick_attachments(&mut self, target: Option<String>, photos: bool, cx: &mut Context<Self>) {
        let picked = platform().choose_attachments(photos);
        cx.spawn(async move |this, cx| {
            let result = picked.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(paths) => this.upload_local_paths_for_target(target, paths, cx),
                    Err(error) => this.toast(format!("無法選取附件：{error}"), true),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
