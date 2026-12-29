//! Native Rust daemon discovery, background spawn, health checking, and graceful shutdown.
//!
//! Strictly locates native `tavcode-daemon.exe` (never silently falls back to Node):
//! 1. `TAVCODE_DAEMON_BIN` explicit override if set.
//! 2. Colocated `tavcode-daemon.exe` next to `tavcode.exe`.
//! 3. `native/daemon/target/release/tavcode-daemon.exe` in repo checkout.

use crate::api::ApiClient;
use crate::protocol::{DEFAULT_DAEMON_PORT, DaemonHealthResponse};
use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use url::{Host, Url};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub host: String,
    pub port: u16,
    pub base_url: String,
    pub auth_token: Option<String>,
    pub no_spawn: bool,
    /// True only when the daemon URL is a verified local loopback HTTP endpoint
    /// (parsed with `url::Url`, never `starts_with` heuristics).
    pub is_trusted_local_endpoint: bool,
}

impl DaemonConfig {
    pub fn from_env() -> Self {
        let port = std::env::var("TAVCODE_DAEMON_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(DEFAULT_DAEMON_PORT);
        let host = std::env::var("TAVCODE_DAEMON_HOST")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let base_url = std::env::var("TAVCODE_DAEMON_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://{host}:{port}"));
        let auth_token = std::env::var("TAVCODE_AUTH_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let no_spawn = std::env::var("TAVCODE_NO_DAEMON_SPAWN")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let is_trusted_local_endpoint = is_verified_loopback_http_url(&base_url);

        Self {
            host,
            port,
            base_url,
            auth_token,
            no_spawn,
            is_trusted_local_endpoint,
        }
    }

    pub fn is_local_loopback(&self) -> bool {
        self.is_trusted_local_endpoint
    }
}

/// Strictly validates that `raw_url` is an `http://` URL pointing to a loopback host
/// (`127.0.0.1`, `[::1]`, or `localhost`) with no userinfo or path trickery.
pub fn is_verified_loopback_http_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if parsed.path() != "/" && !parsed.path().is_empty() {
        return false;
    }
    match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

#[derive(Debug, Clone)]
pub struct DaemonStartResult {
    pub url: String,
    pub started: bool,
    pub already_running: bool,
    pub pid: Option<u32>,
    pub health: Option<DaemonHealthResponse>,
    pub error: Option<String>,
}

pub enum DaemonLaunchSpec {
    NativeBinary(PathBuf),
}

pub fn resolve_daemon_launch() -> Option<DaemonLaunchSpec> {
    if let Ok(explicit) = std::env::var("TAVCODE_DAEMON_BIN") {
        let pb = PathBuf::from(explicit.trim());
        if pb.is_file() {
            return Some(DaemonLaunchSpec::NativeBinary(pb));
        }
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let bin_name = if cfg!(windows) {
        "tavcode-daemon.exe"
    } else {
        "tavcode-daemon"
    };

    // 1. Colocated `tavcode-daemon.exe` next to `tavcode.exe`
    if let Some(dir) = &exe_dir {
        let colocated = dir.join(bin_name);
        if colocated.is_file() {
            return Some(DaemonLaunchSpec::NativeBinary(colocated));
        }
    }

    // 2. Repo-relative `native/daemon/target/release/tavcode-daemon.exe`
    let mut search_roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        search_roots.push(cwd);
    }
    if let Some(dir) = exe_dir {
        let mut cur = dir.as_path();
        for _ in 0..5 {
            search_roots.push(cur.to_path_buf());
            match cur.parent() {
                Some(p) => cur = p,
                None => break,
            }
        }
    }

    for root in &search_roots {
        let rel = root
            .join("native")
            .join("daemon")
            .join("target")
            .join("release")
            .join(bin_name);
        if rel.is_file() {
            return Some(DaemonLaunchSpec::NativeBinary(rel));
        }
    }

    None
}

/// Locate the `web-dist` directory containing `index.html` for mobile/web UI serving:
/// 1. `<desktop_exe_dir>/web-dist` (portable bundle layout)
/// 2. `<daemon_bin_dir>/web-dist`
/// 3. Repo checkout `apps/web/dist`
pub fn resolve_web_dist_dir(daemon_bin: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("web-dist"));
        }
    }
    if let Some(dir) = daemon_bin.parent() {
        candidates.push(dir.join("web-dist"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("apps").join("web").join("dist"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        for _ in 0..5 {
            if let Some(d) = cur {
                candidates.push(d.join("apps").join("web").join("dist"));
                cur = d.parent();
            } else {
                break;
            }
        }
    }

    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

fn spawn_detached(spec: &DaemonLaunchSpec, cfg: &DaemonConfig) -> Result<u32> {
    let DaemonLaunchSpec::NativeBinary(bin) = spec;
    let mut cmd = Command::new(bin);
    if let Some(parent) = bin.parent() {
        cmd.current_dir(parent);
    }

    cmd.env("TAVCODE_DAEMON_HOST", &cfg.host)
        .env("TAVCODE_DAEMON_PORT", cfg.port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // Set TAVCODE_WEB_DIST_DIR from bundle/repo ONLY when the user has not explicitly overridden it.
    let has_manual_web_dist = std::env::var("TAVCODE_WEB_DIST_DIR")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    if !has_manual_web_dist {
        if let Some(web_dist) = resolve_web_dist_dir(bin) {
            cmd.env("TAVCODE_WEB_DIST_DIR", web_dist);
        }
    }

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);

    let child = cmd.spawn()?;
    Ok(child.id())
}

pub async fn ensure_daemon_started(
    api: &ApiClient,
    cfg: &DaemonConfig,
    timeout: Duration,
) -> DaemonStartResult {
    if let Ok(health) = api.health(None).await {
        if health.ok {
            return DaemonStartResult {
                url: cfg.base_url.clone(),
                started: false,
                already_running: true,
                pid: health.pid,
                health: Some(health),
                error: None,
            };
        }
    }

    if cfg.no_spawn || !cfg.is_local_loopback() {
        return DaemonStartResult {
            url: cfg.base_url.clone(),
            started: false,
            already_running: false,
            pid: None,
            health: None,
            error: Some(format!("無法連上背景服務 {}", cfg.base_url)),
        };
    }

    let spec = match resolve_daemon_launch() {
        Some(s) => s,
        None => {
            return DaemonStartResult {
                url: cfg.base_url.clone(),
                started: false,
                already_running: false,
                pid: None,
                health: None,
                error: Some(
                    "找不到原生背景服務執行檔 tavcode-daemon.exe（請放置於同目錄或建置 native/daemon）"
                        .to_string(),
                ),
            };
        }
    };

    let spawned_pid = match spawn_detached(&spec, cfg) {
        Ok(pid) => Some(pid),
        Err(e) => {
            return DaemonStartResult {
                url: cfg.base_url.clone(),
                started: false,
                already_running: false,
                pid: None,
                health: None,
                error: Some(format!("啟動原生背景服務失敗：{e}")),
            };
        }
    };

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(health) = api.health(None).await {
            if health.ok {
                return DaemonStartResult {
                    url: cfg.base_url.clone(),
                    started: true,
                    already_running: false,
                    pid: health.pid.or(spawned_pid),
                    health: Some(health),
                    error: None,
                };
            }
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    DaemonStartResult {
        url: cfg.base_url.clone(),
        started: false,
        already_running: false,
        pid: spawned_pid,
        health: None,
        error: Some(format!(
            "等待背景服務回應逾時（{}/api/health）",
            cfg.base_url
        )),
    }
}

pub async fn stop_local_daemon(api: &ApiClient, cfg: &DaemonConfig, for_update: bool) -> Result<()> {
    if !cfg.is_local_loopback() {
        return Err(anyhow!("只能停止本機背景服務"));
    }
    if for_update {
        let health = api.health(None).await?;
        if !health.supports_idle_shutdown.unwrap_or(false) {
            return Err(anyhow!("請先重新啟動本機背景服務，再安裝更新"));
        }
    }
    api.shutdown(for_update).await?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if api.health(None).await.is_err() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    Err(anyhow!("背景服務未確認停止，請稍後重試"))
}

pub fn write_pid_file(user_data_dir: &Path, pid: u32) {
    let _ = std::fs::create_dir_all(user_data_dir);
    let _ = std::fs::write(user_data_dir.join("daemon.pid"), format!("{pid}\n"));
}

#[cfg(test)]
mod tests {
    use super::{is_verified_loopback_http_url, resolve_web_dist_dir};

    #[test]
    fn verifies_loopback_urls_strictly() {
        assert!(is_verified_loopback_http_url("http://127.0.0.1:4380"));
        assert!(is_verified_loopback_http_url("http://localhost:4380"));
        assert!(is_verified_loopback_http_url("http://[::1]:4380"));
        assert!(!is_verified_loopback_http_url("http://127.0.0.1.evil.com:4380"));
        assert!(!is_verified_loopback_http_url("http://localhost.evil.com:4380"));
        assert!(!is_verified_loopback_http_url("https://127.0.0.1:4380"));
        assert!(!is_verified_loopback_http_url("http://192.168.1.20:4380"));
        assert!(!is_verified_loopback_http_url("http://127.0.0.1@evil.com:4380"));
    }

    #[test]
    fn resolves_colocated_bundle_web_dist() {
        let tmp = std::env::temp_dir().join(format!("tavcode_webdist_test_{}", std::process::id()));
        let web_dist = tmp.join("web-dist");
        let _ = std::fs::create_dir_all(&web_dist);
        std::fs::write(web_dist.join("index.html"), "<!doctype html>").unwrap();
        let fake_daemon = tmp.join("tavcode-daemon.exe");
        let found = resolve_web_dist_dir(&fake_daemon);
        assert_eq!(found, Some(web_dist));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
