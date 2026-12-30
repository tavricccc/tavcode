//! Dynamic UI bundle integration for `tavcode-client-ui`.
//!
//! Wraps `tavcode_ui_bundle::UiRuntime` so desktop and mobile clients can load
//! signed UI bundles (tokens, components, layouts, icons, fonts) with automatic
//! fallback to the embedded built-in bundle and optional `dev-client`-gated live
//! hot-reload during development.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use tavcode_ui_bundle::{
    DevStatus, Diagnostic, RuntimeInfo, UiConfig, UiRuntime, UiSnapshot, UiSource, UiState,
    release_keys,
};

#[derive(Clone)]
pub struct DynamicUi {
    runtime: UiRuntime,
}

impl DynamicUi {
    /// Starts the dynamic UI runtime in `<data_dir>/ui-bundle`.
    /// Never fails: falls back cleanly to the embedded built-in bundle on any error.
    pub fn start(data_dir: PathBuf) -> Self {
        let runtime = UiRuntime::start(UiConfig {
            data_dir: data_dir.join("ui-bundle"),
            trusted_keys: release_keys(),
            runtime: RuntimeInfo::current(),
        });
        Self { runtime }
    }

    pub fn runtime(&self) -> &UiRuntime {
        &self.runtime
    }

    pub fn snapshot(&self) -> Arc<UiSnapshot> {
        self.runtime.snapshot()
    }

    pub fn state(&self) -> UiState {
        self.runtime.state()
    }

    pub fn source(&self) -> UiSource {
        self.runtime.state().source
    }

    pub fn dev_status(&self) -> DevStatus {
        self.runtime.state().dev
    }

    pub fn problems(&self) -> Arc<[Diagnostic]> {
        self.runtime.state().problems
    }

    pub async fn update_from_host(&self, api: crate::api::ApiClient) -> Result<String, String> {
        use tavcode_ui_bundle::UpdateCheck;
        let host = HostFiles { api, absent: Default::default() };
        match self.runtime.check_paired(&host).await {
            Ok(UpdateCheck::Ready { version, revision }) => {
                self.runtime.apply_update().map_err(|e| e.to_string())?;
                Ok(format!("已套用 {version} · r{revision}"))
            }
            Ok(UpdateCheck::UpToDate) => Ok("已是最新版本".into()),
            Err(_) if host.absent.into_inner() => Ok("電腦尚未提供介面更新".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Marks the currently shown installed bundle as healthy after its first frame renders.
    pub fn confirm_shown(&self) {
        if let Err(e) = self.runtime.confirm_shown() {
            eprintln!("無法確認介面啟動：{e}");
        }
    }

    /// Resolves an asset path from the active UI bundle snapshot.
    pub fn asset(&self, path: &str) -> Option<Cow<'static, [u8]>> {
        self.runtime
            .snapshot()
            .asset(path)
            .map(|bytes| Cow::Owned(bytes.to_vec()))
    }

    /// Connects to a live `tavcode-ui dev` server when built with `--features dev-client`
    /// and `TAVCODE_UI_DEV_URL` is configured. Release builds never include this code.
    #[cfg(feature = "dev-client")]
    pub fn spawn_dev_client_from_env(&self, rt: &tokio::runtime::Runtime, device_name: String) {
        let Ok(url) = std::env::var("TAVCODE_UI_DEV_URL") else {
            return;
        };
        let url = url.trim().to_string();
        if url.is_empty() {
            return;
        }
        let pairing_code = std::env::var("TAVCODE_UI_DEV_CODE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let runtime = self.runtime.clone();
        rt.spawn(async move {
            let _ = runtime
                .follow_dev(tavcode_ui_bundle::dev::DevTarget {
                    url,
                    pairing_code,
                    device_name,
                })
                .await;
        });
    }
}

struct HostFiles {
    api: crate::api::ApiClient,
    absent: std::sync::atomic::AtomicBool,
}

impl tavcode_ui_bundle::Fetcher for HostFiles {
    async fn fetch(&self, path: &str, limit: u64) -> Result<Vec<u8>, tavcode_ui_bundle::UiError> {
        use tavcode_ui_bundle::UiError;
        let name = path.strip_prefix('/').ok_or_else(|| UiError::Config("介面路徑無效".into()))?;
        match self.api.ui_file(name, limit).await.map_err(|e| UiError::Fetch(e.to_string()))? {
            Some(bytes) => Ok(bytes),
            None => {
                self.absent.store(true, std::sync::atomic::Ordering::Relaxed);
                Err(UiError::Fetch("電腦尚未提供介面更新".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_with_embedded_builtin_bundle_and_confirms_cleanly() {
        let dir = std::env::temp_dir().join(format!("tavcode_dynamic_ui_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let ui = DynamicUi::start(dir.clone());
        let snap = ui.snapshot();
        assert_eq!(ui.source(), UiSource::Builtin);
        assert_eq!(ui.dev_status(), DevStatus::Off);
        assert!(ui.problems().is_empty());
        assert!(!snap.digest.is_empty());
        ui.confirm_shown();

        let _ = std::fs::remove_dir_all(&dir);
    }
}
