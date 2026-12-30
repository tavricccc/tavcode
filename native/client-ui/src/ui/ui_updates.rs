use super::{TavcodeApp, ThemeTokens, WsConnectionState};
use std::time::{Duration, Instant};
use tavcode_ui_bundle::UiSource;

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
        let snapshot = self.dynamic_ui.snapshot();
        let colors = &snapshot.tokens.colors;
        let name = colors.schemes.iter().find(|scheme| &*scheme.id == id).map(|s| s.name.as_ref());
        ThemeTokens::from_bundle_palette(id, dark, colors.palette(id, dark), name)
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
        if !manual && self.ui_check.last.is_some_and(|t| t.elapsed() < Duration::from_secs(900)) {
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
