//! Inline PDF preview bridge for the Files pane, delegating rendering to the native
//! `opencode-feature-pdf` surface (`crate::surfaces::pdf`) without depending on the embedded
//! Chromium browser engine.

pub(crate) use crate::surfaces::pdf::{
    PDF_PREVIEWS, close_all, close_preview, doc_version_stamp, forget_session, has_pending_work,
    poll, sync_preview, view,
};

use crate::App;

/// Native PDF previews do not own embedded Chromium tabs, so browser-cadence and
/// browser-hibernation checks always observe no browser-backed PDF tabs.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_empty(_app: &App) -> bool {
    true
}

/// Native PDF previews never allocate browser tab IDs.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_pdf_tab(_app: &App, _tab_id: u64) -> bool {
    false
}

/// Native PDF previews never own browser-pane tabs.
#[cfg(not(target_arch = "wasm32"))]
pub fn active_visible_tab_ids(_app: &App) -> Vec<u64> {
    Vec::new()
}

/// Native PDF previews never receive browser-engine tab close callbacks.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_engine_tab_closed(_app: &mut App, _tab_id: u64) -> bool {
    false
}

/// Native PDF previews are read-only bitmaps and do not consume IME composition input.
pub fn on_ime(_app: &mut App, _ime: &rune::Ime) -> bool {
    false
}
