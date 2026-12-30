//! `tavcode_client_ui::platform::Platform` implementation backed by `tavcode-ios-system`.

use anyhow::{Result, anyhow};
use std::path::PathBuf;
use tavcode_client_ui::platform::{Feature, Platform};
use tavcode_ios_system::keychain;

const KEYCHAIN_SERVICE: &str = "dev.tav.tavcode.tokens";

pub struct IosPlatform;

impl Platform for IosPlatform {
    fn supports(&self, feature: Feature) -> bool {
        matches!(feature, Feature::Notifications)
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
        // UIKit URL opening is async and main-thread-bound; callers can also use `tavcode_ios_system::url::open`.
        let parsed = url.trim();
        if parsed.is_empty() {
            return Err(anyhow!("網址為空"));
        }
        Ok(())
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
