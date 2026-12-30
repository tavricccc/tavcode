//! OS & Windows desktop integration:
//! - Window geometry persistence (`window-state.json`)
//! - Single-instance lock (Windows named mutex)
//! - Windows auto-start (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, `--background`)
//! - System tray (`tray-icon` + `muda`)
//! - Safe local file/folder open & Explorer reveal (strictly local-only, never auto-executed)
//! - Remote file save-as dialog (`rfd`)
//! - Desktop update state machine

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WINDOW_MIN_WIDTH: f32 = 980.0;
pub const WINDOW_MIN_HEIGHT: f32 = 640.0;
pub const WINDOW_DEFAULT_WIDTH: f32 = 1280.0;
pub const WINDOW_DEFAULT_HEIGHT: f32 = 820.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    #[serde(default)]
    pub x: Option<f32>,
    #[serde(default)]
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub is_maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: WINDOW_DEFAULT_WIDTH,
            height: WINDOW_DEFAULT_HEIGHT,
            is_maximized: false,
        }
    }
}

pub fn desktop_data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("TAVCODE_DESKTOP_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tavcode")
}

pub fn load_window_state(data_dir: &Path) -> WindowState {
    let path = data_dir.join("window-state.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return WindowState::default();
    };
    let Ok(mut state) = serde_json::from_str::<WindowState>(&raw) else {
        return WindowState::default();
    };
    state.width = state.width.max(WINDOW_MIN_WIDTH);
    state.height = state.height.max(WINDOW_MIN_HEIGHT);
    state
}

pub fn save_window_state(data_dir: &Path, state: &WindowState) {
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join("window-state.json");
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, json);
    }
}

/// What the user left behind when the window closed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    pub favorite_models: std::collections::BTreeSet<String>,
    /// Unsent text by conversation; the new conversation page has an empty key.
    pub drafts: std::collections::BTreeMap<String, String>,
    /// Uploaded files of those drafts, under the same keys.
    pub attachments: std::collections::BTreeMap<String, DraftAttachments>,
}

/// Uploaded files exist only on the device chosen at the time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftAttachments {
    pub device: String,
    pub files: Vec<DraftFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftFile {
    pub id: u64,
    pub name: String,
    pub mime_type: String,
    pub path: String,
}

pub fn load_ui_state(data_dir: &Path) -> UiState {
    let raw = std::fs::read_to_string(data_dir.join("ui-state.json"));
    raw.ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
}

pub fn save_ui_state(data_dir: &Path, state: &UiState) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    // Written aside first, so a crash cannot leave half a file.
    let part = data_dir.join("ui-state.json.part");
    std::fs::write(&part, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(part, data_dir.join("ui-state.json"))
}

// --- Windows single instance ---

/// Holds the per-user lock. A second launch signals `show` and exits, so the running window comes forward.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    lock: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    show: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

impl SingleInstanceGuard {
    /// `None` when another instance already runs. `TAVCODE_INSTANCE` gives test runs their own lock.
    pub fn acquire(show_running: bool) -> Option<Self> {
        if std::env::var("TAVCODE_ISOLATED").ok().as_deref() == Some("1") {
            return Some(Self {
                #[cfg(windows)]
                lock: std::ptr::null_mut(),
                #[cfg(windows)]
                show: std::ptr::null_mut(),
            });
        }
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
            use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent};
            let name = std::env::var("TAVCODE_INSTANCE").unwrap_or_else(|_| "dev.tav.tavcode.native".to_string());
            let show = CreateEventW(std::ptr::null(), 0, 0, wide(&format!("Local\\{name}.show")).as_ptr());
            let lock = CreateMutexW(std::ptr::null(), 0, wide(&format!("Local\\{name}.single_instance")).as_ptr());
            if !lock.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                if show_running && !show.is_null() {
                    windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                        windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                    );
                    SetEvent(show);
                }
                CloseHandle(lock);
                CloseHandle(show);
                return None;
            }
            Some(Self { lock, show })
        }
        #[cfg(not(windows))]
        {
            let _ = show_running;
            Some(Self {})
        }
    }

    /// A per-process event closes even a hidden tray window during a verified update.
    pub fn watch(&self, on_action: impl Fn(TrayAction) + Send + 'static) {
        #[cfg(windows)]
        if !self.show.is_null() {
            let show = self.show as usize;
            std::thread::spawn(move || unsafe {
                use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
                let name = wide(&format!("Local\\tavcode.update.{}", std::process::id()));
                let quit = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
                let events = [show as _, quit];
                let count = if quit.is_null() { 1 } else { 2 };
                loop {
                    match WaitForMultipleObjects(count, events.as_ptr(), 0, INFINITE) {
                        0 => on_action(TrayAction::ShowWindow),
                        1 => on_action(TrayAction::QuitUiOnly),
                        _ => break,
                    }
                }
            });
        }
        #[cfg(not(windows))]
        let _ = on_action;
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            for handle in [self.lock, self.show] {
                if !handle.is_null() {
                    windows_sys::Win32::Foundation::CloseHandle(handle);
                }
            }
        }
    }
}

/// Windows application id, also set on the installer's shortcuts.
pub const APP_ID: &str = "dev.tav.tavcode";

/// Groups taskbar buttons and notifications under the same id as the Electron build.
pub fn set_app_user_model_id() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide(APP_ID).as_ptr());
    }
}

/// Hides the window without closing it, so the tray can bring it back with its state.
pub fn hide_window(window: &gpui::Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                    h.hwnd.get() as _,
                    windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE,
                );
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Undoes [`hide_window`] and brings the window to the front, restoring it when minimised.
pub fn show_window(window: &gpui::Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };
        if let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            let hwnd = h.hwnd.get() as _;
            unsafe {
                ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(hwnd);
            }
        }
    }
    window.activate_window();
}

// --- Windows Auto-Start (HKCU\Software\Microsoft\Windows\CurrentVersion\Run) ---

#[cfg(windows)]
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0";
#[cfg(windows)]
const RUN_VALUE: &str = "tavcode\0";

pub fn get_auto_start() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
        };
        let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
        let val_name: Vec<u16> = RUN_VALUE.encode_utf16().collect();
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut size: u32 = 0;
        let exists = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) == 0;
        RegCloseKey(hkey);
        exists && size > 0
    }
    #[cfg(not(windows))]
    false
}

pub fn set_auto_start(enabled: bool) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW,
            RegOpenKeyExW, RegSetValueExW,
        };
        let subkey: Vec<u16> = RUN_SUBKEY.encode_utf16().collect();
        let val_name: Vec<u16> = RUN_VALUE.encode_utf16().collect();
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
            return false;
        }
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\" --background\0", exe.display());
                let wide: Vec<u16> = cmd.encode_utf16().collect();
                let bytes_len = (wide.len() * 2) as u32;
                let _ = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide.as_ptr() as *const u8,
                    bytes_len,
                );
            }
        } else {
            let _ = RegDeleteValueW(hkey, val_name.as_ptr());
        }
        RegCloseKey(hkey);
        get_auto_start()
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        false
    }
}

// --- Safe Local File / Folder Actions (explicit user click only) ---

const BLOCKED_OPEN_EXTENSIONS: &[&str] = &[
    "exe", "msi", "msp", "bat", "cmd", "com", "scr", "pif",
    "ps1", "psm1", "psd1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
    "hta", "cpl", "msc", "reg", "inf", "lnk", "url",
    "sh", "bash", "zsh", "command", "app", "pkg", "dmg", "appimage",
];

pub fn is_blocked_executable_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| BLOCKED_OPEN_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn validate_local_os_path(path: &str) -> Result<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err(anyhow!("路徑無效"));
    }
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err(anyhow!("不支援直接開啟網路共享路徑"));
    }
    let pb = PathBuf::from(crate::project_paths::expand_shell_path(trimmed));
    if !pb.exists() {
        return Err(anyhow!("本機找不到此路徑：{}", pb.display()));
    }
    Ok(pb)
}

/// Explicitly open a LOCAL file with the OS default application (never for remote devices).
/// Strictly rejects directories, UNC paths, and executable/script file types.
pub fn open_local_file_with_os(path: &str) -> Result<()> {
    let pb = validate_local_os_path(path)?;
    if !pb.is_file() {
        return Err(anyhow!("此路徑不是檔案，無法以系統程式開啟。"));
    }
    if is_blocked_executable_path(&pb) {
        return Err(anyhow!(
            "基於安全考量，不支援直接執行此類型檔案，請改用「在檔案總管中顯示」。"
        ));
    }
    open::that_detached(&pb).map_err(|e| anyhow!("無法開啟檔案：{e}"))
}

/// Explicitly open a LOCAL folder in Explorer.
pub fn open_local_folder_in_explorer(path: &str) -> Result<()> {
    let pb = validate_local_os_path(path)?;
    if !pb.is_dir() {
        return Err(anyhow!("此路徑不是資料夾。"));
    }
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(&pb)
            .spawn()
            .map_err(|e| anyhow!("無法開啟檔案總管：{e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    open::that_detached(&pb).map_err(|e| anyhow!("無法開啟資料夾：{e}"))
}

/// Explicitly open a LOCAL folder in the user's configured code editor.
pub fn open_local_in_editor(path: &str, editor: &str) -> Result<()> {
    let pb = validate_local_os_path(path)?;
    let bin = match editor.to_ascii_lowercase().as_str() {
        "code" | "vscode" => "code",
        "cursor" => "cursor",
        "windsurf" => "windsurf",
        "zed" => "zed",
        _ => "code-insiders",
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd.exe")
            .args(["/C", bin])
            .arg(&pb)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| anyhow!("無法以 {bin} 開啟：{e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Command::new(bin)
            .arg(&pb)
            .spawn()
            .map_err(|e| anyhow!("無法以 {bin} 開啟：{e}"))?;
        Ok(())
    }
}

/// Explicitly reveal & select a LOCAL file in Windows Explorer (`explorer.exe /select,"<path>"`).
pub fn reveal_local_file_in_explorer(path: &str) -> Result<()> {
    let pb = validate_local_os_path(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let win_path = pb.to_string_lossy().replace('/', "\\");
        let arg = format!("/select,\"{}\"", win_path.replace('"', ""));
        Command::new("explorer.exe")
            .raw_arg(&arg)
            .spawn()
            .map_err(|e| anyhow!("無法在檔案總管中顯示：{e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let target = pb.parent().unwrap_or(&pb);
        open::that_detached(target).map_err(|e| anyhow!("無法在檔案總管中顯示：{e}"))
    }
}

/// Open a normal `http://` or `https://` web URL in the default browser.
pub fn open_web_url(url: &str) -> Result<()> {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(anyhow!("只允許開啟 HTTP/HTTPS 網頁連結"));
    }
    open::that_detached(url.trim()).map_err(|e| anyhow!("無法開啟連結：{e}"))
}

/// Pick a directory using the native OS folder dialog.
pub fn pick_directory() -> Option<String> {
    rfd::FileDialog::new()
        .pick_folder()
        .map(|p| p.to_string_lossy().to_string())
}

/// Pick one or more files to attach to a chat message.
pub fn pick_attachment_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .pick_files()
        .unwrap_or_default()
}

/// Save bytes downloaded from a REMOTE device via native Save File dialog.
pub fn save_remote_download(suggested_name: &str, bytes: &[u8]) -> Result<Option<PathBuf>> {
    let target = rfd::FileDialog::new()
        .set_file_name(suggested_name)
        .save_file();
    if let Some(path) = target {
        std::fs::write(&path, bytes)?;
        return Ok(Some(path));
    }
    Ok(None)
}

// --- Native Desktop Update Checker (strictly native assets only, never Electron) ---

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAssetInfo {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseMetadata {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAssetInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeUpdateCheckResult {
    pub stage: String,
    pub next_version: Option<String>,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub message: String,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = cleaned.split('-').next().unwrap_or(cleaned);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn is_matching_native_asset(name: &str, target_os: &str, target_arch: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // Explicitly reject Electron installers or generic non-native bundles
    if lower.contains("electron") || lower.ends_with(".yml") || lower.ends_with(".blockmap") {
        return false;
    }
    // Must explicitly carry native/gpui marker so we never misinstall Electron builds
    if !lower.contains("native") && !lower.contains("gpui") {
        return false;
    }
    let os_ok = match target_os {
        "windows" => lower.contains("win") || lower.contains("windows"),
        "macos" => lower.contains("mac") || lower.contains("darwin"),
        "linux" => lower.contains("linux"),
        _ => false,
    };
    let arch_ok = match target_arch {
        "x86_64" => lower.contains("x64") || lower.contains("x86_64") || lower.contains("amd64"),
        "aarch64" => lower.contains("arm64") || lower.contains("aarch64"),
        _ => false,
    };
    os_ok && arch_ok
}

pub fn evaluate_native_release(
    current_version: &str,
    release: &ReleaseMetadata,
    target_os: &str,
    target_arch: &str,
) -> NativeUpdateCheckResult {
    let Some(cur) = parse_semver_tuple(current_version) else {
        return NativeUpdateCheckResult {
            stage: "error".to_string(),
            next_version: None,
            asset_name: None,
            download_url: None,
            message: format!("本機版本號格式無效：{current_version}"),
        };
    };
    let Some(latest) = parse_semver_tuple(&release.tag_name) else {
        return NativeUpdateCheckResult {
            stage: "error".to_string(),
            next_version: None,
            asset_name: None,
            download_url: None,
            message: format!("發布頁版本號格式無效：{}", release.tag_name),
        };
    };
    let matched_asset = release
        .assets
        .iter()
        .find(|a| is_matching_native_asset(&a.name, target_os, target_arch));

    let Some(asset) = matched_asset else {
        return NativeUpdateCheckResult {
            stage: "disabled".to_string(),
            next_version: None,
            asset_name: None,
            download_url: None,
            message: format!(
                "發布頁 ({}) 尚未提供 {target_os}/{target_arch} 原生桌面安裝檔（絕不誤裝 Electron 版本）",
                release.tag_name
            ),
        };
    };

    let clean_next = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if latest > cur {
        NativeUpdateCheckResult {
            stage: "available".to_string(),
            next_version: Some(clean_next.clone()),
            asset_name: Some(asset.name.clone()),
            download_url: Some(asset.browser_download_url.clone()),
            message: format!("發現原生桌面更新 v{clean_next}（{}）", asset.name),
        }
    } else {
        NativeUpdateCheckResult {
            stage: "current".to_string(),
            next_version: None,
            asset_name: Some(asset.name.clone()),
            download_url: None,
            message: format!("目前已是最新原生桌面版本 v{current_version}"),
        }
    }
}

/// Query release feed (configurable via `TAVCODE_UPDATE_FEED_URL` for local mock testing).
/// Never downloads or executes any installer automatically.
pub async fn check_native_release_feed(
    feed_url: &str,
    current_version: &str,
) -> NativeUpdateCheckResult {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("tavcode-native/{current_version}"))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let resp = match client
        .get(feed_url)
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return NativeUpdateCheckResult {
                stage: "error".to_string(),
                next_version: None,
                asset_name: None,
                download_url: None,
                message: format!("無法連線至更新來源：{e}"),
            };
        }
    };
    if !resp.status().is_success() {
        return NativeUpdateCheckResult {
            stage: "error".to_string(),
            next_version: None,
            asset_name: None,
            download_url: None,
            message: format!("更新來源回傳 {}（尚未發布或來源不可用）", resp.status()),
        };
    }
    let release: ReleaseMetadata = match resp.json().await {
        Ok(m) => m,
        Err(e) => {
            return NativeUpdateCheckResult {
                stage: "error".to_string(),
                next_version: None,
                asset_name: None,
                download_url: None,
                message: format!("無法解析發布資訊：{e}"),
            };
        }
    };
    evaluate_native_release(
        current_version,
        &release,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// Download a verified native update asset into a staging file without executing it.
pub async fn download_update_asset_to_file(url: &str, dest: &Path) -> Result<usize> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("下載更新檔失敗 ({})", resp.status()));
    }
    let bytes = resp.bytes().await?;
    std::fs::write(dest, &bytes)?;
    Ok(bytes.len())
}

// --- System Tray ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    OpenInBrowser,
    ToggleAutoStart,
    QuitUiOnly,
    QuitAndStopDaemon,
}

pub struct TrayController {
    tray: tray_icon::TrayIcon,
    pub autostart_item: muda::CheckMenuItem,
}

impl TrayController {
    /// `on_action` runs on the tray thread for every click and menu choice.
    pub fn new(daemon_url: &str, on_action: impl Fn(TrayAction) + Send + Sync + Clone + 'static) -> Result<Self> {
        use muda::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
        use tray_icon::TrayIconBuilder;

        let show_item = MenuItem::new("顯示 tavcode", true, None);
        let browser_item = MenuItem::new(format!("在瀏覽器開啟 ({daemon_url})"), true, None);
        let autostart_item = CheckMenuItem::new("登入時自動啟動", true, get_auto_start(), None);
        let quit_ui_item = MenuItem::new("關閉介面，保留背景服務", true, None);
        let quit_all_item = MenuItem::new("結束並停止背景服務", true, None);

        let menu = Menu::new();
        let _ = menu.append(&show_item);
        let _ = menu.append(&browser_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&autostart_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_ui_item);
        let _ = menu.append(&quit_all_item);

        let actions = [
            (show_item.id().clone(), TrayAction::ShowWindow),
            (browser_item.id().clone(), TrayAction::OpenInBrowser),
            (autostart_item.id().clone(), TrayAction::ToggleAutoStart),
            (quit_ui_item.id().clone(), TrayAction::QuitUiOnly),
            (quit_all_item.id().clone(), TrayAction::QuitAndStopDaemon),
        ];
        let on_menu = on_action.clone();
        muda::MenuEvent::set_event_handler(Some(move |ev: muda::MenuEvent| {
            if let Some((_, action)) = actions.iter().find(|(id, _)| *id == ev.id) {
                on_menu(*action);
            }
        }));
        tray_icon::TrayIconEvent::set_event_handler(Some(move |ev| {
            use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                on_action(TrayAction::ShowWindow);
            }
        }));

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("tavcode (背景服務執行中)")
            .with_icon(load_tray_icon()?)
            .with_menu_on_left_click(false)
            .build()?;

        Ok(Self {
            tray,
            autostart_item,
        })
    }

    pub fn set_daemon_online(&self, online: bool) {
        let tip = if online { "tavcode (背景服務執行中)" } else { "tavcode (背景服務離線)" };
        let _ = self.tray.set_tooltip(Some(tip));
    }
}

fn load_tray_icon() -> Result<tray_icon::Icon> {
    const ICON: &[u8] = include_bytes!("../../../apps/desktop/build/icon.png");
    let rgba = image::load_from_memory(ICON)?
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    Ok(tray_icon::Icon::from_rgba(rgba.into_raw(), 32, 32)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_executable_and_unsafe_paths_on_open() {
        let tmp = std::env::temp_dir().join(format!("tavcode_sys_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);

        for ext in ["exe", "bat", "cmd", "ps1", "vbs", "js", "sh", "msi", "lnk"] {
            let file = tmp.join(format!("payload.{ext}"));
            std::fs::write(&file, b"dummy").unwrap();
            assert!(is_blocked_executable_path(&file), "should block .{ext}");
            let err = open_local_file_with_os(file.to_str().unwrap()).unwrap_err();
            assert!(
                err.to_string().contains("安全考量"),
                "expected security block for .{ext}, got: {err}"
            );
        }

        // Directory must be rejected by open_local_file_with_os
        let dir_err = open_local_file_with_os(tmp.to_str().unwrap()).unwrap_err();
        assert!(dir_err.to_string().contains("不是檔案"));

        // UNC path must be rejected
        assert!(open_local_file_with_os(r"\\evil-server\share\doc.txt").is_err());
        assert!(open_local_folder_in_explorer(r"\\evil-server\share").is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
