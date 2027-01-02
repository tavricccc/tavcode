use super::*;

impl SessionManager {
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

    pub(super) async fn dispatch_turn(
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

        if input.id.as_deref().is_some_and(|id| !crate::protocol::is_event_id(id)) {
            return Err("訊息編號格式不符".to_string());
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
                .await?
            {
                thread = updated;
            }
        }

        // Serialize claiming, publishing and enqueueing with the turn loop's dequeue.
        let event = {
            let steer = input.mode.as_deref() == Some("steer");
            let sessions = if steer { Some(self.sessions.lock().await) } else { None };
            let mut active = self.active_turns.lock();
            // A client that lost the reply sends the same message again.
            if let Some(event) = input.id.as_deref().and_then(|id| self.store.get_message_file_event(thread_id, id)) {
                let queued = event.payload["pending"].as_bool().unwrap_or(false);
                return Ok(SendMessageResult { thread, event, queued });
            }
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
            let event = self.store.append_event(thread_id, "user_message", payload, input.id.clone());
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
    pub(super) async fn announce_child_run(&self, thread_id: &str) {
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
    pub(super) async fn run_queue(self: &Arc<Self>, thread_id: &str, mut go_on: bool) {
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

    pub(super) async fn fail_turn(&self, thread_id: &str, message: &str, reason: Option<&str>) {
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
}
