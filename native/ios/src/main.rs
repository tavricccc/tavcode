//! iOS entry point for tavcode.
//!
//! Launches the shared `tavcode-client-ui` (`TavcodeApp`) on iPhone and iPad.
//! When `TAVCODE_PROBE` is set (XCTest simulator harness), launches the probe
//! shell so automated UIKit/GPUI input and system feature tests run unchanged.

#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod composer;
#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod features;
#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod gpui_field;
#[cfg(target_os = "ios")]
mod ios_platform;
#[cfg(target_os = "ios")]
mod mobile_app;
#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod probe;
#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod shell;
#[cfg(all(target_os = "ios", target_abi = "sim"))]
mod theme;

#[cfg(target_os = "ios")]
fn main() {
    #[cfg(target_abi = "sim")]
    if std::env::var_os("TAVCODE_PROBE").is_some() {
        return shell::run();
    }
    mobile_app::run();
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("tavcode-ios only runs on iOS; see native/ios/README.md");
}
