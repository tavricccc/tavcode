//! iOS system features behind plain Rust APIs.
//!
//! Rules shared by every module:
//!
//! - Call everything from the main thread. Anything touching UIKit returns
//!   [`Error::NotMainThread`] otherwise.
//! - Futures are not `Send`. Run them on the main-thread executor
//!   (`cx.spawn` in GPUI). Dropping one dismisses the screen it presented.
//! - A user cancelling is a normal result (`None`, `false`, or an empty list),
//!   never an error.
//! - Files cross this boundary as paths, so callers can stream them.
#![cfg(target_os = "ios")]

pub mod audio;
pub mod edit_menu;
mod error;
pub mod files;
pub mod frame_rate;
pub mod haptics;
pub mod keyboard;
pub mod keychain;
pub mod lifecycle;
pub mod network;
pub mod notifications;
mod observer;
pub mod pasteboard;
pub mod permissions;
pub mod picker;
mod presentation;
pub mod qr;
pub mod share;
pub mod text_view;
pub mod url;
pub mod viewer;

pub use error::{Error, Result};
pub use observer::Observation;

/// Read on the main thread, including after the app returns from Settings.
pub fn reduce_motion() -> bool {
    objc2_ui_kit::UIAccessibilityIsReduceMotionEnabled()
}
