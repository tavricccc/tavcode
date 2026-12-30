//! `tavcode_client_ui::platform::Platform` implementation backed by `tavcode-ios-system`.

use anyhow::{Result, anyhow};
use std::path::PathBuf;
use tavcode_client_ui::platform::{Feature, Platform};
use tavcode_ios_system::keychain;

const KEYCHAIN_SERVICE: &str = "dev.tav.tavcode.tokens";

pub struct IosPlatform;

impl Platform for IosPlatform {
    fn supports(&self, _feature: Feature) -> bool {
        false
    }

    fn app_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn data_dir(&self) -> PathBuf {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Documents")
            .join("tavcode");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn open_url(&self, url: &str) -> Result<()> {
        tavcode_ios_system::url::open_web(url).map_err(|e| anyhow!("{e}"))
    }

    fn has_photo_picker(&self) -> bool { true }

    fn choose_attachments(&self, photos: bool) -> futures_util::future::LocalBoxFuture<'static, Result<Vec<PathBuf>>> {
        use tavcode_ios_system::picker;
        Box::pin(async move {
            let files = if photos {
                picker::pick_photos(picker::PhotoOptions { limit: 10, videos: true }).await
            } else {
                picker::pick_files(picker::FileOptions { multiple: true, ..Default::default() }).await
            }.map_err(|e| anyhow!("{e}"))?;
            Ok(files.into_iter().map(|file| file.path).collect())
        })
    }

    fn pairing_scanner(&self) -> Option<futures_util::future::LocalBoxFuture<'static, Result<Option<String>>>> {
        use tavcode_ios_system::qr;
        Some(Box::pin(async {
            qr::scan(qr::ScannerText {
                hint: "對準電腦上的配對 QR Code".into(),
                cancel: "取消".into(),
            }).await.map_err(|e| anyhow!("{e}"))
        }))
    }

    fn load_credential(&self, origin: &str) -> Result<Option<String>> {
        let bytes = keychain::get(KEYCHAIN_SERVICE, origin).map_err(|e| anyhow!("{e}"))?;
        match bytes {
            Some(raw) => Ok(Some(String::from_utf8(raw)?)),
            None => Ok(None),
        }
    }

    fn save_credential(&self, origin: &str, token: &str) -> Result<()> {
        keychain::set(KEYCHAIN_SERVICE, origin, token.as_bytes()).map_err(|e| anyhow!("{e}"))
    }

    fn delete_credential(&self, origin: &str) -> Result<()> {
        keychain::delete(KEYCHAIN_SERVICE, origin).map_err(|e| anyhow!("{e}"))
    }
}
