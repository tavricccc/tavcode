#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tavcode_desktop::api::ApiClient;
use tavcode_desktop::daemon::{DaemonConfig, ensure_daemon_started, write_pid_file};
use tavcode_desktop::icons::TavcodeAssets;
use tavcode_desktop::system::{
    SingleInstanceGuard, TrayController, desktop_data_dir, load_window_state,
};
use tavcode_desktop::text_input::register_input_keybindings;
use tavcode_desktop::ui::{TavcodeApp, register_app_keybindings};

fn main() {
    let boot_started_at = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let start_in_background = args.iter().any(|a| a == "--background");

    // Enforce single-instance unless TAVCODE_ISOLATED=1
    let _single_instance = match SingleInstanceGuard::acquire() {
        Some(g) => g,
        None => return,
    };

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime"),
    );
    let daemon_cfg = DaemonConfig::from_env();

    // If launched with --background, ensure native daemon is running and exit cleanly or stay in tray
    if start_in_background {
        let api = ApiClient::new(daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone());
        let res = rt.block_on(ensure_daemon_started(
            &api,
            &daemon_cfg,
            Duration::from_secs(12),
        ));
        if let Some(pid) = res.pid {
            write_pid_file(&desktop_data_dir(), pid);
        }
    }

    let data_dir = desktop_data_dir();
    let win_state = load_window_state(&data_dir);
    let disable_tray = std::env::var("TAVCODE_NO_TRAY").ok().as_deref() == Some("1")
        || std::env::var("TAVCODE_ISOLATED").ok().as_deref() == Some("1");
    let tray = if disable_tray {
        None
    } else {
        TrayController::new(&daemon_cfg.base_url).ok()
    };

    let quit_mode = if std::env::var("TAVCODE_QUIT_ON_CLOSE").ok().as_deref() == Some("1")
        || disable_tray
    {
        QuitMode::LastWindowClosed
    } else {
        QuitMode::Explicit
    };

    let mut tray_slot = Some(tray);
    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .with_quit_mode(quit_mode)
        .run(move |cx: &mut App| {
            register_input_keybindings(cx);
            register_app_keybindings(cx);

            let bounds = Bounds::centered(
                None,
                size(px(win_state.width), px(win_state.height)),
                cx,
            );

            let rt_clone = rt.clone();
            let cfg_clone = daemon_cfg.clone();
            let tray_owned = tray_slot.take().flatten();
            let auto_exit_ms = std::env::var("TAVCODE_AUTO_EXIT_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok());

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(if win_state.is_maximized {
                        WindowBounds::Maximized(bounds)
                    } else {
                        WindowBounds::Windowed(bounds)
                    }),
                    titlebar: Some(TitlebarOptions {
                        title: Some("tavcode".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    if let Some(ms) = auto_exit_ms {
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(Duration::from_millis(ms)).await;
                            let _ = cx.update(|cx| cx.quit());
                        })
                        .detach();
                    }
                    cx.new(|cx| {
                        TavcodeApp::new(window, cx, rt_clone, cfg_clone, tray_owned, boot_started_at)
                    })
                },
            )
            .detach();

            cx.activate(true);
        });
}
