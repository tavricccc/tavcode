use crate::db::{now_iso, DaemonStore, StoredPeer};
use crate::mcp::access::RemoteCaller;
use crate::protocol::{PairingBundle, APP_VERSION};
use crate::subagent_report::PendingReport;
use crate::tunnel::TunnelManager;
use crate::types::{deserialize_skip_unknown, DriverKind, EnvironmentPeer, RedeemedPairing, DRIVERS_HEADER};
use crate::web_notifications::WebPushPayload;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use futures_util::stream::{FuturesUnordered, StreamExt};
use parking_lot::Mutex;
use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use url::Url;

pub mod group;

pub const DAEMON_VERSION: &str = APP_VERSION;

struct PendingPairCode {
    expires_at_ms: i64,
}

pub struct PeerManager {
    store: Arc<DaemonStore>,
    tunnel: Arc<TunnelManager>,
    group_lock: Mutex<()>,
    port: AtomicU16,
    lan_urls: Mutex<Vec<String>>,
    pair_codes: Mutex<HashMap<String, PendingPairCode>>,
    http: reqwest::Client,
    on_peers_updated: Mutex<Option<Arc<dyn Fn(Vec<EnvironmentPeer>) + Send + Sync>>>,
}

impl PeerManager {
    pub fn new(store: Arc<DaemonStore>, tunnel: Arc<TunnelManager>) -> Self {
        let mut default_headers = reqwest::header::HeaderMap::new();
        default_headers.insert(
            reqwest::header::HeaderName::from_static(DRIVERS_HEADER),
            reqwest::header::HeaderValue::from_static(DriverKind::ALL_HEADER_VALUE),
        );
        let http = reqwest::Client::builder()
            .default_headers(default_headers)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .unwrap_or_default();
        Self {
            store,
            tunnel,
            group_lock: Mutex::new(()),
            port: AtomicU16::new(4380),
            lan_urls: Mutex::new(Vec::new()),
            pair_codes: Mutex::new(HashMap::new()),
            http,
            on_peers_updated: Mutex::new(None),
        }
    }

    pub fn set_on_peers_updated(&self, cb: Arc<dyn Fn(Vec<EnvironmentPeer>) + Send + Sync>) {
        *self.on_peers_updated.lock() = Some(cb);
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    /// Addresses on the same network this device answers on.
    pub fn set_lan_urls(&self, urls: Vec<String>) {
        *self.lan_urls.lock() = urls;
    }

    fn notify(&self) {
        if let Some(cb) = self.on_peers_updated.lock().clone() {
            cb(self.list_peers());
        }
    }

    pub async fn get_local_environment(&self) -> EnvironmentPeer {
        self.get_local_environment_fast()
    }

    pub fn get_local_environment_fast(&self) -> EnvironmentPeer {
        let settings = self.store.get_app_settings();
        let tunnel_running = self.tunnel.is_running_fast();
        let port = self.port.load(Ordering::Relaxed);
        let mut urls = vec![format!("http://127.0.0.1:{port}")];
        // A name left over from a tunnel that was turned off leads nowhere.
        if settings.tunnel_enabled && !settings.tunnel_hostname.is_empty() {
            let host = settings
                .tunnel_hostname
                .trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/');
            if !host.is_empty() {
                urls.push(format!("https://{host}"));
            }
        }
        urls.extend(self.lan_urls.lock().iter().cloned());
        EnvironmentPeer {
            id: self.store.get_environment_id(),
            name: settings.environment_name,
            is_local: true,
            urls,
            active_url: Some(format!("http://127.0.0.1:{port}")),
            status: "online".to_string(),
            version: Some(DAEMON_VERSION.to_string()),
            last_seen_at: Some(now_iso()),
            tunnel_hostname: if settings.tunnel_hostname.is_empty() {
                None
            } else {
                Some(settings.tunnel_hostname)
            },
            tunnel_running,
        }
    }

    pub fn list_peers(&self) -> Vec<EnvironmentPeer> {
        self.store
            .list_peers()
            .into_iter()
            .map(|p| p.peer)
            .collect()
    }

    pub fn get_stored_peer(&self, id_or_name: &str) -> Option<StoredPeer> {
        let lower = id_or_name.to_ascii_lowercase();
        self.store
            .list_peers()
            .into_iter()
            .find(|p| p.peer.id == id_or_name || p.peer.name.to_ascii_lowercase() == lower)
    }

    /// Pairing is mutual, so the other device forgets this one too, unless it was the one that asked.
    pub fn delete_peer(&self, id: &str, tell_peer: bool) -> bool {
        let peer = self.store.get_peer(id);
        let deleted = self.store.delete_peer(id);
        if deleted {
            for key in ["access", "announced", "remoteName", "introductions"] {
                self.store.set_kv(&format!("{key}:{id}"), &"");
            }
            self.notify();
            if let Some((peer, token)) = peer.filter(|_| tell_peer).and_then(|p| Some((p.peer, p.token?))) {
                let (http, local) = (self.http.clone(), self.store.get_environment_id());
                tokio::spawn(async move {
                    for url in reach_order(&peer) {
                        let request = http.delete(format!("{url}/api/peers/{local}?notify=0")).bearer_auth(&token);
                        if request.send().await.is_ok_and(|r| r.status().is_success()) {
                            break;
                        }
                    }
                });
            }
        }
        deleted
    }

    /// Follows a rename on the other device, but keeps a name that was typed here.
    fn follow_name(&self, peer: &mut EnvironmentPeer, name: &str) {
        let key = format!("remoteName:{}", peer.id);
        let known = self.store.get_kv::<String>(&key, String::new());
        if name.is_empty() || known == name {
            return;
        }
        if known == peer.name {
            peer.name = name.to_string();
        }
        self.store.set_kv(&key, &name);
    }

    /// Checks one device, and tells it when this one has a new name or address.
    pub async fn refresh_peer(&self, peer: &StoredPeer) {
        let Some(current) = self.race_peer_health(peer).await else { return };
        let (Some(url), Some(token)) = (current.active_url, peer.token.as_ref()) else { return };
        if let Err(error) = self.sync_group(peer, &url).await {
            if error.status() != Some(reqwest::StatusCode::NOT_FOUND) {
                eprintln!("group sync with {}: {}", peer.peer.id, error.without_url());
            }
        }
        let local = self.get_local_environment_fast();
        let urls: Vec<String> = local.urls.into_iter().filter(|u| !u.contains("127.0.0.1")).collect();
        let key = format!("announced:{}", peer.peer.id);
        let state = format!("{}\n{}", local.name, urls.join("\n"));
        let announced = self.store.get_kv::<String>(&key, String::new());
        // Without an address there is nothing to offer, except to take back an earlier one.
        if announced == state || (urls.is_empty() && announced.is_empty()) {
            return;
        }
        let request = self.http.post(format!("{url}/api/peers/confirm")).bearer_auth(token).json(&json!({
            "id": local.id,
            "name": local.name,
            "urls": urls,
            "token": self.issue_access(&peer.peer.id),
        }));
        if request.send().await.is_ok_and(|r| r.status().is_success()) {
            self.store.set_kv(&key, &state);
        }
    }

    /// Hands a notification to the paired devices, for the phones that are subscribed there.
    pub fn relay_push(&self, payload: &WebPushPayload) {
        for peer in self.store.list_peers() {
            let (Some(url), Some(token)) = (peer.peer.active_url, peer.token) else { continue };
            let request = self.http.post(format!("{url}/api/push/relay")).bearer_auth(token).json(payload);
            tokio::spawn(async move {
                // A device with an older version has no such address. That is fine.
                let _ = request.send().await;
            });
        }
    }

    pub fn issue_access(&self, id: &str) -> String {
        let _guard = self.group_lock.lock();
        let key = format!("access:{id}");
        let existing = self.store.get_kv::<String>(&key, String::new());
        if !existing.is_empty() {
            return existing;
        }
        let mut buf = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut buf);
        let tok = URL_SAFE_NO_PAD.encode(buf);
        self.store.set_kv(&key, &tok);
        tok
    }

    pub fn accept_peer(
        &self,
        id: &str,
        name: &str,
        urls: &[String],
        token: &str,
    ) -> Result<(), String> {
        let valid_id = id.starts_with("env_")
            && id.len() > 4
            && id[4..].bytes().all(|b| b.is_ascii_alphanumeric());
        if !valid_id || id == self.store.get_environment_id() || token.is_empty() {
            return Err("Invalid peer".to_string());
        }
        let clean_urls: Vec<String> = urls
            .iter()
            .filter(|u| is_valid_peer_url(u) && !u.contains("127.0.0.1"))
            .cloned()
            .collect();
        let ts = now_iso();
        let peer = match self.store.get_peer(id) {
            // An update from a paired device. Keep the address in use, it may only be known here.
            Some(StoredPeer { peer: mut known, .. }) => {
                self.follow_name(&mut known, name);
                known.urls = clean_urls;
                if let Some(active) = known.active_url.clone().filter(|url| !known.urls.contains(url)) {
                    known.urls.push(active);
                }
                known
            }
            None => {
                self.store.set_kv(&format!("remoteName:{id}"), &name);
                EnvironmentPeer {
                    id: id.to_string(),
                    name: name.to_string(),
                    is_local: false,
                    urls: clean_urls,
                    active_url: None,
                    status: "offline".to_string(),
                    version: None,
                    last_seen_at: Some(ts.clone()),
                    tunnel_hostname: None,
                    tunnel_running: false,
                }
            }
        };
        self.store.upsert_peer(&StoredPeer {
            peer,
            token: Some(token.to_string()),
            created_at: ts.clone(),
            updated_at: ts,
        });
        self.notify();
        Ok(())
    }

    pub async fn create_pairing_bundle(&self) -> PairingBundle {
        let now_ms = Utc::now().timestamp_millis();
        let mut buf = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut buf);
        let code = hex::encode(buf).to_ascii_uppercase();
        let expires_at = Utc::now() + Duration::minutes(5);
        {
            let mut codes = self.pair_codes.lock();
            codes.retain(|_, v| v.expires_at_ms >= now_ms);
            codes.insert(
                code.clone(),
                PendingPairCode {
                    expires_at_ms: expires_at.timestamp_millis(),
                },
            );
        }
        let env = self.get_local_environment().await;
        PairingBundle {
            environment_id: env.id,
            environment_name: env.name,
            urls: env.urls,
            pairing_code: code,
            expires_at: expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }
    }

    pub async fn redeem_pairing_code(&self, code: &str) -> Result<RedeemedPairing, String> {
        let now_ms = Utc::now().timestamp_millis();
        let normalized = code.trim().to_ascii_uppercase();
        let valid = {
            let mut codes = self.pair_codes.lock();
            codes.retain(|_, v| v.expires_at_ms >= now_ms);
            codes
                .remove(&normalized)
                .map(|e| e.expires_at_ms >= now_ms)
                .unwrap_or(false)
        };
        if !valid {
            return Err("Invalid or expired pairing code".to_string());
        }
        let env = self.get_local_environment().await;
        Ok(RedeemedPairing {
            group_id: Some(self.group().group_id),
            environment_id: env.id,
            environment_name: env.name,
            token: self.store.get_remote_auth_token(),
            urls: env.urls,
            version: DAEMON_VERSION.to_string(),
        })
    }

    pub async fn link_remote_peer(
        &self,
        urls: Vec<String>,
        pairing_code: &str,
        expected_env_id: Option<&str>,
        name_override: Option<&str>,
    ) -> Result<EnvironmentPeer, String> {
        let mut seen = HashSet::new();
        let clean_urls: Vec<String> = urls
            .into_iter()
            .map(|u| {
                let url = u.trim().trim_end_matches('/');
                if url.is_empty() || url.contains("://") { url.to_string() } else { format!("https://{url}") }
            })
            .filter(|u| is_valid_peer_url(u) && seen.insert(u.clone()))
            .collect();
        if clean_urls.is_empty() {
            return Err("請輸入另一台電腦的主機網址".to_string());
        }
        let local = self.get_local_environment().await;

        let mut selected: Option<(String, String)> = None;
        for u in &clean_urls {
            if let Ok(resp) = self.http.get(format!("{u}/api/health")).send().await {
                if resp.status().is_success() {
                    if let Ok(val) = resp.json::<Value>().await {
                        if let Some(env_id) = val.get("environmentId").and_then(|v| v.as_str()) {
                            if !env_id.is_empty()
                                && env_id != local.id
                                && expected_env_id.map(|e| e == env_id).unwrap_or(true)
                            {
                                selected = Some((u.clone(), env_id.to_string()));
                                break;
                            }
                        }
                    }
                }
            }
        }

        let Some((sel_url, sel_env_id)) = selected else {
            return Err("找不到符合的遠端裝置，請確認配對網址".to_string());
        };

        let redeem_resp = self
            .http
            .post(format!("{sel_url}/api/peers/redeem"))
            .json(&json!({ "pairingCode": pairing_code }))
            .send()
            .await
            .map_err(|_| "配對失敗，請確認配對碼是否已過期".to_string())?;
        if !redeem_resp.status().is_success() {
            return Err("配對失敗，請確認配對碼是否已過期".to_string());
        }
        let data: Value = redeem_resp
            .json()
            .await
            .map_err(|_| "配對裝置回傳格式錯誤".to_string())?;
        let env_id = data
            .get("environmentId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let remote_token = data.get("token").and_then(|v| v.as_str()).unwrap_or("");
        if env_id != sel_env_id || remote_token.is_empty() {
            return Err("配對裝置不符".to_string());
        }
        let env_name = data
            .get("environmentName")
            .and_then(|v| v.as_str())
            .unwrap_or("remote");
        let version = data
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");

        let mut merged_urls = vec![sel_url.clone()];
        if let Some(arr) = data.get("urls").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(u) = item.as_str() {
                    if is_valid_peer_url(u) && !u.contains("127.0.0.1") && !merged_urls.contains(&u.to_string()) {
                        merged_urls.push(u.to_string());
                    }
                }
            }
        }

        let confirm_resp = self
            .http
            .post(format!("{sel_url}/api/peers/confirm"))
            .bearer_auth(remote_token)
            .json(&json!({
                "id": local.id,
                "name": local.name,
                "urls": local.urls,
                "token": self.issue_access(env_id),
            }))
            .send()
            .await
            .map_err(|_| "雙向配對失敗，請確認兩台版本並重新產生配對碼".to_string())?;
        if !confirm_resp.status().is_success() {
            return Err("雙向配對失敗，請確認兩台版本並重新產生配對碼".to_string());
        }
        let confirm_data: Value = confirm_resp
            .json()
            .await
            .map_err(|_| "雙向配對回應無效".to_string())?;
        let mutual_token = confirm_data
            .get("token")
            .and_then(|v| v.as_str())
            .unwrap_or(remote_token);

        self.store.set_kv(&format!("remoteName:{env_id}"), &env_name);
        let ts = now_iso();
        let stored = self.store.upsert_peer(&StoredPeer {
            peer: EnvironmentPeer {
                id: env_id.to_string(),
                name: name_override.unwrap_or(env_name).to_string(),
                is_local: false,
                urls: merged_urls,
                active_url: Some(sel_url),
                status: "online".to_string(),
                version: Some(version.to_string()),
                last_seen_at: Some(ts.clone()),
                tunnel_hostname: None,
                tunnel_running: false,
            },
            token: Some(mutual_token.to_string()),
            created_at: ts.clone(),
            updated_at: ts,
        });
        if let Some(url) = &stored.peer.active_url {
            if let Err(error) = self.sync_group(&stored, url).await {
                if error.status() != Some(reqwest::StatusCode::NOT_FOUND) {
                    eprintln!("initial group sync failed: {}", error.without_url());
                }
            }
        }
        self.notify();
        Ok(stored.peer)
    }

    /// The address, version and name, when this device is the one that answers there.
    async fn check_health(&self, url: &str, id: &str) -> Option<(String, Option<String>, String)> {
        let resp = self
            .http
            .get(format!("{url}/api/health"))
            .timeout(std::time::Duration::from_secs(4))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val = resp.json::<Value>().await.ok()?;
        (val.get("environmentId").and_then(|v| v.as_str()) == Some(id)).then(|| {
            let text = |key: &str| val.get(key).and_then(|v| v.as_str()).map(String::from);
            (url.to_string(), text("version"), text("environmentName").unwrap_or_default())
        })
    }

    pub async fn race_peer_health(&self, peer: &StoredPeer) -> Option<EnvironmentPeer> {
        // Keep a working address. Only when it fails, take the first other one to answer.
        let active = peer.peer.active_url.as_deref();
        let mut winner = match active {
            Some(url) => self.check_health(url, &peer.peer.id).await,
            None => None,
        };
        if winner.is_none() {
            let mut checks: FuturesUnordered<_> = peer
                .peer
                .urls
                .iter()
                .filter(|url| Some(url.as_str()) != active)
                .map(|url| self.check_health(url, &peer.peer.id))
                .collect();
            while let Some(result) = checks.next().await {
                if result.is_some() {
                    winner = result;
                    break;
                }
            }
        }
        let current = self.store.get_peer(&peer.peer.id)?;
        if current.token != peer.token || current.peer.urls != peer.peer.urls {
            return Some(current.peer);
        }
        if winner.is_none() && current.peer.status == "offline" && current.peer.active_url.is_none()
        {
            return Some(current.peer);
        }
        let mut next = current.clone();
        if let Some((url, ver, name)) = winner {
            self.follow_name(&mut next.peer, &name);
            next.peer.active_url = Some(url);
            next.peer.status = "online".to_string();
            if ver.is_some() {
                next.peer.version = ver;
            }
            next.peer.last_seen_at = Some(now_iso());
        } else {
            next.peer.active_url = None;
            next.peer.status = "offline".to_string();
        }
        Some(self.store.upsert_peer(&next).peer)
    }

    pub async fn forward_mcp_tool_call(
        &self,
        env_id_or_name: &str,
        tool_name: &str,
        args: &Value,
        caller: Option<&RemoteCaller>,
    ) -> Result<Value, String> {
        let starts_work = matches!(tool_name, "thread_create" | "delegate_task");
        if starts_work && args.get("cwd").and_then(|v| v.as_str()).is_none_or(|c| c.trim().is_empty()) {
            // The caller's folder is on this device, so there is nothing to fall back to.
            return Err("cwd is required for another device: use a folder that exists there".into());
        }
        let peer = self
            .get_stored_peer(env_id_or_name)
            .ok_or_else(|| format!("Remote peer \"{env_id_or_name}\" not found"))?;
        let Some(url) = self.reachable_url(&peer).await else {
            return Err(format!("No reachable URL for peer \"{}\"", peer.peer.name));
        };
        let mut params = json!({ "name": tool_name, "arguments": args });
        if let Some(caller) = caller {
            params["_meta"] = caller.to_meta();
        }
        let mut req = self.http.post(format!("{url}/mcp")).json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": params
        }));
        if let Some(ref tok) = peer.token {
            req = req.bearer_auth(tok);
        }
        let resp = req
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| format!("Peer MCP forwarding failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Peer MCP forwarding failed ({})",
                resp.status().as_u16()
            ));
        }
        let rpc: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid peer MCP response: {e}"))?;
        if let Some(err) = rpc.get("error") {
            let msg = err
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Peer MCP error");
            return Err(msg.to_string());
        }
        Ok(rpc.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn reachable_url(&self, peer: &StoredPeer) -> Option<String> {
        if peer.peer.status == "online" && peer.peer.active_url.is_some() {
            return peer.peer.active_url.clone();
        }
        self.race_peer_health(peer).await?.active_url
    }

    /// Sends queued reports to the devices that delegated the work, for as long as the daemon runs.
    pub async fn deliver_reports(&self, queued: &tokio::sync::Notify) {
        const FIRST_RETRY: std::time::Duration = std::time::Duration::from_secs(2);
        const LAST_RETRY: std::time::Duration = std::time::Duration::from_secs(60);
        let mut retry = FIRST_RETRY;
        loop {
            if self.send_pending_reports().await {
                retry = FIRST_RETRY;
                queued.notified().await;
            } else {
                match tokio::time::timeout(retry, queued.notified()).await {
                    Ok(()) => retry = FIRST_RETRY,
                    Err(_) => retry = (retry * 2).min(LAST_RETRY),
                }
            }
        }
    }

    /// The reports a device holds for this one, after it drops those already `done`.
    /// Needed because that device may have no address to reach this one.
    pub async fn collect_reports(&self, peer: &StoredPeer, done: &[i64]) -> Vec<PendingReport> {
        let (Some(url), Some(token)) = (&peer.peer.active_url, &peer.token) else { return vec![] };
        let request = self
            .http
            .post(format!("{url}/api/peers/{}/reports", self.store.get_environment_id()))
            .bearer_auth(token)
            .json(&json!({ "done": done }));
        #[derive(serde::Deserialize)]
        struct LossyReports(#[serde(deserialize_with = "deserialize_skip_unknown")] Vec<PendingReport>);
        // A device with an older version has no such address. That is fine.
        match request.send().await {
            Ok(r) if r.status().is_success() => {
                r.json::<LossyReports>().await.map(|v| v.0).unwrap_or_default()
            }
            _ => vec![],
        }
    }

    /// Whether nothing is left to send.
    async fn send_pending_reports(&self) -> bool {
        let mut offline = HashSet::new();
        let mut done = true;
        for pending in self.store.list_pending_reports() {
            let device = &pending.target.environment_id;
            let age = DateTime::parse_from_rfc3339(&pending.created_at)
                .map_or(Duration::MAX, |at| Utc::now().signed_duration_since(at));
            let peer = self.store.get_peer(device).filter(|_| age < Duration::days(3));
            let Some((peer, token)) = peer.and_then(|p| Some((p.clone(), p.token?))) else {
                self.store.remove_pending_report(pending.id);
                continue;
            };
            if offline.contains(device) {
                done = false;
                continue;
            }
            let Some(url) = self.reachable_url(&peer).await else {
                offline.insert(device.clone());
                done = false;
                continue;
            };
            let sent = self
                .http
                .post(format!("{url}/api/peers/report"))
                .bearer_auth(token)
                .json(&json!({
                    "environmentId": self.store.get_environment_id(),
                    "parentThreadId": pending.target.thread_id,
                    "report": pending.report,
                }))
                .send()
                .await;
            let finished = match sent.map(|r| r.status().as_u16()) {
                Ok(200..=299 | 404 | 410) => true,
                // The other device has not saved the start of this work yet, or never did.
                Ok(409) => age > Duration::minutes(10),
                Ok(_) => false,
                Err(_) => {
                    offline.insert(device.clone());
                    false
                }
            };
            if finished {
                self.store.remove_pending_report(pending.id);
            } else {
                done = false;
            }
        }
        done
    }
}

/// Every known address, the one in use first.
fn reach_order(peer: &EnvironmentPeer) -> Vec<String> {
    let mut urls: Vec<String> = peer.active_url.iter().cloned().collect();
    urls.extend(peer.urls.iter().filter(|u| Some(*u) != peer.active_url.as_ref()).cloned());
    urls
}

fn is_valid_peer_url(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw) else { return false };
    matches!(u.scheme(), "http" | "https")
        && u.host_str().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && (u.path().is_empty() || u.path() == "/")
}
