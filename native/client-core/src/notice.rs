//! What a notification says about a conversation.

use crate::protocol::{AppSettings, Thread, ThreadStatus};

/// What to say when a conversation changes status, if anything (`resolveThreadNotification`).
pub fn notice(
    previous: Option<ThreadStatus>,
    thread: &Thread,
    settings: &AppSettings,
    reply: Option<String>,
) -> Option<String> {
    let previous = previous.filter(|p| settings.notifications_enabled && *p != thread.status)?;
    match thread.status {
        ThreadStatus::NeedsApproval => Some(if thread.asks { "有問題等你回答" } else { "等待核准" }.to_owned()),
        ThreadStatus::Error if let Some(schedule) = &thread.auto_resume => {
            let goes_on = schedule.reason == "manual"
                || !schedule.resume_at.is_empty() && schedule.automatic.unwrap_or(settings.auto_resume_enabled);
            Some(if goes_on { "執行中斷，等待自動繼續" } else { "已達用量上限，工作已停下" }.to_owned())
        }
        ThreadStatus::Error => Some("執行失敗".to_owned()),
        ThreadStatus::Idle
            if previous == ThreadStatus::Running
                && thread.parent_thread_id.is_none()
                && !settings.only_notify_when_needs_you =>
        {
            Some(reply.unwrap_or_else(|| "已完成".to_owned()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_two_notification_switches() {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "environmentId": "e", "environmentName": "e", "title": "t", "cwd": "/",
            "providerInstanceId": "p", "providerInstanceName": "p", "providerDriver": "claude",
            "providerBadge": "", "model": "", "thinkingLevel": "medium", "runtimeMode": "auto",
            "status": "idle", "createdAt": "", "updatedAt": "", "lastMessageAt": ""
        }))
        .unwrap();
        let mut settings = AppSettings {
            notifications_enabled: true,
            only_notify_when_needs_you: false,
            ..AppSettings::default()
        };
        let running = Some(ThreadStatus::Running);
        let reply = || Some("好了".to_owned());
        assert_eq!(notice(running, &thread, &settings, reply()).as_deref(), Some("好了"));
        assert_eq!(notice(None, &thread, &settings, reply()), None);
        assert_eq!(notice(Some(ThreadStatus::Idle), &thread, &settings, reply()), None);

        settings.only_notify_when_needs_you = true;
        assert_eq!(notice(running, &thread, &settings, reply()), None);
        thread.status = ThreadStatus::NeedsApproval;
        assert_eq!(notice(running, &thread, &settings, reply()).as_deref(), Some("等待核准"));
        thread.status = ThreadStatus::Error;
        thread.auto_resume = serde_json::from_value(serde_json::json!({
            "resumeAt": "2030-01-01T00:00:00Z", "reason": "limit_reached", "providerInstanceId": "p"
        }))
        .unwrap();
        settings.auto_resume_enabled = true;
        assert_eq!(notice(running, &thread, &settings, None).as_deref(), Some("執行中斷，等待自動繼續"));
        settings.auto_resume_enabled = false;
        assert_eq!(notice(running, &thread, &settings, None).as_deref(), Some("已達用量上限，工作已停下"));
        settings.notifications_enabled = false;
        assert_eq!(notice(running, &thread, &settings, reply()), None);
    }
}
