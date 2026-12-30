//! Which background service the app talks to, and whether it answers.

use crate::api::ApiClient;
use crate::protocol::{DEFAULT_DAEMON_PORT, DaemonHealthResponse};
use url::{Host, Url};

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

    /// A remote-only client without a usable host. No HTTP or socket work
    /// should run until the user has paired a computer.
    pub fn unpaired() -> Self {
        Self::remote("", None)
    }

    pub fn is_unpaired(&self) -> bool {
        self.base_url.is_empty()
    }

    /// A service on another device, which this app neither starts nor stops.
    pub fn remote(base_url: &str, auth_token: Option<String>) -> Self {
        let base_url = base_url.trim().trim_end_matches('/').to_string();
        let url = Url::parse(&base_url).ok();
        Self {
            host: url.as_ref().and_then(|u| u.host_str()).unwrap_or_default().to_string(),
            port: url.as_ref().and_then(Url::port_or_known_default).unwrap_or(DEFAULT_DAEMON_PORT),
            is_trusted_local_endpoint: is_verified_loopback_http_url(&base_url),
            base_url,
            auth_token,
            no_spawn: true,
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

impl DaemonStartResult {
    /// Asks the service whether it is up, without starting anything.
    pub async fn probe(api: &ApiClient, cfg: &DaemonConfig) -> Self {
        let health = api.health(None).await.ok().filter(|health| health.ok);
        Self {
            url: cfg.base_url.clone(),
            started: false,
            already_running: health.is_some(),
            pid: health.as_ref().and_then(|health| health.pid),
            error: health.is_none().then(|| format!("無法連上背景服務 {}", cfg.base_url)),
            health,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn an_unpaired_client_has_no_local_fallback() {
        let cfg = DaemonConfig::unpaired();
        assert!(cfg.is_unpaired() && cfg.no_spawn);
        assert!(cfg.host.is_empty() && cfg.auth_token.is_none() && !cfg.is_local_loopback());
        assert!(!DaemonConfig::remote("https://desk.example", None).is_unpaired());
    }

    #[test]
    fn a_remote_service_is_never_started_here() {
        let cfg = DaemonConfig::remote("https://desk.example/", None);
        assert_eq!((cfg.host.as_str(), cfg.port, cfg.base_url.as_str()), ("desk.example", 443, "https://desk.example"));
        assert!(cfg.no_spawn && !cfg.is_local_loopback());
    }
}
