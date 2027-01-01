#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, point, size,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tavcode_client_core::{api::ApiClient, connection::DaemonConfig};
use tavcode_client_ui::icons::TavcodeAssets;
use tavcode_client_ui::platform::{self, Platform as _};
use tavcode_client_ui::text_input::register_input_keybindings;
use tavcode_client_ui::ui::{TavcodeApp, UiSignal, register_app_keybindings};
use tavcode_desktop::platform::DesktopPlatform;
use tavcode_desktop::system::{
    SingleInstanceGuard, WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH, desktop_data_dir,
    load_window_state, set_app_user_model_id,
};

#[cfg(windows)]
fn uninstall(silent: bool) {
    use tavcode_desktop::installer::{Job, Progress, remove_self, show, uninstall};
    let result = if silent {
        uninstall(&Progress::default()).and_then(|_| remove_self())
    } else {
        show(Job::Uninstall, tavcode_client_ui::theme::embedded_fonts(), None)
    };
    if let Err(err) = result {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn main() {
    let boot_started_at = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.iter().any(|a| a == "--uninstall") {
        uninstall(args.iter().any(|a| a.eq_ignore_ascii_case("/S")));
        return;
    }
    // Installers up to 0.5.8 (NSIS) run the program in the uninstall entry, then copy their own
    // files over these. There is nothing to do for it.
    if args.iter().any(|a| a.starts_with("_?=")) {
        return;
    }
    let start_in_background = args.iter().any(|a| a == "--background");

    // Enforce single-instance unless TAVCODE_ISOLATED=1
    let single_instance = match SingleInstanceGuard::acquire(!start_in_background) {
        Some(g) => g,
        None => return,
    };

    set_app_user_model_id();
    platform::install(DesktopPlatform);

    // Lean Tokio runtime (2 workers avoids spawning 16-32 OS threads at startup)
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime"),
    );
    let t_rt_ms = boot_started_at.elapsed().as_secs_f64() * 1000.0;
    let daemon_cfg = DaemonConfig::from_env();
    let shared_api = ApiClient::new(daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone());

    // If launched with --background, ensure native daemon is running
    if start_in_background {
        rt.block_on(DesktopPlatform.ensure_daemon(shared_api.clone(), daemon_cfg.clone()));
    }

    // Prefetch bootstrap in parallel with GPUI / D3D11 window initialization!
    let (boot_tx, boot_rx) = tokio::sync::oneshot::channel();
    {
        let api_bg = shared_api.clone();
        let cfg_bg = daemon_cfg.clone();
        rt.spawn(async move {
            let res = DesktopPlatform.ensure_daemon(api_bg.clone(), cfg_bg).await;
            let out = if res.started || res.already_running {
                api_bg.bootstrap(None).await.map_err(|e| e.to_string())
            } else {
                Err(res
                    .error
                    .unwrap_or_else(|| "無法連上背景服務".to_string()))
            };
            let _ = boot_tx.send(out);
        });
    }
    let mut boot_rx_slot = Some(boot_rx);

    let data_dir = desktop_data_dir();
    let win_state = load_window_state(&data_dir);
    let disable_tray = std::env::var("TAVCODE_NO_TRAY").ok().as_deref() == Some("1")
        || std::env::var("TAVCODE_ISOLATED").ok().as_deref() == Some("1");
    let quit_mode = if std::env::var("TAVCODE_QUIT_ON_CLOSE").ok().as_deref() == Some("1")
        || disable_tray
    {
        QuitMode::LastWindowClosed
    } else {
        QuitMode::Explicit
    };

    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .with_quit_mode(quit_mode)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(tavcode_client_ui::theme::embedded_fonts())
                .expect("Failed to load the bundled fonts");
            register_input_keybindings(cx);
            register_app_keybindings(cx);

            // Reopen where the window was, unless that screen is gone.
            let win_size = size(px(win_state.width), px(win_state.height));
            let bounds = win_state
                .x
                .zip(win_state.y)
                .map(|(x, y)| Bounds::new(point(px(x), px(y)), win_size))
                .filter(|b| {
                    let title_bar = Bounds::new(b.origin, size(b.size.width, px(40.0)));
                    cx.displays().iter().any(|d| {
                        let seen = d.bounds().intersect(&title_bar);
                        seen.size.width > px(100.0) && seen.size.height > px(20.0)
                    })
                })
                .unwrap_or_else(|| Bounds::centered(None, win_size, cx));

            let rt_clone = rt.clone();
            let cfg_clone = daemon_cfg.clone();
            let api_clone = shared_api.clone();
            let boot_rx_owned = boot_rx_slot.take();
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
                    show: !start_in_background,
                    window_min_size: Some(size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT))),
                    app_id: Some("dev.tav.tavcode".into()),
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
                    let app = cx.new(|cx| {
                        TavcodeApp::new(
                            window,
                            cx,
                            rt_clone,
                            cfg_clone,
                            api_clone,
                            !disable_tray,
                            boot_started_at,
                            t_rt_ms,
                            boot_rx_owned,
                        )
                    });
                    let tx = app.read(cx).ui_tx.clone();
                    single_instance.watch(move |action| {
                        let _ = tx.send(UiSignal::Tray(action));
                    });
                    // Hold the lock for as long as the app runs.
                    std::mem::forget(single_instance);
                    app
                },
            )
            .detach();

            cx.activate(true);
        });
}
