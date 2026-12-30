//! Launches the shared `tavcode-client-ui` (`TavcodeApp`) on iPhone and iPad.

use gpui::{App, Window, WindowOptions, prelude::*};
use gpui_platform_ios::{StatusBarContentStyle, ios::set_status_bar_style};
use std::sync::Arc;
use std::time::Instant;
use tavcode_client_core::{
    api::ApiClient,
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

    let data_dir = IosPlatform.data_dir();
    let paired = PairedHostStore::load(&data_dir);
    let mut daemon_cfg = DaemonConfig::from_env();
    daemon_cfg.no_spawn = true;

    if let Some(active) = paired.current_host() {
        if let Some(url) = active.usable_urls(false).into_iter().next() {
            daemon_cfg.base_url = url;
        }
        if let Ok(Some(token)) = IosPlatform.load_credential(&active.environment_id) {
            daemon_cfg.auth_token = Some(token);
        } else if let Some(token) = active.token.clone() {
            daemon_cfg.auth_token = Some(token);
        }
    }

    let shared_api = ApiClient::new(daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone());

    let (boot_tx, boot_rx) = tokio::sync::oneshot::channel();
    {
        let api_bg = shared_api.clone();
        rt.spawn(async move {
            let out = api_bg.bootstrap(None).await.map_err(|e| e.to_string());
            let _ = boot_tx.send(out);
        });
    }
    let mut boot_rx_slot = Some(boot_rx);

    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .run(move |cx: &mut App| {
            let _ = cx
                .text_system()
                .add_fonts(tavcode_client_ui::theme::embedded_fonts());
            register_input_keybindings(cx);
            register_app_keybindings(cx);

            let rt_clone = rt.clone();
            let cfg_clone = daemon_cfg.clone();
            let api_clone = shared_api.clone();
            let boot_rx_owned = boot_rx_slot.take();

            cx.open_window(WindowOptions::default(), move |window, cx| {
                sync_status_bar(window);
                cx.new(|cx| {
                    TavcodeApp::new(
                        window,
                        cx,
                        rt_clone,
                        cfg_clone,
                        api_clone,
                        false,
                        boot_started_at,
                        t_rt_ms,
                        boot_rx_owned,
                    )
                })
            })
            .expect("iOS provides one window");
            cx.activate(true);
        });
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
