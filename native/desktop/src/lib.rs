//! What only the Windows desktop app needs around the shared interface.

#[cfg(windows)]
mod audio;
pub mod daemon;
#[cfg(windows)]
pub mod installer;
#[cfg(windows)]
mod notify;
#[cfg(windows)]
mod pdf;
pub mod platform;
pub mod system;
pub mod update;
#[cfg(windows)]
mod video;
#[cfg(windows)]
mod voice;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
