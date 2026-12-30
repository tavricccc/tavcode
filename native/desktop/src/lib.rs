pub mod api;
pub mod audio;
pub mod video;
pub mod daemon;
pub mod document;
pub mod file_ref;
pub mod format;
pub mod icons;
pub mod markdown;
pub mod notify;
#[path = "../../project_paths.rs"]
mod project_paths;
pub mod protocol;
pub mod system;
pub mod text_input;
pub mod theme;
pub mod timeline;
pub mod ui;
pub mod update;
pub mod voice;
pub mod ws;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
