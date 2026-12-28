pub mod api;
pub mod daemon;
pub mod file_ref;
pub mod protocol;
pub mod system;
pub mod timeline;
pub mod ws;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
