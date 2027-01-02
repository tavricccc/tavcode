use super::*;

pub(super) fn snoozed(schedule: &ThreadAutoResume) -> bool {
    schedule
        .snoozed_until
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|at| at > Utc::now())
}

fn move_to(index: usize, len: usize, action: &str) -> Option<usize> {
    match action {
        "up" => index.checked_sub(1),
        "down" if index + 1 < len => Some(index + 1),
        _ => None,
    }
}

impl SessionManager {
    /// Serialize edits with dequeue. Never withdraw and resend an item to change it.
    pub async fn change_queue(
        &self,
        thread: &str,
        id: &str,
        action: &str,
        content: Option<&str>,
    ) -> Result<(), String> {
        let notify = if action == "send" {
            self.sessions.lock().await.get(thread).map(|s| s.steer_ready.clone())
        } else {
            None
        };
        let mut queues = self.queued_messages.lock();
        let gone = "訊息已開始處理或已移除";
        let Some((list, pos)) = queues.get_mut(thread).and_then(|list| {
            let pos = list.iter().position(|(key, _)| key == id)?;
            Some((list, pos))
        }) else {
            drop(queues);
            return self.edit_scheduled(thread, id, action, content);
        };
        let mut change = json!({"id":id});
        match action {
            "edit" => {
                let text = content.map(str::trim).filter(|v| !v.is_empty()).ok_or("請輸入訊息")?;
                let mut event = self.store.get_message_file_event(thread, id).ok_or(gone)?;
                event.payload["content"] = json!(text);
                if !self.store.update_event_payload(id, &event.payload) {
                    return Err("無法儲存訊息".into());
                }
                list[pos].1.content = text.to_owned();
                change["content"] = json!(text);
            }
            "send" => {
                let mut item = list.remove(pos);
                item.1.mode = Some("steer".into());
                let first = list.partition_point(|(_, input)| input.mode.as_deref() == Some("steer"));
                list.insert(first, item);
                change["mode"] = json!("steer");
            }
            _ => {
                let next = move_to(pos, list.len(), action).ok_or("無法移動這則訊息")?;
                if [pos, next].iter().any(|&i| list[i].1.mode.as_deref() == Some("steer")) {
                    return Err("即時引導會優先送出".into());
                }
                list.swap(pos, next);
            }
        }
        change["order"] = json!(list.iter().map(|(id, _)| id).collect::<Vec<_>>());
        self.emit_custom_event(thread, "queue_changed", change);
        if let Some(ready) = notify {
            ready.notify_one();
        }
        Ok(())
    }

    fn edit_scheduled(&self, thread: &str, id: &str, action: &str, content: Option<&str>) -> Result<(), String> {
        let busy = self.resuming.lock();
        if busy.contains(thread) {
            return Err("排程正在送出".into());
        }
        let gone = "訊息已開始處理或已移除";
        let mut ar = self.store.get_thread(thread).and_then(|t| t.auto_resume).ok_or(gone)?;
        let pos = ar
            .items
            .iter()
            .position(|m| m.id == id && m.attempted != Some(true))
            .ok_or(gone)?;
        if action == "edit" {
            ar.items[pos].content = content
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or("請輸入訊息")?
                .to_owned();
        } else {
            let next = move_to(pos, ar.items.len(), action)
                .filter(|&i| ar.items[i].attempted != Some(true))
                .ok_or("無法移動這則訊息")?;
            ar.items.swap(pos, next);
        }
        self.save_recovery(thread, ar).map(|_| ())
    }

    pub fn change_recovery(&self, id: &str, action: &str, version: &str) -> Result<Thread, String> {
        let busy = self.resuming.lock();
        if busy.contains(id) {
            return Err("訊息正在送出".into());
        }
        let mut ar = self
            .store
            .get_thread(id)
            .and_then(|t| t.auto_resume)
            .ok_or("排程已結束")?;
        if ar.updated_at != version || ar.reason == "manual" && !matches!(action, "pause" | "resume") {
            return Err("排程已更新，請重試".into());
        }
        match action {
            "pause" => ar.automatic = Some(false),
            "resume" => ar.automatic = Some(true),
            "snooze" if DateTime::parse_from_rfc3339(&ar.resume_at).is_ok_and(|at| at > Utc::now()) => {
                ar.snoozed_until = Some(ar.resume_at.clone())
            }
            "wake" => ar.snoozed_until = None,
            _ => return Err("無法變更排程，請確認重置時間".into()),
        }
        self.save_recovery(id, ar)
    }

    pub(super) fn save_recovery(&self, id: &str, mut ar: ThreadAutoResume) -> Result<Thread, String> {
        ar.updated_at = now_iso();
        let updated = self
            .store
            .update_thread(
                id,
                ThreadPatch {
                    auto_resume: Some(Some(ar)),
                    ..Default::default()
                },
            )
            .ok_or("無法儲存排程")?;
        self.emit_thread_upsert(updated.clone());
        Ok(updated)
    }
}

#[test]
fn queue_movement_stays_inside_the_list() {
    assert_eq!(move_to(0, 2, "up"), None);
    assert_eq!(move_to(0, 2, "down"), Some(1));
    assert_eq!(move_to(1, 2, "down"), None);
    assert_eq!(move_to(1, 2, "up"), Some(0));
}

/// A scheduled retry and subsequent user requests are distinct turns, each with its own files.
pub(super) fn scheduled_turns(
    items: Vec<AutoResumeItem>,
    interrupted: bool,
) -> Option<(SendMessageInput, Vec<SendMessageInput>)> {
    let mut turns = items
        .into_iter()
        .filter(|item| {
            !item.content.trim().is_empty() || item.attachments.as_ref().is_some_and(|files| !files.is_empty())
        })
        .map(|item| SendMessageInput {
            content: item.content,
            attachments: item.attachments,
            expected_selection: None,
            model: None,
            thinking_level: None,
            runtime_mode: None,
            provider_instance_id: None,
            mode: Some("queue".into()),
        });
    let mut first = turns.next().or_else(|| {
        interrupted.then(|| SendMessageInput {
            content: "請繼續未完成的工作".to_owned(),
            attachments: None,
            expected_selection: None,
            model: None,
            thinking_level: None,
            runtime_mode: None,
            provider_instance_id: None,
            mode: None,
        })
    })?;
    first.mode = None;
    Some((first, turns.collect()))
}

#[test]
fn recovery_keeps_requests_separate() {
    let items = ["first", "second", "third"].map(|s| schedules::resume_item(s.into(), None, "now"));
    let (first, rest) = scheduled_turns(items.into(), true).unwrap();
    assert_eq!(first.content, "first");
    assert_eq!(
        rest.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
        ["second", "third"]
    );
    assert!(rest.iter().all(|m| m.mode.as_deref() == Some("queue")));
    assert!(scheduled_turns(vec![], false).is_none());
}

#[test]
fn snooze_ends_at_the_deadline() {
    let mut ar: ThreadAutoResume = serde_json::from_value(json!({
        "resumeAt":"2030-01-01T00:00:00Z", "reason":"limit_reached", "providerInstanceId":"test",
        "items":[], "createdAt":"", "updatedAt":""
    }))
    .unwrap();
    assert!(!snoozed(&ar));
    assert_eq!(ar.automatic, None);
    ar.snoozed_until = Some((Utc::now() + Duration::hours(1)).to_rfc3339());
    assert!(snoozed(&ar));
    ar.snoozed_until = Some((Utc::now() - Duration::hours(1)).to_rfc3339());
    assert!(!snoozed(&ar));
}
