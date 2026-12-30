//! Launches the shared `tavcode-client-ui` (`TavcodeApp`) on iPhone and iPad.

use gpui::{App, TaskExt, Window, WindowOptions, prelude::*};
use gpui_platform_ios::{StatusBarContentStyle, ios::set_status_bar_style};
use std::sync::Arc;
use std::time::Instant;
use tavcode_client_core::{
    api::{ApiClient, origin_of},
    connection::DaemonConfig,
    pairing::PairedHostStore,
};
use tavcode_client_ui::{
    icons::TavcodeAssets,
    platform::{self, Platform as _},
    text_input::register_input_keybindings,
    ui::{TavcodeApp, register_app_keybindings},
};
use tavcode_ios_system::files;

use crate::ios_platform::IosPlatform;

pub fn run() {
    let boot_started_at = Instant::now();
    if let Err(error) = files::clear_temporary() {
        eprintln!("could not clear temporary files: {error}");
    }

    platform::install(IosPlatform);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime on iOS"),
    );
    let t_rt_ms = boot_started_at.elapsed().as_secs_f64() * 1000.0;

    let paired = PairedHostStore::load(&IosPlatform.data_dir());
    let daemon_cfg = saved_connection(&paired).unwrap_or_else(DaemonConfig::unpaired);
    let shared_api = ApiClient::new(daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone());

    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .run(move |cx: &mut App| {
            if let Err(error) = cx.text_system().add_fonts(tavcode_client_ui::theme::embedded_fonts()) {
                eprintln!("Failed to register client fonts: {error}");
            }
            register_input_keybindings(cx);
            register_app_keybindings(cx);

            let rt_clone = rt.clone();
            let cfg_clone = daemon_cfg.clone();
            let api_clone = shared_api.clone();

            cx.open_window(WindowOptions::default(), move |window, cx| {
                sync_status_bar(window);
                cx.new(|cx: &mut gpui::Context<TavcodeApp>| {
                    cx.observe_window_appearance(window, |_, window, _| sync_status_bar(window))
                        .detach();
                    TavcodeApp::new(
                        window,
                        cx,
                        rt_clone,
                        cfg_clone,
                        api_clone,
                        false,
                        boot_started_at,
                        t_rt_ms,
                        None,
                    )
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

// A phone never runs the desktop daemon. Only use a saved remote origin with
// its own Keychain credential, even if an old host file also contains a token.
fn saved_connection(paired: &PairedHostStore) -> Option<DaemonConfig> {
    let host = paired.current_host()?;
    for url in host.usable_urls(false) {
        let Some(origin) = origin_of(&url) else { continue };
        match IosPlatform.load_credential(&origin) {
            Ok(Some(token)) if !token.trim().is_empty() => {
                return Some(DaemonConfig::remote(&url, Some(token)));
            }
            Err(error) => eprintln!("Cannot read saved credential: {error}"),
            _ => {}
        }
    }
    None
}

fn sync_status_bar(window: &Window) {
    let style = match window.appearance() {
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => {
            StatusBarContentStyle::Light
        }
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
            StatusBarContentStyle::Dark
        }
    };
    set_status_bar_style(style);
}
