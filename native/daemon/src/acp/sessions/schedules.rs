use super::*;

pub(super) fn resume_item(content: String, attachments: Option<Vec<AttachmentInput>>, ts: &str) -> AutoResumeItem {
    AutoResumeItem {
        id: format!("ar_{}", Uuid::new_v4().simple()),
        attempted: None,
        content,
        attachments,
        created_at: ts.into(),
    }
}

impl SessionManager {
    pub(super) fn schedule_interrupted_turn(&self, thread: &Thread, input: SendMessageInput, worked: bool, error: &str) {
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
        self.drop_schedule(thread_id)
    }

    pub(super) fn drop_schedule(&self, thread_id: &str) -> Option<Thread> {
        self.early_resumes.lock().remove(thread_id);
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
        let result = if current.is_some_and(|ar| ar.updated_at == version && !queue::snoozed(&ar)
            && ar.is_on(self.store.get_app_settings().auto_resume_enabled))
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
            if !ar.resume_at.is_empty() && ar.is_on(global_enabled)
                && !queue::snoozed(&ar)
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
                let ready = !schedule.resume_at.is_empty() && schedule.is_on(enabled)
                    && !queue::snoozed(&schedule)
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
}
