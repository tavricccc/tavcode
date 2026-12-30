//! Launches the shared `tavcode-client-ui` (`TavcodeApp`) on iPhone and iPad.

use gpui::{App, TaskExt, Window, WindowOptions, prelude::*};
use gpui_platform_ios::{StatusBarContentStyle, ios::set_status_bar_style};
use std::sync::Arc;
use std::time::Instant;
use tavcode_client_core::{api::ApiClient, connection::DaemonConfig};
use tavcode_client_ui::{
    icons::TavcodeAssets,
    platform,
    text_input::register_input_keybindings,
    ui::{TavcodeApp, register_app_keybindings},
};
use tavcode_ios_system::{files, frame_rate};

use crate::ios_platform::{IosPlatform, watch_notifications};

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

    let daemon_cfg = DaemonConfig::unpaired();
    let shared_api = ApiClient::new(daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone());

    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .run(move |cx: &mut App| {
            if let Err(error) = cx
                .text_system()
                .add_fonts(tavcode_client_ui::theme::embedded_fonts())
            {
                eprintln!("Failed to register client fonts: {error}");
            }
            if let Err(error) = frame_rate::install() {
                eprintln!("the screen stays at 60 Hz: {error}");
            }
            watch_notifications(cx);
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
                    let mut app = TavcodeApp::new(
                        window,
                        cx,
                        rt_clone,
                        cfg_clone,
                        api_clone,
                        false,
                        boot_started_at,
                        t_rt_ms,
                        None,
                    );
                    app.resume_pairing();
                    app
                })
            })
            .detach_and_log_err(cx);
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
