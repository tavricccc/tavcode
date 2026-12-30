//! iOS shell for tavcode. The screens here exercise each system feature until
//! the shared chat interface replaces them.

#[cfg(target_os = "ios")]
mod composer;
#[cfg(target_os = "ios")]
mod features;
#[cfg(target_os = "ios")]
mod gpui_field;
#[cfg(target_os = "ios")]
mod probe;
#[cfg(target_os = "ios")]
mod shell;
#[cfg(target_os = "ios")]
mod theme;

#[cfg(target_os = "ios")]
fn main() {
    shell::run();
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("tavcode-ios only runs on iOS; see native/ios/README.md");
}
