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

// --- Windows Single Instance Mutex ---

pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire() -> Option<Self> {
        if std::env::var("TAVCODE_ISOLATED").ok().as_deref() == Some("1") {
            return Some(Self {
                #[cfg(windows)]
                handle: std::ptr::null_mut(),
            });
        }
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
            use windows_sys::Win32::System::Threading::CreateMutexW;
            let name: Vec<u16> = "Local\\dev.tav.tavcode.native.single_instance\0"
                .encode_utf16()
                .collect();
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return Some(Self { handle });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
        #[cfg(not(windows))]
        Some(Self {})
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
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
    let pb = PathBuf::from(trimmed);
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
    _tray: tray_icon::TrayIcon,
    pub show_id: muda::MenuId,
    pub browser_id: muda::MenuId,
    pub autostart_id: muda::MenuId,
    pub quit_ui_id: muda::MenuId,
    pub quit_all_id: muda::MenuId,
    pub autostart_item: muda::CheckMenuItem,
}

impl TrayController {
    pub fn new(daemon_url: &str) -> Result<Self> {
        use muda::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
        use tray_icon::{Icon, TrayIconBuilder};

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

        let icon = load_tray_icon().unwrap_or_else(|| {
            // 16x16 dark rounded-square T icon fallback
            let mut rgba = vec![0u8; 16 * 16 * 4];
            for y in 0..16 {
                for x in 0..16 {
                    let idx = (y * 16 + x) * 4;
                    let is_t = (y == 3 || y == 4) && (3..=12).contains(&x)
                        || (4..=12).contains(&y) && (x == 7 || x == 8);
                    if is_t {
                        rgba[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
                    } else {
                        rgba[idx..idx + 4].copy_from_slice(&[28, 27, 34, 255]);
                    }
                }
            }
            Icon::from_rgba(rgba, 16, 16).expect("fallback tray icon")
        });

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("tavcode (背景服務執行中)")
            .with_icon(icon)
            .build()?;

        Ok(Self {
            _tray: tray,
            show_id: show_item.id().clone(),
            browser_id: browser_item.id().clone(),
            autostart_id: autostart_item.id().clone(),
            quit_ui_id: quit_ui_item.id().clone(),
            quit_all_id: quit_all_item.id().clone(),
            autostart_item,
        })
    }

    pub fn poll_action(&self) -> Option<TrayAction> {
        if let Ok(ev) = muda::MenuEvent::receiver().try_recv() {
            if ev.id == self.show_id {
                return Some(TrayAction::ShowWindow);
            } else if ev.id == self.browser_id {
                return Some(TrayAction::OpenInBrowser);
            } else if ev.id == self.autostart_id {
                return Some(TrayAction::ToggleAutoStart);
            } else if ev.id == self.quit_ui_id {
                return Some(TrayAction::QuitUiOnly);
            } else if ev.id == self.quit_all_id {
                return Some(TrayAction::QuitAndStopDaemon);
            }
        }
        if let Ok(tray_icon::TrayIconEvent::Click { .. } | tray_icon::TrayIconEvent::DoubleClick { .. }) =
            tray_icon::TrayIconEvent::receiver().try_recv()
        {
            return Some(TrayAction::ShowWindow);
        }
        None
    }
}

fn load_tray_icon() -> Option<tray_icon::Icon> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("icon.ico"));
            candidates.push(dir.join("icon.png"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("apps/desktop/build/icon.png"));
        candidates.push(cwd.join("apps/desktop/build/icon.ico"));
    }
    for path in candidates {
        if path.is_file() {
            if let Ok(img) = image::open(&path) {
                let rgba = img.resize_exact(32, 32, image::imageops::FilterType::Triangle).to_rgba8();
                if let Ok(icon) = tray_icon::Icon::from_rgba(rgba.into_raw(), 32, 32) {
                    return Some(icon);
                }
            }
        }
    }
    None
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
