//! What a conversation still waits for, and how to keep it from being sent.

use super::*;

const PREVIEW_CHARS: usize = 200;

/// While this exists, no schedule of the conversation can be sent.
struct HeldSchedule<'a> {
    sessions: &'a SessionManager,
    thread_id: &'a str,
}

impl Drop for HeldSchedule<'_> {
    fn drop(&mut self) {
        self.sessions.resuming.lock().remove(self.thread_id);
    }
}

impl SessionManager {
    /// A schedule on its way is let through first. It then counts as a running turn, which a stop ends.
    async fn hold_schedule<'a>(&'a self, thread_id: &'a str) -> HeldSchedule<'a> {
        while !self.resuming.lock().insert(thread_id.to_owned()) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        HeldSchedule { sessions: self, thread_id }
    }

    /// The user wants quiet, so what is held must not start the conversation again. It stays, paused.
    pub async fn stop_by_user(self: &Arc<Self>, thread_id: &str) -> Option<Thread> {
        let _held = self.hold_schedule(thread_id).await;
        let stopped = self.stop_session(thread_id, "使用者手動停止").await?;
        let Some(mut schedule) = self.store.get_thread(thread_id).and_then(|t| t.auto_resume) else {
            return Some(stopped);
        };
        schedule.automatic = Some(false);
        self.save_recovery(thread_id, schedule).ok().or(Some(stopped))
    }

    /// Stops a delegate and drops everything that would start it again. Also returns how many
    /// messages were dropped.
    pub async fn cancel_delegate(self: &Arc<Self>, thread_id: &str) -> Option<(Thread, usize)> {
        let _held = self.hold_schedule(thread_id).await;
        let queued = self.queued_messages.lock().get(thread_id).map_or(0, Vec::len);
        let stopped = self.stop_session(thread_id, "由父對話取消").await?;
        let held = self.store.get_thread(thread_id).and_then(|t| t.auto_resume).map_or(0, |ar| ar.items.len());
        Some((self.drop_schedule(thread_id).unwrap_or(stopped), queued + held))
    }

    /// Messages that were not sent yet and questions for the user. Empty when there is nothing.
    pub fn pending(&self, thread: &Thread) -> serde_json::Map<String, Value> {
        let message = |id: &str, text: &str| json!({ "messageId": id, "content": waits::shorten(text, PREVIEW_CHARS) });
        let mut out = serde_json::Map::new();
        if thread.asks || thread.status == ThreadStatus::NeedsApproval {
            out.insert("waitsForUser".into(), json!(true));
        }
        let queued: Vec<Value> = self.queued_messages.lock().get(&thread.id)
            .map(|queue| queue.iter().map(|(id, input)| message(id, &input.content)).collect())
            .unwrap_or_default();
        if !queued.is_empty() {
            out.insert("queued".into(), json!(queued));
        }
        if let Some(ar) = &thread.auto_resume {
            let sends_itself = ar.is_on(self.store.get_app_settings().auto_resume_enabled)
                && !ar.resume_at.is_empty()
                && ar.provider_instance_id == thread.provider_instance_id;
            out.insert("held".into(), json!({
                "reason": ar.reason,
                "until": ar.snoozed_until.as_ref().unwrap_or(&ar.resume_at),
                "sendsItself": sends_itself,
                "messages": ar.items.iter().map(|item| message(&item.id, &item.content)).collect::<Vec<_>>(),
            }));
        }
        out
    }

    /// Takes back one message, or all of them, and returns what they said.
    pub async fn withdraw_pending(&self, thread_id: &str, message_id: Option<&str>) -> Vec<Value> {
        let _held = self.hold_schedule(thread_id).await;
        let wanted = |id: &str| message_id.is_none_or(|one| one == id);
        let queued: Vec<String> = self.queued_messages.lock().get(thread_id)
            .map(|queue| queue.iter().map(|(id, _)| id.clone()).filter(|id| wanted(id)).collect())
            .unwrap_or_default();
        let mut taken: Vec<Value> = queued.iter()
            .filter_map(|id| Some(json!({ "messageId": id, "content": self.withdraw_queued_message(thread_id, id)?.content })))
            .collect();
        if let Some(mut schedule) = self.store.get_thread(thread_id).and_then(|t| t.auto_resume) {
            let (gone, kept): (Vec<_>, Vec<_>) = schedule.items.into_iter().partition(|item| wanted(&item.id));
            if !gone.is_empty() {
                taken.extend(gone.iter().map(|item| json!({ "messageId": item.id, "content": item.content })));
                schedule.items = kept;
                if schedule.items.is_empty() {
                    self.drop_schedule(thread_id);
                } else if let Err(e) = self.save_recovery(thread_id, schedule) {
                    eprintln!("[pending] {thread_id}: {e}");
                }
            }
        }
        taken
    }

    /// Keeps the held messages from sending themselves. Only the user turns that on again.
    pub async fn pause_pending(&self, thread_id: &str) -> Result<Thread, String> {
        let _held = self.hold_schedule(thread_id).await;
        let mut schedule = self.store.get_thread(thread_id).and_then(|t| t.auto_resume)
            .ok_or("Nothing is held there. Messages that wait for a running turn can only be withdrawn.")?;
        schedule.automatic = Some(false);
        self.save_recovery(thread_id, schedule)
    }
}
