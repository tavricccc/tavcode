use super::*;

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub text: String,
    pub is_error: bool,
    pub created: Instant,
    /// Set while it tells about something that still runs, so it does not time out.
    pub running: Option<RunningTask>,
}

impl ToastMessage {
    /// Stays the same while the text of a running one changes, so it slides in only once.
    pub(super) fn key(&self) -> String {
        self.running.as_ref().map_or_else(|| self.text.clone(), |running| format!("running-{}", running.id))
    }
}

/// Above every menu, dialog and sheet.
pub(super) const TOAST_PRIORITY: usize = 90;
pub(super) const TOAST_LIFETIME: Duration = Duration::from_secs(4);

impl TavcodeApp {
    pub(super) fn notify_status(&mut self, thread: &Thread, reply: Option<String>, cx: &mut Context<Self>) {
        let previous = self.threads.iter().find(|t| t.id == thread.id).map(|t| t.status);
        let Some(body) = crate::notice::notice(previous, thread, &self.settings, reply) else { return };
        // A question also makes the conversation wait, which its own notification already said.
        if thread.status == ThreadStatus::NeedsApproval
            && self.asked.values().any(|(id, at)| *id == thread.id && at.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.show_notice(thread, &body, cx);
    }

    /// Says once that an agent asked a question.
    pub(super) fn notify_question(&mut self, thread_id: &str, request_id: &str, cx: &mut Context<Self>) {
        let now = Instant::now();
        let asked = self.asked.insert(request_id.to_owned(), (thread_id.to_owned(), now));
        if asked.is_some() || !self.settings.notifications_enabled {
            return;
        }
        if let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() {
            self.show_notice(&thread, "有問題等你回答", cx);
        }
    }

    fn show_notice(&self, thread: &Thread, body: &str, cx: &mut Context<Self>) {
        if cx.active_window().is_some() {
            if self.thread_in_sight() && self.active_thread_id.as_ref() == Some(&thread.id) {
                // The reply on screen ended, or asks for something.
                let done = thread.status == ThreadStatus::Idle;
                crate::platform::feel(if done { crate::platform::Haptic::Success } else { crate::platform::Haptic::Warning });
            }
            return;
        }
        let local = self.primary_environment.as_ref().is_none_or(|env| env.id == thread.environment_id);
        let device = self.peers.iter().find(|p| !local && p.id == thread.environment_id);
        let title = match device {
            Some(device) => format!("{} · {}", thread.title, device.name),
            None => thread.title.clone(),
        };
        let (tx, id) = (self.ui_tx.clone(), thread.id.clone());
        let open = move || drop(tx.send(UiSignal::OpenThread(id.clone())));
        if let Err(e) = platform().notify(&title, body, Box::new(open)) {
            eprintln!("could not show a notification: {e}");
        }
    }

    pub(crate) fn toast(&mut self, text: impl Into<String>, is_error: bool) {
        if is_error {
            crate::platform::feel(crate::platform::Haptic::Error);
        }
        self.toasts.push(ToastMessage {
            text: text.into(),
            is_error,
            created: Instant::now(),
            running: None,
        });
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(TOAST_LIFETIME).await;
            let _ = tx.send(UiSignal::Tick);
        });
    }

    pub(super) fn show_main_window(&self, cx: &mut App) {
        let _ = self.window.update(cx, |_, window, _| platform().show_window(window));
    }

    pub(super) fn quit(&mut self, cx: &mut Context<Self>) {
        self.save_ui_state(cx);
        let _ = self.window.update(cx, |_, window, _| platform().remember_window(window));
        self.tray = None;
        if let Some(tx) = &self.ws_tx {
            let _ = tx.send(WsCommand::Shutdown);
        }
        cx.quit();
    }

    /// Closing the window without the tray ends everything. A background service left
    /// behind would have no window and no icon to stop it with.
    pub(super) fn close_app(&mut self, cx: &mut Context<Self>) {
        if self.daemon_cfg.no_spawn || !self.daemon_cfg.is_local_loopback() || self.daemon_error.is_some() {
            // Someone else runs that service, or there is none to stop.
            self.quit(cx);
            return;
        }
        let local = self.primary_environment.as_ref().map(|env| env.id.as_str());
        let busy = self.threads.iter()
            .filter(|t| t.parent_thread_id.is_none() && Some(t.environment_id.as_str()) == local)
            .filter(|t| matches!(t.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval))
            .count();
        if busy == 0 {
            self.handle_tray(TrayAction::QuitAndStopDaemon, cx);
            return;
        }
        self.modal_state.confirm = Some(modals::settings::PendingConfirm {
            message: format!("還有 {busy} 個對話在執行，關閉後會停止"),
            confirm_label: "關閉".to_string(),
            action: modals::settings::ConfirmActionKind::QuitApp,
        });
        cx.notify();
    }

    pub(crate) fn handle_tray(&mut self, action: TrayAction, cx: &mut Context<Self>) {
        match action {
            TrayAction::ShowWindow => self.show_main_window(cx),
            TrayAction::OpenInBrowser => {
                if let Err(e) = open_web_url(&self.daemon_cfg.base_url) {
                    self.show_main_window(cx);
                    self.toast(e.to_string(), true);
                }
            }
            TrayAction::ToggleAutoStart => {
                self.auto_start_enabled = platform().set_auto_start(!self.auto_start_enabled);
                if let Some(tray) = &self.tray {
                    tray.set_auto_start(self.auto_start_enabled);
                }
            }
            TrayAction::QuitUiOnly => self.quit(cx),
            TrayAction::QuitAndStopDaemon => {
                if self.quitting {
                    return;
                }
                self.quitting = true;
                // Hide at once, but leave only after the daemon confirms it has stopped.
                let _ = self.window.update(cx, |_, window, _| {
                    platform().remember_window(window);
                    platform().hide_window(window);
                });
                let api = self.api.clone();
                let cfg = self.daemon_cfg.clone();
                let ui_tx = self.ui_tx.clone();
                self.rt.spawn(async move {
                    let result = platform().stop_daemon(api, cfg).await.map_err(|e| e.to_string());
                    let _ = ui_tx.send(UiSignal::DaemonStopped(result));
                });
            }
        }
    }
}
