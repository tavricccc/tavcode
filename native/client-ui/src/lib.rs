//! The GPUI interface every tavcode client shares. What it needs from the system it runs on goes
//! through [`platform`].

pub mod dynamic_ui;
pub mod icons;
pub mod platform;
mod selection_handle;
pub mod text_input;
pub mod theme;
pub mod ui;
pub mod video;

use tavcode_client_core::{
    api, connection, document, file_icons, file_ref, format, highlight, markdown, media, notice,
    offline_cache, pairing, project_paths, protocol, timeline, ui_state, voice, ws,
};
