//! Mobile pairing input parsing, multi-host credential storage, and failover state machine.
//! Mirrors `apps/web/src/lib/connections.ts` and `apps/web/src/lib/api.ts` (`redeemPairCode`),
//! while keeping tokens separated from disk when the platform supplies secure storage.

use crate::api::{ApiClient, origin_of};
use crate::protocol::{PeerConnectionGrant, RedeemedPairing};
use anyhow::{Context, Result, anyhow};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use url::{Host, Url};

const HOSTS_FILE: &str = "paired-hosts.json";

/// Parsed pairing information from a QR payload, URL link, JSON bundle, or typed fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPairingInput {
    pub host_urls: Vec<String>,
    pub pairing_code: String,
    pub name: Option<String>,
}

pub fn parse_remote_pairing(host: &str, code: &str) -> Result<ParsedPairingInput> {
    let mut input = parse_pairing_input(host, Some(code))?;
    input.host_urls.retain(|url| !is_loopback_url(url));
    if input.host_urls.is_empty() {
        return Err(anyhow!("請輸入電腦的區域網路或公開網址"));
    }
    if input.pairing_code.len() != 8 || !input.pairing_code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!("配對碼應為 8 碼，包含數字或 A 到 F"));
    }
    Ok(input)
}

/// Normalises a single host address to `scheme://host[:port]` without trailing slash or path.
pub fn normalize_host_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(anyhow!("請輸入主機網址"));
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        let default_http = is_local_or_private_host_hint(trimmed);
        format!("{}://{trimmed}", if default_http { "http" } else { "https" })
    };
    let parsed = Url::parse(&with_scheme).with_context(|| format!("主機網址格式無效：{raw}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(anyhow!("主機網址只支援 HTTP 或 HTTPS"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(anyhow!("主機網址不可包含帳號或密碼"));
    }
    if parsed.host_str().is_none() {
        return Err(anyhow!("主機網址缺少主機名稱"));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(anyhow!("主機網址不可包含查詢參數"));
    }
    if !parsed.path().is_empty() && parsed.path() != "/" {
        return Err(anyhow!("主機網址不可包含子路徑"));
    }
    origin_of(parsed.as_str()).ok_or_else(|| anyhow!("無法解析主機來源"))
}

fn is_local_or_private_host_hint(host_and_port: &str) -> bool {
    let host = host_and_port
        .split_once('/')
        .map_or(host_and_port, |(h, _)| h);
    let bare = if let Some(bracketed) = host.strip_prefix('[') {
        bracketed.split_once(']').map_or(host, |(ip, _)| ip)
    } else {
        host.split_once(':').map_or(host, |(h, _)| h)
    };
    if bare.eq_ignore_ascii_case("localhost") || bare.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    false
}

pub fn is_loopback_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Parses a QR scan payload, pasted pairing link (`https://.../#host=...&pair=...`),
/// JSON pairing bundle, or manual host + code pair.
pub fn parse_pairing_input(raw_payload_or_url: &str, manual_code: Option<&str>) -> Result<ParsedPairingInput> {
    let trimmed = raw_payload_or_url.trim();
    let extra_code = manual_code.map(str::trim).filter(|c| !c.is_empty());

    if trimmed.is_empty() {
        return Err(anyhow!("請輸入配對網址或貼上配對資訊"));
    }

    // 1. JSON PairingBundle (`{"urls":[...],"pairingCode":"...","environmentName":"..."}`)
    if trimmed.starts_with('{') {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let code = val
                .get("pairingCode")
                .or_else(|| val.get("pair"))
                .and_then(|v| v.as_str())
                .or(extra_code)
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("配對資料缺少配對碼"))?;
            let mut urls = Vec::new();
            if let Some(arr) = val.get("urls").and_then(|v| v.as_array()) {
                for item in arr.iter().filter_map(|v| v.as_str()) {
                    if let Ok(norm) = normalize_host_url(item) {
                        if !urls.contains(&norm) {
                            urls.push(norm);
                        }
                    }
                }
            }
            if let Some(single) = val.get("url").or_else(|| val.get("host")).and_then(|v| v.as_str()) {
                if let Ok(norm) = normalize_host_url(single) {
                    if !urls.contains(&norm) {
                        urls.insert(0, norm);
                    }
                }
            }
            if urls.is_empty() {
                return Err(anyhow!("配對資料缺少有效的主機網址"));
            }
            let name = val
                .get("environmentName")
                .or_else(|| val.get("name"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            return Ok(ParsedPairingInput {
                host_urls: urls,
                pairing_code: code,
                name,
            });
        }
    }

    // 2. Full URL with `#host=...&pair=...` or `?host=...&pair=...` (QR code / invite link)
    let candidate_url = if trimmed.contains("://") {
        Url::parse(trimmed).ok()
    } else if trimmed.contains("/#") || trimmed.contains("/?") {
        Url::parse(&format!("https://{trimmed}")).ok()
    } else {
        None
    };

    if let Some(parsed) = candidate_url {
        let mut host_param: Option<String> = None;
        let mut pair_param: Option<String> = None;
        let mut name_param: Option<String> = None;

        for params_raw in [parsed.fragment(), parsed.query()].into_iter().flatten() {
            let clean = params_raw.trim_start_matches(['?', '#']);
            for (k, v) in url::form_urlencoded::parse(clean.as_bytes()) {
                match k.as_ref() {
                    "host" | "url" if host_param.is_none() && !v.trim().is_empty() => {
                        host_param = Some(v.trim().to_owned());
                    }
                    "pair" | "code" | "pairingCode" if pair_param.is_none() && !v.trim().is_empty() => {
                        pair_param = Some(v.trim().to_ascii_uppercase());
                    }
                    "name" if name_param.is_none() && !v.trim().is_empty() => {
                        name_param = Some(v.trim().to_owned());
                    }
                    _ => {}
                }
            }
        }

        if pair_param.is_some() || host_param.is_some() {
            let code = pair_param
                .or_else(|| extra_code.map(str::to_ascii_uppercase))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("請輸入配對碼"))?;
            let mut urls = Vec::new();
            if let Some(h) = host_param {
                urls.push(normalize_host_url(&h)?);
            }
            if let Some(orig) = origin_of(parsed.as_str()) {
                if !urls.contains(&orig) {
                    urls.push(orig);
                }
            }
            if urls.is_empty() {
                return Err(anyhow!("找不到有效的主機網址"));
            }
            return Ok(ParsedPairingInput {
                host_urls: urls,
                pairing_code: code,
                name: name_param,
            });
        }
    }

    // 3. Whitespace-separated "<url> <code>" pasted together
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() == 2 && extra_code.is_none() {
        if let Ok(host) = normalize_host_url(parts[0]) {
            let code = parts[1].trim().to_ascii_uppercase();
            if !code.is_empty() {
                return Ok(ParsedPairingInput {
                    host_urls: vec![host],
                    pairing_code: code,
                    name: None,
                });
            }
        }
    }

    // 4. Plain host URL + separate manual pairing code
    let host = normalize_host_url(trimmed)?;
    let code = extra_code
        .map(str::to_ascii_uppercase)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("請輸入配對碼"))?;
    Ok(ParsedPairingInput {
        host_urls: vec![host],
        pairing_code: code,
        name: None,
    })
}

/// One paired daemon host known to a mobile or remote client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedHost {
    pub environment_id: String,
    #[serde(default)]
    pub name: String,
    /// Candidate addresses (`scheme://host[:port]`), preferred/most-recent first.
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_url: Option<String>,
    /// Kept in memory (or file fallback when `persist_tokens_in_file` is true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// True when this device redeemed a pairing code directly against this host.
    #[serde(default)]
    pub direct: bool,
    /// Environment ID of the host that shared this peer grant via `/api/peers/connections`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl PairedHost {
    pub fn usable_urls(&self, allow_loopback: bool) -> Vec<String> {
        let mut out = Vec::new();
        for u in self.active_url.iter().chain(&self.urls) {
            if let Ok(norm) = normalize_host_url(u) {
                if (allow_loopback || !is_loopback_url(&norm)) && !out.contains(&norm) {
                    out.push(norm);
                }
            }
        }
        out
    }
}

/// Persistent registry of paired hosts and the user's preferred primary host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PairedHostStore {
    /// Preferred host environment ID chosen by the user.
    pub primary_id: Option<String>,
    /// Temporary active host environment ID during failover (not persisted across restarts if different).
    #[serde(skip)]
    pub active_id: Option<String>,
    pub hosts: Vec<PairedHost>,
}

/// Result of probing or failing over across paired hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailoverOutcome {
    /// Connected to the preferred primary host (possibly on a backup URL).
    ConnectedPrimary {
        environment_id: String,
        url: String,
        switched_url: bool,
    },
    /// Preferred host was unreachable; failed over to another paired host.
    FailedOver {
        environment_id: String,
        name: String,
        url: String,
    },
    /// A host answered `/api/health`, but rejected our token (401/403).
    AuthExpired {
        environment_id: String,
        name: String,
        url: String,
    },
    /// No paired hosts exist yet.
    Unpaired,
    /// None of the paired hosts could be reached.
    AllOffline,
}

impl PairedHostStore {
    pub fn load(data_dir: &Path) -> Self {
        let raw = std::fs::read_to_string(data_dir.join(HOSTS_FILE));
        let mut store: Self = raw
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        store.active_id = store.primary_id.clone();
        store
    }

    /// Saves the host list atomically. When `keep_tokens_on_disk` is false (e.g. iOS Keychain is
    /// available), tokens are stripped from the JSON file so secrets live only in Keychain.
    pub fn save(&self, data_dir: &Path, keep_tokens_on_disk: bool) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir)?;
        let mut copy = self.clone();
        if !keep_tokens_on_disk {
            for host in &mut copy.hosts {
                host.token = None;
            }
        }
        let part = data_dir.join("paired-hosts.json.part");
        std::fs::write(&part, serde_json::to_vec_pretty(&copy)?)?;
        std::fs::rename(part, data_dir.join(HOSTS_FILE))
    }

    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    pub fn current_id(&self) -> Option<&str> {
        self.active_id
            .as_deref()
            .or(self.primary_id.as_deref())
            .or_else(|| self.hosts.first().map(|h| h.environment_id.as_str()))
    }

    pub fn current_host(&self) -> Option<&PairedHost> {
        let id = self.current_id()?;
        self.hosts.iter().find(|h| h.environment_id == id)
    }

    pub fn host(&self, env_id: &str) -> Option<&PairedHost> {
        self.hosts.iter().find(|h| h.environment_id == env_id)
    }

    /// Records a newly redeemed pairing and makes it the primary host.
    pub fn remember_redeemed(
        &mut self,
        redeemed: &RedeemedPairing,
        connected_url: &str,
        name_override: Option<&str>,
        allow_loopback: bool,
    ) -> PairedHost {
        let mut urls = Vec::new();
        if let Ok(norm) = normalize_host_url(connected_url) {
            urls.push(norm);
        }
        for u in &redeemed.urls {
            if let Ok(norm) = normalize_host_url(u) {
                if (allow_loopback || !is_loopback_url(&norm)) && !urls.contains(&norm) {
                    urls.push(norm);
                }
            }
        }
        if let Some(existing) = self.hosts.iter().find(|h| h.environment_id == redeemed.environment_id) {
            for u in &existing.urls {
                if let Ok(norm) = normalize_host_url(u) {
                    if (allow_loopback || !is_loopback_url(&norm)) && !urls.contains(&norm) {
                        urls.push(norm);
                    }
                }
            }
        }
        let active = urls.first().cloned();
        let chosen_name = name_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let n = redeemed.environment_name.trim();
                if n.is_empty() { "主機" } else { n }
            })
            .to_string();

        let host = PairedHost {
            environment_id: redeemed.environment_id.clone(),
            name: chosen_name,
            urls,
            active_url: active,
            token: Some(redeemed.token.clone()),
            direct: true,
            via: None,
        };
        self.hosts.retain(|h| h.environment_id != host.environment_id);
        self.hosts.insert(0, host.clone());
        self.primary_id = Some(host.environment_id.clone());
        self.active_id = Some(host.environment_id.clone());
        host
    }

    /// Merges `/api/peers/connections` grants from `via_env_id` without revoking direct pairings.
    pub fn merge_peer_grants(
        &mut self,
        via_env_id: &str,
        grants: &[PeerConnectionGrant],
        known_names: &[(String, String)],
        allow_loopback: bool,
    ) {
        let grant_ids: HashSet<&str> = grants.iter().map(|g| g.id.as_str()).collect();
        self.hosts.retain(|h| {
            h.direct
                || h.via.as_deref() != Some(via_env_id)
                || grant_ids.contains(h.environment_id.as_str())
        });

        for grant in grants {
            let clean_urls: Vec<String> = grant
                .urls
                .iter()
                .filter_map(|u| normalize_host_url(u).ok())
                .filter(|u| allow_loopback || !is_loopback_url(u))
                .collect();
            if clean_urls.is_empty() {
                continue;
            }
            let peer_name = known_names
                .iter()
                .find(|(id, _)| id == &grant.id)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| grant.id.clone());

            if let Some(own) = self.hosts.iter_mut().find(|h| h.environment_id == grant.id && h.direct) {
                for u in clean_urls {
                    if !own.urls.contains(&u) {
                        own.urls.push(u);
                    }
                }
                if own.name.is_empty() {
                    own.name = peer_name;
                }
            } else {
                self.hosts.retain(|h| h.environment_id != grant.id);
                self.hosts.push(PairedHost {
                    environment_id: grant.id.clone(),
                    name: peer_name,
                    active_url: clean_urls.first().cloned(),
                    urls: clean_urls,
                    token: (!grant.token.trim().is_empty()).then(|| grant.token.clone()),
                    direct: false,
                    via: Some(via_env_id.to_string()),
                });
            }
        }
    }

    /// Explicitly switches the preferred primary host.
    pub fn select_primary(&mut self, env_id: &str) -> bool {
        if self.hosts.iter().any(|h| h.environment_id == env_id) {
            self.primary_id = Some(env_id.to_string());
            self.active_id = Some(env_id.to_string());
            true
        } else {
            false
        }
    }

    /// Removes a paired host and returns its origins so credentials can be purged.
    pub fn remove_host(&mut self, env_id: &str) -> Vec<String> {
        let mut origins = Vec::new();
        if let Some(pos) = self.hosts.iter().position(|h| h.environment_id == env_id) {
            let removed = self.hosts.remove(pos);
            for u in removed.active_url.iter().chain(&removed.urls) {
                if let Some(orig) = origin_of(u) {
                    if !origins.contains(&orig) {
                        origins.push(orig);
                    }
                }
            }
        }
        if self.primary_id.as_deref() == Some(env_id) {
            self.primary_id = self.hosts.first().map(|h| h.environment_id.clone());
        }
        if self.active_id.as_deref() == Some(env_id) {
            self.active_id = self.primary_id.clone();
        }
        origins
    }

    /// Attaches all known tokens into `ApiClient` strictly by their verified origins.
    pub fn install_tokens(&self, api: &ApiClient) {
        for host in &self.hosts {
            if let Some(tok) = host.token.as_ref().filter(|t| !t.trim().is_empty()) {
                for u in host.active_url.iter().chain(&host.urls) {
                    api.set_origin_token(u, tok.clone());
                }
            }
        }
    }

    /// Probes the preferred host (trying active URL first, then backup URLs in parallel) and
    /// verifies authentication. If unreachable, fails over to the first reachable alternative host.
    pub async fn resolve_active_connection(
        &mut self,
        api: &ApiClient,
        allow_loopback: bool,
    ) -> FailoverOutcome {
        if self.hosts.is_empty() {
            return FailoverOutcome::Unpaired;
        }
        let target_id = self
            .current_id()
            .map(str::to_owned)
            .unwrap_or_else(|| self.hosts[0].environment_id.clone());

        // 1. Try current / primary host first
        if let Some(primary) = self.hosts.iter().find(|h| h.environment_id == target_id).cloned() {
            match probe_and_verify_host(api, &primary, allow_loopback).await {
                HostProbe::Online(url) => {
                    let switched = primary.active_url.as_deref() != Some(url.as_str());
                    if let Some(slot) = self.hosts.iter_mut().find(|h| h.environment_id == primary.environment_id) {
                        slot.active_url = Some(url.clone());
                    }
                    self.active_id = Some(primary.environment_id.clone());
                    return FailoverOutcome::ConnectedPrimary {
                        environment_id: primary.environment_id,
                        url,
                        switched_url: switched,
                    };
                }
                HostProbe::Unauthorized(url) => {
                    // Try alternative hosts first if any are online, otherwise report AuthExpired.
                    if let Some((alt_id, alt_name, alt_url)) =
                        self.probe_alternatives(api, &primary.environment_id, allow_loopback).await
                    {
                        return FailoverOutcome::FailedOver {
                            environment_id: alt_id,
                            name: alt_name,
                            url: alt_url,
                        };
                    }
                    return FailoverOutcome::AuthExpired {
                        environment_id: primary.environment_id,
                        name: primary.name,
                        url,
                    };
                }
                HostProbe::Offline => {}
            }
        }

        // 2. Primary offline -> fail over to any other reachable paired host (`connections.ts` `alternative()`)
        if let Some((alt_id, alt_name, alt_url)) =
            self.probe_alternatives(api, &target_id, allow_loopback).await
        {
            return FailoverOutcome::FailedOver {
                environment_id: alt_id,
                name: alt_name,
                url: alt_url,
            };
        }

        FailoverOutcome::AllOffline
    }

    async fn probe_alternatives(
        &mut self,
        api: &ApiClient,
        skip_env_id: &str,
        allow_loopback: bool,
    ) -> Option<(String, String, String)> {
        let candidates: Vec<PairedHost> = self
            .hosts
            .iter()
            .filter(|h| h.environment_id != skip_env_id)
            .cloned()
            .collect();
        let mut tasks: FuturesUnordered<_> = candidates
            .into_iter()
            .map(|host| async move {
                match probe_and_verify_host(api, &host, allow_loopback).await {
                    HostProbe::Online(url) => Some((host.environment_id, host.name, url)),
                    _ => None,
                }
            })
            .collect();
        while let Some(res) = tasks.next().await {
            if let Some((id, name, url)) = res {
                if let Some(slot) = self.hosts.iter_mut().find(|h| h.environment_id == id) {
                    slot.active_url = Some(url.clone());
                }
                // `failOver` changes the active session target without overwriting `primary_id`.
                self.active_id = Some(id.clone());
                return Some((id, name, url));
            }
        }
        None
    }
}

enum HostProbe {
    Online(String),
    Unauthorized(String),
    Offline,
}

async fn probe_and_verify_host(api: &ApiClient, host: &PairedHost, allow_loopback: bool) -> HostProbe {
    let urls = host.usable_urls(allow_loopback);
    if urls.is_empty() {
        return HostProbe::Offline;
    }
    let preferred = urls.first();
    let others = urls.iter().skip(1);
    let Some(reachable_url) = api.find_peer_url(&host.environment_id, preferred, others).await else {
        return HostProbe::Offline;
    };
    if let Some(tok) = host.token.as_ref().filter(|t| !t.trim().is_empty()) {
        api.set_origin_token(&reachable_url, tok.clone());
    }
    match api.verify_host_auth(&reachable_url).await {
        Ok(true) => HostProbe::Online(reachable_url),
        Ok(false) => HostProbe::Unauthorized(reachable_url),
        Err(_) => HostProbe::Offline,
    }
}

/// Redeems a parsed pairing input against the first reachable candidate host URL,
/// verifying `/api/health` identity before returning the token.
pub async fn redeem_pairing_input(
    api: &ApiClient,
    input: &ParsedPairingInput,
) -> Result<(String, RedeemedPairing)> {
    let mut last_err = anyhow!("找不到可連線的主機網址");
    for url in &input.host_urls {
        let health = match api.health(Some(url)).await {
            Ok(h) if h.ok && h.environment_id.as_deref().is_some_and(|id| !id.trim().is_empty()) => h,
            Ok(_) => {
                last_err = anyhow!("主機回應異常 ({url})");
                continue;
            }
            Err(e) => {
                last_err = anyhow!("無法連上主機 {url}：{e}");
                continue;
            }
        };
        let redeemed = api
            .redeem_pair_code(&input.pairing_code, Some(url))
            .await
            .with_context(|| format!("向 {url} 兌換配對碼失敗"))?;
        if let Some(expected_id) = health.environment_id.as_deref().filter(|s| !s.is_empty()) {
            if redeemed.environment_id != expected_id {
                return Err(anyhow!(
                    "裝置識別碼不符（預期 {expected_id}，實際 {}）",
                    redeemed.environment_id
                ));
            }
        }
        if redeemed.token.trim().is_empty() {
            return Err(anyhow!("主機未回傳有效的授權權杖"));
        }
        api.set_origin_token(url, redeemed.token.clone());
        return Ok((url.clone(), redeemed));
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_accepts_only_remote_hosts_and_daemon_codes() {
        let host = "192.168.1.42:4380";
        let input = parse_remote_pairing(host, " ab12cd34 ").unwrap();
        assert_eq!(input.pairing_code, "AB12CD34");
        assert_eq!(input.host_urls, ["http://192.168.1.42:4380"]);
        for code in ["123456", "1234567G", "123456789"] {
            assert!(parse_remote_pairing(host, code).is_err());
        }
        assert!(parse_remote_pairing("localhost:4380", "AB12CD34").is_err());
    }

    #[test]
    fn parses_qr_links_json_bundles_and_manual_fields() {
        // 1. Standard QR / PWA invite link with hash fragment
        let qr = "https://app.tav.dev/#host=https%3A%2F%2Fdesk.tav.dev&pair=ab12cd34";
        let parsed = parse_pairing_input(qr, None).unwrap();
        assert_eq!(parsed.pairing_code, "AB12CD34");
        assert_eq!(parsed.host_urls[0], "https://desk.tav.dev");

        // 2. Direct LAN QR link
        let lan_qr = "http://192.168.1.42:4380/#host=http%3A%2F%2F192.168.1.42%3A4380&pair=9988aabb";
        let parsed_lan = parse_pairing_input(lan_qr, None).unwrap();
        assert_eq!(parsed_lan.host_urls, vec!["http://192.168.1.42:4380"]);
        assert_eq!(parsed_lan.pairing_code, "9988AABB");

        // 3. JSON PairingBundle
        let bundle = r#"{"environmentId":"env_1","environmentName":"Home PC","urls":["http://127.0.0.1:4380","https://home.tav.dev/"],"pairingCode":"ef567890"}"#;
        let parsed_json = parse_pairing_input(bundle, None).unwrap();
        assert_eq!(parsed_json.pairing_code, "EF567890");
        assert_eq!(parsed_json.name.as_deref(), Some("Home PC"));
        assert_eq!(
            parsed_json.host_urls,
            vec!["http://127.0.0.1:4380", "https://home.tav.dev"]
        );

        // 4. Bare LAN IP defaults to http://, bare domain defaults to https://
        let manual_lan = parse_pairing_input("192.168.50.10:4380", Some("1234abcd")).unwrap();
        assert_eq!(manual_lan.host_urls, vec!["http://192.168.50.10:4380"]);
        assert_eq!(manual_lan.pairing_code, "1234ABCD");

        let manual_wan = parse_pairing_input("work.example.com", Some("beef0001")).unwrap();
        assert_eq!(manual_wan.host_urls, vec!["https://work.example.com"]);
        assert_eq!(manual_wan.pairing_code, "BEEF0001");

        // 5. Rejects userinfo or path injection
        assert!(normalize_host_url("https://user:pass@evil.example.com").is_err());
        assert!(normalize_host_url("https://evil.example.com/subpath").is_err());
    }

    #[test]
    fn persists_paired_hosts_and_strips_tokens_when_keychain_is_used() {
        let dir = std::env::temp_dir().join(format!("tavcode_pair_store_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let mut store = PairedHostStore::default();
        let redeemed = RedeemedPairing {
            environment_id: "env_desk".into(),
            environment_name: "Studio PC".into(),
            token: "secret-tok-1".into(),
            urls: vec![
                "http://127.0.0.1:4380".into(),
                "http://192.168.1.20:4380".into(),
                "https://studio.example.com".into(),
            ],
            version: "0.5.3".into(),
        };
        let host = store.remember_redeemed(&redeemed, "https://studio.example.com", None, false);
        assert_eq!(
            host.urls,
            vec!["https://studio.example.com", "http://192.168.1.20:4380"]
        );

        // Save without disk tokens (Keychain mode)
        store.save(&dir, false).unwrap();
        let loaded_no_tok = PairedHostStore::load(&dir);
        assert_eq!(loaded_no_tok.primary_id.as_deref(), Some("env_desk"));
        assert_eq!(loaded_no_tok.hosts[0].token, None);

        // Save with disk tokens (file fallback mode)
        store.save(&dir, true).unwrap();
        let loaded_with_tok = PairedHostStore::load(&dir);
        assert_eq!(loaded_with_tok.hosts[0].token.as_deref(), Some("secret-tok-1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn redeems_pair_code_and_fails_over_to_backup_url_or_secondary_host() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Spawn Mock Host A (backup URL online, primary URL dead) + Mock Host B
        let listener_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let server_a = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener_a.accept().await else { break };
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /api/health") {
                    r#"{"ok":true,"environmentId":"env_alpha","version":"0.5.3"}"#.to_string()
                } else if req.starts_with("POST /api/peers/redeem") {
                    assert!(req.contains("ABCD1234"), "expected pairingCode in body: {req}");
                    format!(
                        r#"{{"environmentId":"env_alpha","environmentName":"Alpha","token":"tok_alpha","urls":["http://{addr_a}"],"version":"0.5.3"}}"#
                    )
                } else if req.starts_with("GET /api/peers") {
                    assert!(
                        req.to_ascii_lowercase().contains("authorization: bearer tok_alpha"),
                        "expected bearer token: {req}"
                    );
                    r#"{"peers":[]}"#.to_string()
                } else {
                    r#"{"error":"not found"}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let api = ApiClient::new(format!("http://{addr_a}"), None);
        let parsed = parse_pairing_input(&format!("http://{addr_a}"), Some("abcd1234")).unwrap();
        let (connected_url, redeemed) = redeem_pairing_input(&api, &parsed).await.unwrap();
        assert_eq!(connected_url, format!("http://{addr_a}"));
        assert_eq!(redeemed.environment_id, "env_alpha");
        assert_eq!(redeemed.token, "tok_alpha");

        let mut store = PairedHostStore::default();
        store.remember_redeemed(&redeemed, &connected_url, None, true);
        // Inject a dead primary URL ahead of the working backup URL to test URL failover
        store.hosts[0].urls.insert(0, "http://127.0.0.1:1".into());
        store.hosts[0].active_url = Some("http://127.0.0.1:1".into());

        let outcome = store.resolve_active_connection(&api, true).await;
        assert_eq!(
            outcome,
            FailoverOutcome::ConnectedPrimary {
                environment_id: "env_alpha".into(),
                url: format!("http://{addr_a}"),
                switched_url: true,
            }
        );
        drop(server_a);

        // Now make Alpha offline and add Beta online -> should fail over to Beta without overwriting primary_id!
        store.hosts[0].urls = vec!["http://127.0.0.1:1".into()];
        store.hosts[0].active_url = None;

        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((mut sock, _)) = listener_b.accept().await else { break };
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = if req.starts_with("GET /api/health") {
                    ("200 OK", r#"{"ok":true,"environmentId":"env_beta"}"#)
                } else if req.to_ascii_lowercase().contains("authorization: bearer tok_beta") {
                    ("200 OK", r#"{"peers":[]}"#)
                } else {
                    ("401 Unauthorized", r#"{"error":"unauthorized"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        store.hosts.push(PairedHost {
            environment_id: "env_beta".into(),
            name: "Beta Mac".into(),
            urls: vec![format!("http://{addr_b}")],
            active_url: None,
            token: Some("tok_beta".into()),
            direct: true,
            via: None,
        });

        let failover = store.resolve_active_connection(&api, true).await;
        assert_eq!(
            failover,
            FailoverOutcome::FailedOver {
                environment_id: "env_beta".into(),
                name: "Beta Mac".into(),
                url: format!("http://{addr_b}"),
            }
        );
        // Primary preference stays Alpha while active session uses Beta
        assert_eq!(store.primary_id.as_deref(), Some("env_alpha"));
        assert_eq!(store.current_id(), Some("env_beta"));
    }
}
