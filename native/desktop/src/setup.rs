#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! The installer. Started by hand, by tavcode's own update (`--native-update`) or by the updater of
//! the old Electron version (`--updated /S --force-run`).

use anyhow::{Result, bail};
use std::{borrow::Cow, path::Path, time::Duration};
use tavcode_desktop::{
    APP_VERSION,
    installer::{Archive, Job, Preview, Progress, install, pack, show},
};

/// Only the characters the window uses; see scripts/build_setup_fonts.py.
fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/setup/SweiInter-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/setup/SweiInter-500.ttf")),
        Cow::Borrowed(include_bytes!("../assets/setup/SweiInter-600.ttf")),
    ]
}

/// Electron updates without a window, so a failure has to speak up by itself.
fn ask_retry(message: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDRETRY, MB_ICONEXCLAMATION, MB_RETRYCANCEL, MB_SETFOREGROUND, MessageBoxW,
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let flags = MB_RETRYCANCEL | MB_ICONEXCLAMATION | MB_SETFOREGROUND;
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(message).as_ptr(), wide("tavcode").as_ptr(), flags) == IDRETRY }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |arg: &str| args.iter().any(|a| a.eq_ignore_ascii_case(arg));
    let source = std::env::current_exe()?;
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--pack", bundle, out] => return pack(&source, Path::new(bundle), APP_VERSION, Path::new(out)),
        ["--verify"] => return Archive::open(&source)?.verify(),
        ["--preview", state] => {
            let preview = match state {
                "ready" => Preview::Ready,
                "working" => Preview::Working,
                "waiting" => Preview::Waiting,
                "failed" => Preview::Failed,
                "uninstall" => return show(Job::Uninstall, fonts(), Some(Preview::Ready)),
                _ => bail!("unknown state: {state}"),
            };
            return show(Job::Install { source, now: false }, fonts(), Some(preview));
        }
        _ => {}
    }
    if has("/S") {
        let progress: &Progress = Box::leak(Box::default());
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(15 * 60));
            progress.cancel();
        });
        loop {
            match install(&source, has("--force-run"), progress) {
                Ok(true) => return Ok(()),
                Ok(false) => bail!("tavcode stayed busy for too long"),
                Err(err) if has("--updated") && ask_retry(&err.to_string()) => {}
                Err(err) => return Err(err),
            }
        }
    }
    show(Job::Install { source, now: has("--native-update") }, fonts(), None)
}
