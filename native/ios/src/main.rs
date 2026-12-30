//! iOS entry point for tavcode.
//!
//! Launches the shared `tavcode-client-ui` (`TavcodeApp`) on iPhone and iPad.
//! When `TAVCODE_PROBE` is set (XCTest simulator harness), launches the probe
//! shell so automated UIKit/GPUI input and system feature tests run unchanged.

#[cfg(target_os = "ios")]
mod composer;
#[cfg(target_os = "ios")]
mod features;
#[cfg(target_os = "ios")]
mod gpui_field;
#[cfg(target_os = "ios")]
mod ios_platform;
#[cfg(target_os = "ios")]
mod mobile_app;
#[cfg(target_os = "ios")]
mod probe;
#[cfg(target_os = "ios")]
mod shell;
#[cfg(target_os = "ios")]
mod theme;

#[cfg(target_os = "ios")]
fn main() {
    if std::env::var_os("TAVCODE_PROBE").is_some() {
        shell::run();
    } else {
        mobile_app::run();
    }
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("tavcode-ios only runs on iOS; see native/ios/README.md");
}
