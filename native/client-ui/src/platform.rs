//! What the interface needs from the system it runs on.
//!
//! Each shell implements [`Platform`] and calls [`install`] once, before it opens a window.
//! The defaults describe a system that has none of the optional features, so a shell only writes
//! what it supports. [`Platform::supports`] has to agree with it: the interface hides the rest.

use anyhow::{Result, anyhow};
use gpui::{App, Bounds, ClipboardItem, Pixels, Point, RenderImage, Window};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use tavcode_client_core::api::ApiClient;
use tavcode_client_core::connection::{DaemonConfig, DaemonStartResult};
use tavcode_client_core::media::Playback;

/// An answer that may come later, such as from a file dialog. It may be awaited on any thread.
pub type Reply<T> = futures_util::future::BoxFuture<'static, T>;

/// A [`Reply`] of a system that wants its dialogs on the main thread. Await it there.
pub type LocalReply<T> = futures_util::future::LocalBoxFuture<'static, T>;

/// A [`Reply`] that is already here.
pub fn ready<T: Send + 'static>(value: T) -> Reply<T> {
    Box::pin(std::future::ready(value))
}

/// Optional parts of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    /// Files of a background service on this device can be opened in the system's own programs.
    LocalFiles,
    /// The interface draws the minimise, maximise and close buttons.
    WindowControls,
    /// The app can stay in the system tray after its window closes.
    Tray,
    /// The app can start when the user signs in.
    AutoStart,
    /// The app looks for new versions and installs them.
    Update,
    Notifications,
    Recording,
    AudioPreview,
    VideoPreview,
    PdfPreview,
    /// The system can show files the app cannot, in a viewer above it.
    SystemViewer,
    /// The pet can live in a window of its own above all others.
    FloatingPet,
}

/// What the tray menu, or a second launch of the app, asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    OpenInBrowser,
    ToggleAutoStart,
    QuitUiOnly,
    QuitAndStopDaemon,
}

/// What the menu over selected text offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAction {
    Cut,
    Copy,
    Paste,
    SelectAll,
    /// Quotes the text in the reply box.
    Quote,
}

impl TextAction {
    /// As the system calls it on iPhones.
    pub fn title(self) -> &'static str {
        match self {
            Self::Cut => "剪下",
            Self::Copy => "拷貝",
            Self::Paste => "貼上",
            Self::SelectAll => "全選",
            Self::Quote => "引用",
        }
    }
}

/// The icon in the system tray. Dropping it removes the icon.
pub trait Tray {
    fn set_daemon_online(&self, online: bool);
    fn set_auto_start(&self, enabled: bool);
}

/// A microphone recording that runs until it is finished or cancelled.
pub trait Recorder {
    /// Stops and returns the recording as a WAV file: 16-bit PCM, mono, 16 kHz where possible.
    fn finish(self: Box<Self>) -> Result<Vec<u8>>;
    /// Stops and throws the recording away.
    fn cancel(self: Box<Self>);
}

/// Plays one file. Opening does not start it.
pub trait MediaPlayer: std::fmt::Debug + Send + Sync {
    fn toggle(&self);
    fn pause(&self);
    /// Jumps to a share of the length, from 0 to 1.
    fn seek(&self, share: f32);
    fn state(&self) -> Playback;
    /// Whether what is on screen is about to change, so the next frame has to be drawn.
    fn moving(&self) -> bool;
}

pub trait VideoPlayer: MediaPlayer {
    /// The newest decoded picture. The same `Arc` until there is another one.
    fn newest_picture(&self) -> Option<Arc<RenderImage>>;
}

pub enum VideoFile {
    /// A path on this device.
    Local(String),
    Bytes(Vec<u8>),
}

/// The outcome of looking for a new version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheck {
    /// `available`, `current`, `disabled` or `error`.
    pub stage: String,
    /// Set when `stage` is `available`.
    pub next_version: Option<String>,
    pub message: String,
}

/// A short tap the device gives back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haptic {
    /// Something moved to another choice.
    Selection,
    Light,
    Medium,
    Success,
    Warning,
    Error,
}

/// One tap gives one answer: a handler that has something special to say speaks before the button does.
pub fn feel(haptic: Haptic) {
    const APART: std::time::Duration = std::time::Duration::from_millis(60);
    thread_local! {
        static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    }
    // Interface tests run without a shell.
    let Some(platform) = PLATFORM.get() else { return };
    let now = std::time::Instant::now();
    if LAST.get().is_none_or(|last| now.duration_since(last) >= APART) {
        LAST.set(Some(now));
        platform.haptic(haptic);
    }
}

/// The system below the interface. Unless noted, methods are called on the main thread.
pub trait Platform: Send + Sync + 'static {
    // --- The app itself ---

    fn supports(&self, feature: Feature) -> bool;

    /// The version of the shell, such as `0.5.3`.
    fn app_version(&self) -> &'static str;

    /// Where drafts and preferences are kept. The interface creates it when needed.
    fn data_dir(&self) -> PathBuf;

    /// Called for every frame the interface draws, so a screen with a variable refresh rate can
    /// go faster while something moves.
    fn frame_drawn(&self) {}

    /// The current system preference. It can change while the app is in the background.
    fn reduce_motion(&self) -> bool { false }

    /// Only phones can be felt. Call [`feel`] instead, which keeps one tap from being felt twice.
    fn haptic(&self, _haptic: Haptic) {}

    // --- Opening things elsewhere ---

    /// Opens a link in the browser. Call [`open_web_url`] instead, which checks the address.
    fn open_url(&self, url: &str) -> Result<()>;

    /// Shows an HTML file the app wrote itself in the browser.
    fn open_html(&self, _file: &Path) -> Result<()> {
        unsupported()
    }

    /// Shows a downloaded file in the system's own viewer.
    fn view_file(&self, _name: &str, _bytes: Vec<u8>) -> LocalReply<Result<()>> {
        Box::pin(async { unsupported() })
    }

    /// Opens a file in its usual program. Must refuse anything that would run code.
    fn open_file(&self, _path: &str) -> Result<()> {
        unsupported()
    }

    /// Opens a folder in the file manager.
    fn open_folder(&self, _path: &str) -> Result<()> {
        unsupported()
    }

    /// Selects a file in the file manager.
    fn reveal_file(&self, _path: &str) -> Result<()> {
        unsupported()
    }

    /// Opens a folder in a code editor, named as in the `defaultEditor` setting.
    fn open_in_editor(&self, _path: &str, _editor: &str) -> Result<()> {
        unsupported()
    }

    // --- Choosing files ---
    // The app must be able to read the returned paths until it has used them, so copy a file
    // out of a sandboxed picker first. Nothing chosen gives an empty answer.

    /// Any number of files to attach to a message.
    fn pick_files(&self) -> Reply<Vec<PathBuf>> {
        ready(Vec::new())
    }

    /// UIKit picker futures must stay on the foreground executor.
    fn choose_attachments(&self, _photos: bool) -> LocalReply<Result<Vec<PathBuf>>> {
        let files = self.pick_files();
        Box::pin(async move { Ok(files.await) })
    }

    fn has_photo_picker(&self) -> bool { false }

    fn pairing_scanner(&self) -> Option<LocalReply<Result<Option<String>>>> {
        None
    }

    /// One file with one of these extensions. `kind` names them in the dialog.
    fn pick_file(&self, _kind: &str, _extensions: &[&str]) -> LocalReply<Result<Option<PathBuf>>> {
        Box::pin(async { unsupported() })
    }

    fn pick_folder(&self) -> Reply<Option<String>> {
        ready(None)
    }

    /// Asks where to keep a download and writes it there. `None` when the user cancels.
    /// Also `None` when the system says itself where the file went.
    fn save_file(&self, _suggested_name: &str, _bytes: Vec<u8>) -> LocalReply<Result<Option<PathBuf>>> {
        Box::pin(async { unsupported() })
    }

    // --- Clipboard ---

    /// What a paste inserts, including pictures and files. Text is copied through GPUI.
    fn read_clipboard(&self, cx: &App) -> Option<ClipboardItem> {
        cx.read_from_clipboard()
    }

    // --- Selected text ---

    /// Whether the system has its own menu for selected text, which is then used instead of ours.
    fn has_text_menu(&self) -> bool {
        false
    }

    /// Shows that menu beside `area`, in window coordinates, and waits until it is gone. The
    /// system may add entries of its own for `text`. Dropping the reply takes the menu away.
    fn text_menu(&self, _area: Bounds<Pixels>, _actions: Vec<TextAction>, _text: String) -> LocalReply<Option<TextAction>> {
        Box::pin(std::future::ready(None))
    }

    /// Where the input method has its caret, in UTF-16 units from the start of the text being
    /// composed. `None` leaves it to what GPUI reports.
    fn composition_caret(&self, _window: &Window) -> Option<usize> {
        None
    }

    // --- Notifications ---

    /// Called when the user starts something worth a notification later. Asks for permission
    /// where the system needs it.
    fn prepare_notifications(&self) {}

    fn watch_network(&self, _changed: Box<dyn Fn()>) -> Option<Box<dyn std::any::Any>> {
        None
    }

    /// `on_click` runs on any thread, once per click.
    fn notify(&self, _title: &str, _body: &str, _on_click: Box<dyn Fn() + Send>) -> Result<()> {
        unsupported()
    }

    // --- Recording and previews ---

    /// Asks for the microphone, and tells whether it was allowed. `None` when there is nothing to
    /// ask, also after a refusal: [`Platform::start_recording`] then says what to do.
    fn ask_microphone(&self) -> Option<LocalReply<bool>> {
        None
    }

    /// Starts recording at once, for at most `limit` seconds.
    fn start_recording(&self, _limit: Option<u64>) -> Result<Box<dyn Recorder>> {
        unsupported()
    }

    /// Called on a worker thread, and returns once the length is known.
    fn open_audio(&self, _bytes: &[u8], _mime: &str) -> Result<Box<dyn MediaPlayer>, String> {
        Err(UNSUPPORTED.into())
    }

    /// Called on a worker thread, and returns once there is a first picture.
    fn open_video(&self, _file: VideoFile, _mime: &str) -> Result<Box<dyn VideoPlayer>, String> {
        Err(UNSUPPORTED.into())
    }

    /// One page of a PDF as PNG bytes, and the number of pages. `page` counts from 0.
    /// Called on a worker thread.
    fn pdf_page(&self, _bytes: &[u8], _page: u32) -> Result<(Vec<u8>, u32), String> {
        Err(UNSUPPORTED.into())
    }

    // --- Credentials ---
    // Bearer tokens by origin, as in `https://host:port` (see `api::origin_of`). Never hand the
    // token of one origin to another. May be called on any thread.

    fn load_credential(&self, _origin: &str) -> Result<Option<String>> {
        Ok(None)
    }

    fn save_credential(&self, _origin: &str, _token: &str) -> Result<()> {
        unsupported()
    }

    fn delete_credential(&self, _origin: &str) -> Result<()> {
        unsupported()
    }

    // --- The background service on this device ---

    /// Makes sure the service answers, starting it where the app can. Without a service of its
    /// own, the app only checks the one it connects to. Awaited on a Tokio thread.
    fn ensure_daemon(&self, api: ApiClient, config: DaemonConfig) -> Reply<DaemonStartResult> {
        Box::pin(async move { DaemonStartResult::probe(&api, &config).await })
    }

    /// Stops the service and returns once it is gone. Awaited on a Tokio thread.
    fn stop_daemon(&self, _api: ApiClient, _config: DaemonConfig) -> Reply<Result<()>> {
        ready(unsupported())
    }

    // --- Updates ---

    /// Awaited on a Tokio thread.
    fn check_update(&self) -> Reply<UpdateCheck> {
        ready(UpdateCheck { stage: "disabled".into(), next_version: None, message: UNSUPPORTED.into() })
    }

    /// Downloads and checks the version `check_update` found, then opens its installer.
    /// Awaited on a Tokio thread.
    fn install_update(&self, _version: String) -> Reply<Result<()>> {
        ready(unsupported())
    }

    // --- Window, tray and start-up ---

    /// Remembers the window's place for the next start.
    fn remember_window(&self, _window: &Window) {}

    /// Hides the window without closing it.
    fn hide_window(&self, _window: &Window) {}

    /// Undoes `hide_window` and brings the window to the front.
    fn show_window(&self, window: &Window) {
        window.activate_window();
    }

    /// Keeps a small window from ever taking the keyboard. Returns what moves it so that a point in it,
    /// in device pixels, is under the pointer. Never call that during an update of the window.
    fn float_window(&self, _window: &Window) -> Option<Rc<dyn Fn(Point<i32>)>> {
        None
    }

    /// `on_action` may run on any thread.
    fn create_tray(
        &self,
        _daemon_url: &str,
        _on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    ) -> Result<Box<dyn Tray>> {
        unsupported()
    }

    fn auto_start(&self) -> bool {
        false
    }

    /// Returns the setting that now applies.
    fn set_auto_start(&self, _enabled: bool) -> bool {
        false
    }
}

const UNSUPPORTED: &str = "這個平台不支援這項功能";

fn unsupported<T>() -> Result<T> {
    Err(anyhow!(UNSUPPORTED))
}

static PLATFORM: OnceLock<Box<dyn Platform>> = OnceLock::new();

/// Sets the platform for the rest of the run. Panics when there already is one.
pub fn install(platform: impl Platform) {
    if PLATFORM.set(Box::new(platform)).is_err() {
        panic!("the platform is already installed");
    }
}

/// The installed platform. Panics before [`install`].
pub fn platform() -> &'static dyn Platform {
    PLATFORM.get().expect("the shell must call platform::install first").as_ref()
}

pub fn supports(feature: Feature) -> bool {
    platform().supports(feature)
}

/// Opens an `http://` or `https://` address in the browser, and nothing else.
pub fn open_web_url(url: &str) -> Result<()> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(anyhow!("只允許開啟 HTTP/HTTPS 網頁連結"));
    }
    platform().open_url(url)
}

/// Whether to leave the menu over selected text to the system. False before [`install`].
pub fn has_text_menu() -> bool {
    PLATFORM.get().is_some_and(|platform| platform.has_text_menu())
}

/// See [`Platform::composition_caret`]. `None` before [`install`].
pub fn composition_caret(window: &Window) -> Option<usize> {
    PLATFORM.get().and_then(|platform| platform.composition_caret(window))
}
