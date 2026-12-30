//! Windows notifications for conversations that finish or need an answer.

use crate::protocol::{AppSettings, Thread, ThreadStatus};

/// What to say when a conversation changes status, if anything (`resolveThreadNotification`).
pub fn notice(
    previous: Option<ThreadStatus>,
    thread: &Thread,
    settings: &AppSettings,
    reply: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let previous = previous.filter(|p| settings.notifications_enabled && *p != thread.status)?;
    match thread.status {
        ThreadStatus::NeedsApproval => Some("等待核准".to_owned()),
        ThreadStatus::Error if thread.auto_resume.is_some() => Some("執行中斷，等待自動繼續".to_owned()),
        ThreadStatus::Error => Some("執行失敗".to_owned()),
        ThreadStatus::Idle
            if previous == ThreadStatus::Running
                && thread.parent_thread_id.is_none()
                && !settings.only_notify_when_needs_you =>
        {
            Some(reply().unwrap_or_else(|| "已完成".to_owned()))
        }
        _ => None,
    }
}

#[cfg(windows)]
pub fn show(title: &str, body: &str, on_click: impl Fn() + Send + 'static) -> anyhow::Result<()> {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{
        ToastNotification, ToastNotificationManager, ToastTemplateType,
    };
    use windows::core::{HSTRING, IInspectable};

    // Windows only reports clicks for notifications that are still alive.
    static SHOWN: Mutex<VecDeque<ToastNotification>> = Mutex::new(VecDeque::new());

    let xml = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (i, text) in [title, body].into_iter().enumerate() {
        let node = xml.CreateTextNode(&HSTRING::from(text))?;
        lines.Item(i as u32)?.AppendChild(&node)?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        on_click();
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(crate::system::APP_ID))?
        .Show(&toast)?;
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    shown.push_back(toast);
    if shown.len() > 20 {
        shown.pop_front();
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn show(_: &str, _: &str, _: impl Fn() + Send + 'static) -> anyhow::Result<()> {
    Ok(())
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
        assert_eq!(notice(running, &thread, &settings, reply).as_deref(), Some("好了"));
        assert_eq!(notice(None, &thread, &settings, reply), None);
        assert_eq!(notice(Some(ThreadStatus::Idle), &thread, &settings, reply), None);

        settings.only_notify_when_needs_you = true;
        assert_eq!(notice(running, &thread, &settings, reply), None);
        thread.status = ThreadStatus::NeedsApproval;
        assert_eq!(notice(running, &thread, &settings, reply).as_deref(), Some("等待核准"));
        settings.notifications_enabled = false;
        assert_eq!(notice(running, &thread, &settings, reply), None);
    }
}
