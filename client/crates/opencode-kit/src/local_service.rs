//! Discovers the local OpenCode background service when `OPENCODE_SERVER_PASSWORD` is unset, where
//! OpenCode's own clients look (`@opencode/client` `service-probe.ts`, Desktop's
//! `background-service.ts`): the service's registration `<state>/opencode/service.json` (`url`,
//! `password`), with `<state>` = `XDG_STATE_HOME`, else `<home>/.local/state` on every platform
//! and `<home>` = `USERPROFILE` on Windows; `service-local.json` there for Desktop's local channel
//! (`OPENCODE_DESKTOP_SERVER_CHANNEL=local`). The CLI's own config (`hostname`, `port`,
//! `password` in `OPENCODE_CONFIG_DIR`, else `<config>/opencode/service.json`) comes after, for a
//! service that hasn't registered. Packages can set `OPENCODE_RUNE_SERVICE_FILE` at build time to
//! match a bundled CLI that uses a different filename for both registration and config.

#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsString;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
use serde_json::Value;

use crate::client::Server;

#[derive(Clone, PartialEq, Eq)]
pub struct LocalService {
    pub base: String,
    pub port: u16,
    pub password: Option<String>,
}

impl std::fmt::Debug for LocalService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalService")
            .field("base", &crate::servers::redact_url_userinfo(&self.base))
            .field("port", &self.port)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Parses a `service.json` written by `opencode serve --service`: the registration (`url`) or the
/// CLI's config (`hostname`, `port`).
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_service_json(text: &str) -> Option<LocalService> {
    let v: Value = serde_json::from_str(text).ok()?;
    let (raw_host, port) = match v.get("url").and_then(Value::as_str) {
        Some(url) => {
            let authority = url.trim().strip_prefix("http://")?.split('/').next()?;
            let (host, port) = authority.rsplit_once(':')?;
            (host, port.parse::<u64>().ok()?)
        }
        None => (v.get("hostname").and_then(Value::as_str).unwrap_or("127.0.0.1"), v.get("port")?.as_u64()?),
    };
    let port = u16::try_from(port).ok().filter(|p| *p > 0)?;
    let host = match raw_host.trim() {
        "" | "0.0.0.0" | "localhost" | "127.0.0.1" => "127.0.0.1",
        "::" | "[::]" | "::1" | "[::1]" => "[::1]",
        _ => return None,
    };
    let password = v
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(LocalService { base: format!("http://{host}:{port}"), port, password })
}

#[cfg(not(target_arch = "wasm32"))]
const SERVICE_FILE: &str = match option_env!("OPENCODE_RUNE_SERVICE_FILE") {
    Some(name) => name,
    None => "service.json",
};

/// The registration written by the bundled CLI, unless Desktop explicitly uses the local channel.
#[cfg(not(target_arch = "wasm32"))]
pub fn registration_filename(var: impl Fn(&str) -> Option<OsString>) -> &'static str {
    if var("OPENCODE_DESKTOP_SERVER_CHANNEL").is_some_and(|c| c == "local") {
        return "service-local.json";
    }
    SERVICE_FILE
}

/// The files to try, in order, from an environment lookup (see the module docs).
#[cfg(not(target_arch = "wasm32"))]
fn candidate_paths(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let set = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = rune_core::dirs::home_from(&var);
    let xdg = |k: &str, fallback: &[&str]| set(k).or_else(|| Some(fallback.iter().fold(home.clone()?, |p, part| p.join(part))));
    [
        xdg("XDG_STATE_HOME", &[".local", "state"]).map(|d| d.join("opencode").join(registration_filename(&var))),
        set("OPENCODE_CONFIG_DIR").map(|d| d.join(SERVICE_FILE)),
        xdg("XDG_CONFIG_HOME", &[".config"]).map(|d| d.join("opencode").join(SERVICE_FILE)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_local_service_from(paths: &[PathBuf]) -> Option<LocalService> {
    paths.iter().find_map(|p| read_one(p))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_one(path: &Path) -> Option<LocalService> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_service_json(&text)
}

/// Reads the first valid `service.json` where OpenCode's clients look.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_local_service() -> Option<LocalService> {
    read_local_service_from(&candidate_paths(|k| std::env::var_os(k)))
}

/// Browsers have no local `service.json`, so discovery always returns `None`.
#[cfg(target_arch = "wasm32")]
pub fn read_local_service() -> Option<LocalService> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn local_port(base: &str) -> Option<u16> {
    let (scheme, rest) = base.trim_end_matches('/').split_once("://")?;
    if scheme != "http" {
        return None;
    }
    let host_port = rest.split('/').next()?;
    let (host, port) = host_port.rsplit_once(':')?;
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return None;
    }
    port.parse::<u16>().ok()
}

/// Returns the `service.json` password when `base` targets the same local port.
#[cfg(not(target_arch = "wasm32"))]
pub fn password_for_base(base: &str) -> Option<String> {
    let port = local_port(base)?;
    let svc = read_local_service()?;
    (svc.port == port).then_some(svc.password).flatten()
}

/// Returns the remembered page password for `base` (browsers have no `service.json`).
#[cfg(target_arch = "wasm32")]
pub fn password_for_base(base: &str) -> Option<String> {
    page_password(base)
}

/// The passwords a page was handed for its servers (`?password=` in its address), by base: a
/// browser has no `service.json` to read them from.
#[cfg(target_arch = "wasm32")]
static PAGE_PASSWORDS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Remembers `password` for the server at `base`, for every [`Server::new`] of it from now on.
#[cfg(target_arch = "wasm32")]
pub fn remember_page_password(base: &str, password: &str) {
    let base = base.trim_end_matches('/').to_owned();
    let mut all = PAGE_PASSWORDS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(b, _)| *b != base);
    all.push((base, password.to_owned()));
}

#[cfg(target_arch = "wasm32")]
fn page_password(base: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    PAGE_PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(b, _)| b == base).map(|(_, p)| p.clone())
}

/// Whether `server` answers `/api/health` as a tavcode daemon.
#[cfg(not(target_arch = "wasm32"))]
fn answers(server: &Server) -> bool {
    crate::async_task::block_on_fast(crate::tavcode::Link::for_server(server).health())
        .is_ok_and(|h| h.ok)
}

/// Builds the local tavcode daemon [`Server`] from `DaemonConfig::from_env()`.
#[cfg(not(target_arch = "wasm32"))]
fn daemon_server(media_refs: bool) -> Server {
    let cfg = tavcode_client_core::connection::DaemonConfig::from_env();
    let mut server = Server::anonymous(&cfg.base_url);
    if !cfg.is_local_loopback()
        && let Some(token) = cfg.auth_token.as_deref()
    {
        server = server.with_password(token);
    }
    if media_refs {
        server = server.with_media_refs();
    }
    server
}

/// The local tavcode daemon from `DaemonConfig::from_env()`, without probing it.
#[cfg(not(target_arch = "wasm32"))]
pub fn registered(default: &Server) -> Option<Server> {
    Some(daemon_server(default.media_refs))
}

/// Resolves the app's local tavcode daemon when `--server` was not passed.
pub fn discover_local_server(default: &Server) -> Server {
    discover_local_reach(default, None).0
}

/// [`discover_local_server`], reporting whether the daemon answered `/api/health`.
pub fn discover_local_reach(default: &Server, registered_up: Option<bool>) -> (Server, Option<bool>) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = registered_up;
        return (default.clone(), None);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let candidate = daemon_server(default.media_refs);
        let up = registered_up.unwrap_or_else(|| candidate.reachable() && answers(&candidate));
        (candidate, Some(up))
    }
}

/// Whether `TAVCODE_DAEMON_URL` names an explicit daemon URL.
#[cfg(not(target_arch = "wasm32"))]
pub fn has_explicit_env_url() -> bool {
    std::env::var_os("TAVCODE_DAEMON_URL")
        .is_some_and(|v| v.to_str().is_some_and(|v| !v.trim().is_empty()))
}

