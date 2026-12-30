//! Windows notifications for conversations that finish or need an answer.

pub fn show(title: &str, body: &str, on_click: Box<dyn Fn() + Send>) -> anyhow::Result<()> {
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
