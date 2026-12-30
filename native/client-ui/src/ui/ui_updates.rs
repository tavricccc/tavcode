use super::{TavcodeApp, ThemeTokens, WsConnectionState};
use std::time::{Duration, Instant};
use tavcode_ui_bundle::UiSource;

/// How often a client that stays connected looks for a newer interface.
const CHECK_EVERY: Duration = Duration::from_secs(900);
/// A new connection often means the computer was just updated, so it is asked much sooner.
/// Still not at once every time: a weak signal can reconnect again and again.
const CHECK_AFTER_RECONNECT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct UiCheck {
    pub busy: bool,
    pub message: String,
    last: Option<Instant>,
    /// Connected again since the last check.
    pub reconnected: bool,
}

impl UiCheck {
    fn is_due(&self) -> bool {
        let wait = if self.reconnected { CHECK_AFTER_RECONNECT } else { CHECK_EVERY };
        self.last.is_none_or(|at| at.elapsed() >= wait)
    }

    pub fn finish(&mut self, result: Result<String, String>) {
        self.busy = false;
        self.message = result.unwrap_or_else(|e| e);
    }
}

impl TavcodeApp {
    pub(super) fn bundle_theme(&self, id: &str, dark: bool) -> ThemeTokens {
        ThemeTokens::from_bundle(self.dynamic_ui.snapshot(), self.size_class, id, dark)
    }

    pub(super) fn check_ui_update(&mut self, manual: bool) {
        if self.ui_check.busy || self.dynamic_ui.source() == UiSource::Dev {
            return;
        }
        if self.ws_state != WsConnectionState::Connected {
            if manual {
                self.ui_check.message = "請先連線至電腦".into();
            }
            return;
        }
        if !manual && !self.ui_check.is_due() {
            return;
        }
        self.ui_check.last = Some(Instant::now());
        self.ui_check.reconnected = false;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reconnection_is_checked_soon_but_never_forgotten() {
        let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds));
        let due = |last, reconnected| UiCheck { last, reconnected, ..Default::default() }.is_due();
        assert!(due(None, false));
        assert!(!due(ago(5), true));
        assert!(due(ago(30), true));
        assert!(!due(ago(30), false));
    }
}
