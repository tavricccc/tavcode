//! What Windows knows about the installation: the entry in Installed apps, shortcuts and autostart.
//! Names and keys are the ones electron-builder used, so older installations are recognised.

use crate::{system::APP_ID, update::INSTALL_KEY};
use anyhow::Result;
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile,
            StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, PropertiesSystem::IPropertyStore,
            SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink,
        },
    },
    core::{GUID, HSTRING, Interface},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
};

const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\1c01eae3-4c5e-54e7-94d1-3f058342b4e5";
const AUTOSTART: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The version Windows lists, when one is installed.
pub fn installed_version() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(APPS).ok()?.get_value("DisplayVersion").ok()
}

pub fn register(dir: &Path, version: &str, bytes: u64, shortcuts: bool) -> Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let exe = dir.join("tavcode.exe");
    let exe = exe.to_string_lossy();

    let (key, _) = user.create_subkey(INSTALL_KEY)?;
    key.set_value("InstallLocation", &dir.as_os_str())?;
    key.set_value("KeepShortcuts", &"true")?;
    key.set_value("ShortcutName", &"tavcode")?;

    let (key, _) = user.create_subkey(APPS)?;
    for (name, value) in [
        ("DisplayName", "tavcode"),
        ("DisplayVersion", version),
        ("DisplayIcon", &format!("{exe},0")),
        ("Publisher", "tav"),
        ("InstallLocation", &dir.to_string_lossy()),
        ("UninstallString", &format!("\"{exe}\" --uninstall")),
        ("QuietUninstallString", &format!("\"{exe}\" --uninstall /S")),
    ] {
        key.set_value(name, &value)?;
    }
    for (name, value) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", (bytes / 1024) as u32)] {
        key.set_value(name, &value)?;
    }

    // Electron kept autostart under its application id.
    if let Ok(run) = user.open_subkey_with_flags(AUTOSTART, KEY_READ | KEY_SET_VALUE) {
        let command = run.get_value::<String, _>(APP_ID).unwrap_or_default();
        if command == format!("\"{exe}\" --background") {
            run.set_value("tavcode", &command)?;
            run.delete_value(APP_ID)?;
        }
    }
    // An update leaves them alone: a shortcut the user deleted stays deleted.
    if shortcuts {
        for link in links()? {
            create_link(&link, dir)?;
        }
        refresh();
    }
    Ok(())
}

pub fn unregister(dir: &Path) -> Result<()> {
    for link in links()? {
        let _ = std::fs::remove_file(link);
    }
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = user.open_subkey_with_flags(AUTOSTART, KEY_READ | KEY_SET_VALUE) {
        let command = run.get_value::<String, _>("tavcode").unwrap_or_default();
        if command == format!("\"{}\" --background", dir.join("tavcode.exe").display()) {
            run.delete_value("tavcode")?;
        }
    }
    for key in [APPS, INSTALL_KEY] {
        if let Err(err) = user.delete_subkey_all(key)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err.into());
        }
    }
    refresh();
    Ok(())
}

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(text?.into())
    }
}

fn links() -> Result<[PathBuf; 2]> {
    Ok([folder(&FOLDERID_Programs)?.join("tavcode.lnk"), folder(&FOLDERID_Desktop)?.join("tavcode.lnk")])
}

/// The application id ties notifications and the taskbar button to the shortcut.
fn create_link(link: &Path, dir: &Path) -> Result<()> {
    let exe = HSTRING::from(dir.join("tavcode.exe").as_path());
    unsafe {
        // Fails when this thread already uses COM, which is just as good.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&exe)?;
        shell.SetWorkingDirectory(&HSTRING::from(dir))?;
        shell.SetIconLocation(&exe, 0)?;
        let store: IPropertyStore = shell.cast()?;
        store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(APP_ID))?;
        store.Commit()?;
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)?;
    }
    Ok(())
}

fn refresh() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}
