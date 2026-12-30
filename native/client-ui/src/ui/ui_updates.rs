use super::{TavcodeApp, ThemeTokens, WsConnectionState};
use std::time::{Duration, Instant};
use tavcode_ui_bundle::UiSource;

/// How often a client that stays connected looks for a newer interface.
const CHECK_EVERY: Duration = Duration::from_secs(900);
/// A new connection often means the computer was just updated, so it is asked much sooner.
/// Still not at once every time: a weak signal can reconnect again and again.
const CHECK_AFTER_RECONNECT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum UiCheckReason {
    Timer,
    Connected,
    Manual,
}

#[derive(Default)]
pub(super) struct UiCheck {
    pub busy: bool,
    pub message: String,
    last: Option<Instant>,
}

impl UiCheck {
    pub fn finish(&mut self, result: Result<String, String>) {
        self.busy = false;
        self.message = result.unwrap_or_else(|e| e);
    }
}

impl TavcodeApp {
    pub(super) fn bundle_theme(&self, id: &str, dark: bool) -> ThemeTokens {
        ThemeTokens::from_bundle(self.dynamic_ui.snapshot(), self.size_class, id, dark)
    }

    pub(super) fn check_ui_update(&mut self, reason: UiCheckReason) {
        if self.ui_check.busy || self.dynamic_ui.source() == UiSource::Dev {
            return;
        }
        if self.ws_state != WsConnectionState::Connected {
            if reason == UiCheckReason::Manual {
                self.ui_check.message = "請先連線至電腦".into();
            }
            return;
        }
        let wait = match reason {
            UiCheckReason::Timer => CHECK_EVERY,
            UiCheckReason::Connected => CHECK_AFTER_RECONNECT,
            UiCheckReason::Manual => Duration::ZERO,
        };
        if self.ui_check.last.is_some_and(|t| t.elapsed() < wait) {
            return;
        }
        self.ui_check.last = Some(Instant::now());
        if tavcode_ui_bundle::release_keys().is_empty() {
            self.ui_check.message = "此版本尚未設定介面簽章公鑰".into();
            return;
        }
        self.ui_check.busy = true;
        self.ui_check.message = "檢查中…".into();
        let ui = self.dynamic_ui.clone();
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let handle = self.rt.handle().clone();
        // The bundle store also does synchronous disk I/O and snapshot compilation.
        self.rt.spawn_blocking(move || {
            let result = handle.block_on(ui.update_from_host(api));
            let _ = tx.send(super::UiSignal::UiCheckFinished(result));
        });
    }

    pub(super) fn rollback_ui(&mut self) {
        if !self.ui_check.busy && self.dynamic_ui.source() == UiSource::Installed {
            self.ui_check.message = match self.dynamic_ui.runtime().roll_back() {
                Ok(()) => "已退回上一版".into(),
                Err(e) => e.to_string(),
            };
        }
    }
}
