//! What every tavcode client shares below its interface. Nothing here may depend on GPUI.

pub mod api;
pub mod connection;
#[cfg(not(any(target_os = "ios", target_arch = "wasm32")))]
pub mod daemon;
pub mod document;
pub mod file_icons;
pub mod file_ref;
pub mod format;
pub mod highlight;
pub mod markdown;
pub mod media;
pub mod notice;
pub mod offline_cache;
pub mod pairing;
pub mod protocol;
pub mod timeline;
pub mod ui_state;
pub mod voice;
pub mod ws;

pub use tavcode_protocol::project_paths;
