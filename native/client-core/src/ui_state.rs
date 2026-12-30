//! Drafts and favourites kept between runs.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// What the user left behind when the window closed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    pub favorite_models: std::collections::BTreeSet<String>,
    /// Unsent text by conversation; the new conversation page has an empty key.
    pub drafts: std::collections::BTreeMap<String, String>,
    /// Uploaded files of those drafts, under the same keys.
    pub attachments: std::collections::BTreeMap<String, DraftAttachments>,
}

/// Uploaded files exist only on the device chosen at the time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftAttachments {
    pub device: String,
    pub files: Vec<DraftFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftFile {
    pub id: u64,
    pub name: String,
    pub mime_type: String,
    pub path: String,
}

pub fn load_ui_state(data_dir: &Path) -> UiState {
    let raw = std::fs::read_to_string(data_dir.join("ui-state.json"));
    raw.ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
}

pub fn save_ui_state(data_dir: &Path, state: &UiState) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    // Written aside first, so a crash cannot leave half a file.
    let part = data_dir.join("ui-state.json.part");
    std::fs::write(&part, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(part, data_dir.join("ui-state.json"))
}
