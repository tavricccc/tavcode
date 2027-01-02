//! Only user-initiated installs use this path. A custom check feed cannot supply executable code.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{io::Write, path::PathBuf, time::Duration};

/// The project by its number, which stays the same when it moves to another owner.
pub const FEED: &str = "https://api.github.com/repositories/1514598219/releases/latest";

/// Where the project is, and where it moves to. Nothing else may supply an installer.
const REPOSITORIES: [&str; 2] = ["tavricccc/tavcode", "tavcode-dev/tavcode"];

/// electron-builder's per-user install key for dev.tav.tavcode.
#[cfg(windows)]
pub const INSTALL_KEY: &str = r"Software\1c01eae3-4c5e-54e7-94d1-3f058342b4e5";

pub fn install_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(INSTALL_KEY)
        {
            let path: String = key.get_value("InstallLocation")?;
            ensure!(PathBuf::from(&path).is_absolute(), "無法確認安裝位置");
            return Ok(path.into());
        }
    }
    Ok(dirs::data_local_dir()
        .context("找不到使用者目錄")?
        .join("Programs")
        .join("tavcode"))
}

fn is_own_download(url: &str, tag: &str, name: &str) -> bool {
    REPOSITORIES
        .iter()
        .any(|repository| url == format!("https://github.com/{repository}/releases/download/{tag}/{name}"))
}

fn verify_digest(hash: Sha256, expected: &str) -> Result<()> {
    ensure!(
        format!("sha256:{}", hex::encode(hash.finalize())) == expected,
        "更新檔驗證失敗"
    );
    Ok(())
}

pub async fn download_and_launch(version: &str) -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    ensure!(
        exe == install_dir()?.join("tavcode.exe").canonicalize()?,
        "可攜版請從發布頁下載安裝檔"
    );
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(180))
        .user_agent(format!("tavcode-native/{}", crate::APP_VERSION))
        .build()?;
    let release: crate::system::ReleaseMetadata = client
        .get(FEED)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let check =
        crate::system::evaluate_native_release(crate::APP_VERSION, &release, "windows", "x86_64");
    ensure!(
        check.stage == "available" && check.next_version.as_deref() == Some(version),
        "發布版本已變更，請重新檢查"
    );
    let name = format!("tavcode-native-win-x64-{version}.exe");
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == name && is_own_download(&a.browser_download_url, &release.tag_name, &name))
        .context("找不到對應的 Windows 原生安裝檔")?;
    ensure!(
        (1..=512 * 1024 * 1024).contains(&asset.size),
        "更新檔大小異常"
    );
    let digest = asset.digest.as_deref().context("發布頁缺少更新檔校驗碼")?;
    let mut response = client.get(&asset.browser_download_url).send().await?.error_for_status()?;
    let dir = crate::system::desktop_data_dir().join("updates");
    std::fs::create_dir_all(&dir)?;
    let mut pending = tempfile::NamedTempFile::new_in(&dir)?;
    let mut hash = Sha256::new();
    let mut bytes = 0;
    while let Some(chunk) = response.chunk().await? {
        bytes += chunk.len() as u64;
        ensure!(bytes <= asset.size, "更新檔超過預期大小");
        hash.update(&chunk);
        pending.write_all(&chunk)?;
    }
    ensure!(bytes == asset.size, "更新檔不完整");
    verify_digest(hash, digest)?;
    let path = dir.join("tavcode-setup.exe");
    drop(pending.persist(&path)?);
    std::process::Command::new(path)
        .arg("--native-update")
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_project_supplies_installers() {
        let own = |url: &str| is_own_download(url, "v1.2.3", "setup.exe");
        assert!(own("https://github.com/tavricccc/tavcode/releases/download/v1.2.3/setup.exe"));
        assert!(own("https://github.com/tavcode-dev/tavcode/releases/download/v1.2.3/setup.exe"));
        assert!(!own("https://github.com/someone/tavcode/releases/download/v1.2.3/setup.exe"));
        assert!(!own("https://github.com/tavcode-dev/other/releases/download/v1.2.3/setup.exe"));
        assert!(!own("https://github.com/tavcode-dev/tavcode/releases/download/v1.2.2/setup.exe"));
        assert!(!own("https://example.org/tavcode-dev/tavcode/releases/download/v1.2.3/setup.exe"));
    }

    #[test]
    fn rejects_modified_download() {
        let hash = Sha256::new_with_prefix(b"installer");
        let expected = format!("sha256:{}", hex::encode(hash.clone().finalize()));
        assert!(verify_digest(hash, &expected).is_ok());
        assert!(verify_digest(Sha256::new_with_prefix(b"changed"), &expected).is_err());
    }
}
