//! Connects the shared interface to the desktop.

use crate::{APP_VERSION, daemon, system, update};
use anyhow::{Result, anyhow};
use gpui::Window;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tavcode_client_core::api::{ApiClient, origin_of};
use tavcode_client_core::connection::{DaemonConfig, DaemonStartResult};
use tavcode_client_ui::platform::{Feature, Platform, Reply, Tray, TrayAction, UpdateCheck, ready};
#[cfg(windows)]
use tavcode_client_ui::platform::{MediaPlayer, Recorder, VideoFile, VideoPlayer};

const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(12);

pub struct DesktopPlatform;

// The dialogs block until they close, so their answers are always ready.
impl Platform for DesktopPlatform {
    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::LocalFiles | Feature::Tray | Feature::Update => true,
            Feature::WindowControls
            | Feature::AutoStart
            | Feature::Notifications
            | Feature::Recording
            | Feature::AudioPreview
            | Feature::VideoPreview
            | Feature::PdfPreview => cfg!(windows),
        }
    }

    fn app_version(&self) -> &'static str {
        APP_VERSION
    }

    fn data_dir(&self) -> PathBuf {
        system::desktop_data_dir()
    }

    fn open_url(&self, url: &str) -> Result<()> {
        system::open_in_browser(url).map_err(|e| anyhow!("無法開啟連結：{e}"))
    }

    fn open_html(&self, file: &Path) -> Result<()> {
        system::open_in_browser(file)
    }

    fn open_file(&self, path: &str) -> Result<()> {
        system::open_local_file_with_os(path)
    }

    fn open_folder(&self, path: &str) -> Result<()> {
        system::open_local_folder_in_explorer(path)
    }

    fn reveal_file(&self, path: &str) -> Result<()> {
        system::reveal_local_file_in_explorer(path)
    }

    fn open_in_editor(&self, path: &str, editor: &str) -> Result<()> {
        system::open_local_in_editor(path, editor)
    }

    fn pick_files(&self) -> Reply<Vec<PathBuf>> {
        ready(system::pick_attachment_files())
    }

    fn pick_file(&self, kind: &str, extensions: &[&str]) -> Reply<Option<PathBuf>> {
        ready(system::pick_file(kind, extensions))
    }

    fn pick_folder(&self) -> Reply<Option<String>> {
        ready(system::pick_directory())
    }

    fn save_file(&self, suggested_name: &str, bytes: Vec<u8>) -> Reply<Result<Option<PathBuf>>> {
        ready(system::save_remote_download(suggested_name, &bytes))
    }

    #[cfg(windows)]
    fn notify(&self, title: &str, body: &str, on_click: Box<dyn Fn() + Send>) -> Result<()> {
        crate::notify::show(title, body, on_click)
    }

    #[cfg(windows)]
    fn start_recording(&self, limit: Option<u64>) -> Result<Box<dyn Recorder>> {
        let recorder = crate::voice::NativeVoiceRecorder::start(&self.data_dir().join("voice-tmp"), limit)?;
        Ok(Box::new(recorder))
    }

    #[cfg(windows)]
    fn open_audio(&self, bytes: &[u8], mime: &str) -> Result<Box<dyn MediaPlayer>, String> {
        Ok(Box::new(crate::audio::AudioPlayer::open(bytes, mime)?))
    }

    #[cfg(windows)]
    fn open_video(&self, file: VideoFile, mime: &str) -> Result<Box<dyn VideoPlayer>, String> {
        Ok(Box::new(crate::video::VideoPlayer::open(file, mime)?))
    }

    #[cfg(windows)]
    fn pdf_page(&self, bytes: &[u8], page: u32) -> Result<(Vec<u8>, u32), String> {
        crate::pdf::pdf_page(bytes, page)
    }

    /// The desktop is handed its token by the environment and keeps none itself.
    fn load_credential(&self, origin: &str) -> Result<Option<String>> {
        let config = DaemonConfig::from_env();
        Ok(config.auth_token.filter(|_| origin_of(&config.base_url).as_deref() == Some(origin)))
    }

    fn ensure_daemon(&self, api: ApiClient, config: DaemonConfig) -> Reply<DaemonStartResult> {
        Box::pin(async move {
            let result = daemon::ensure_daemon_started(&api, &config, DAEMON_START_TIMEOUT).await;
            if let Some(pid) = result.pid {
                daemon::write_pid_file(&system::desktop_data_dir(), pid);
            }
            result
        })
    }

    fn stop_daemon(&self, api: ApiClient, config: DaemonConfig) -> Reply<Result<()>> {
        Box::pin(async move { daemon::stop_local_daemon(&api, &config, false).await })
    }

    fn check_update(&self) -> Reply<UpdateCheck> {
        let feed = std::env::var("TAVCODE_UPDATE_FEED_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| update::FEED.into());
        Box::pin(async move {
            let result = system::check_native_release_feed(&feed, APP_VERSION).await;
            UpdateCheck { stage: result.stage, next_version: result.next_version, message: result.message }
        })
    }

    fn install_update(&self, version: String) -> Reply<Result<()>> {
        Box::pin(async move { update::download_and_launch(&version).await })
    }

    fn remember_window(&self, window: &Window) {
        let bounds = window.window_bounds().get_bounds();
        system::save_window_state(
            &system::desktop_data_dir(),
            &system::WindowState {
                x: Some(f32::from(bounds.origin.x)),
                y: Some(f32::from(bounds.origin.y)),
                width: f32::from(bounds.size.width),
                height: f32::from(bounds.size.height),
                is_maximized: window.is_maximized(),
            },
        );
    }

    fn hide_window(&self, window: &Window) {
        system::hide_window(window);
    }

    fn show_window(&self, window: &Window) {
        system::show_window(window);
    }

    fn create_tray(
        &self,
        daemon_url: &str,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    ) -> Result<Box<dyn Tray>> {
        Ok(Box::new(system::TrayController::new(daemon_url, move |action| on_action(action))?))
    }

    fn auto_start(&self) -> bool {
        system::get_auto_start()
    }

    fn set_auto_start(&self, enabled: bool) -> bool {
        system::set_auto_start(enabled)
    }
}
