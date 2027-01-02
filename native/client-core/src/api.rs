//! Async HTTP client for the tavcode daemon REST API.
//! Supports per-device routing (`base_url`) for multi-device peers and Bearer auth.

use futures_util::stream::{FuturesUnordered, StreamExt};
use crate::protocol::*;
use anyhow::{Context, Result, anyhow};
pub use anyhow::Error as ApiError;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct ApiClient {
    http: Client,
    default_base_url: String,
    /// Per-origin bearer tokens (`scheme://host[:port]` -> token).
    /// Strictly isolated by origin so the local daemon token is NEVER leaked to a remote peer.
    tokens_by_origin: Arc<RwLock<HashMap<String, String>>>,
}

pub fn origin_of(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    Some(parsed.origin().ascii_serialization())
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: DeserializeOwned"))]
struct LossyVec<T>(#[serde(deserialize_with = "deserialize_skip_unknown")] Vec<T>);

impl ApiClient {
    pub fn new(base_url: impl Into<String>, auth_token: Option<String>) -> Self {
        let mut default_headers = reqwest::header::HeaderMap::new();
        default_headers.insert(
            reqwest::header::HeaderName::from_static(DRIVERS_HEADER),
            reqwest::header::HeaderValue::from_static(DriverKind::ALL_HEADER_VALUE),
        );
        let http = Client::builder()
            .default_headers(default_headers)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| Client::new());
        let cleaned = base_url.into().trim_end_matches('/').to_string();
        let mut map = HashMap::new();
        if let (Some(orig), Some(tok)) = (origin_of(&cleaned), auth_token) {
            if !tok.trim().is_empty() {
                map.insert(orig, tok);
            }
        }
        Self {
            http,
            default_base_url: cleaned,
            tokens_by_origin: Arc::new(RwLock::new(map)),
        }
    }

    pub fn set_origin_token(&self, base_url: &str, token: String) {
        if let Some(orig) = origin_of(base_url) {
            if let Ok(mut guard) = self.tokens_by_origin.write() {
                guard.insert(orig, token);
            }
        }
    }

    pub fn remove_origin_token(&self, base_url: &str) {
        if let Some(orig) = origin_of(base_url) {
            if let Ok(mut guard) = self.tokens_by_origin.write() {
                guard.remove(&orig);
            }
        }
    }

    /// Purge all cached origin tokens except the primary origin and the explicitly verified origins.
    pub fn retain_verified_origins(&self, verified_origins: &std::collections::HashSet<String>) {
        let primary = origin_of(&self.default_base_url);
        if let Ok(mut guard) = self.tokens_by_origin.write() {
            guard.retain(|orig, _| {
                primary.as_deref() == Some(orig.as_str()) || verified_origins.contains(orig)
            });
        }
    }

    pub fn token_for_url(&self, target_url: &str) -> Option<String> {
        let orig = origin_of(target_url)?;
        self.tokens_by_origin
            .read()
            .ok()
            .and_then(|g| g.get(&orig).cloned())
    }

    pub fn switch_route(&mut self, url: &str, token: String) {
        self.set_origin_token(url, token);
        self.default_base_url = url.trim_end_matches('/').to_owned();
    }

    pub fn base_url(&self) -> &str {
        &self.default_base_url
    }

    fn resolve_url(&self, path: &str, base_override: Option<&str>) -> Result<String> {
        let base = base_override
            .map(|b| b.trim_end_matches('/'))
            .unwrap_or(&self.default_base_url);
        if base == "offline://device" || base.is_empty() {
            return Err(anyhow!("執行裝置離線"));
        }
        Ok(format!("{base}{path}"))
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str, base: Option<&str>) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self.http.get(&url).header("Accept", "application/json");
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("GET {url}"))?;
        self.parse_response(resp).await
    }

    async fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        base: Option<&str>,
    ) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self
            .http
            .post(&url)
            .header("Accept", "application/json")
            .json(body);
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    async fn post_empty<T: DeserializeOwned>(&self, path: &str, base: Option<&str>) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self.http.post(&url).header("Accept", "application/json");
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    async fn patch_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        base: Option<&str>,
    ) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self
            .http
            .patch(&url)
            .header("Accept", "application/json")
            .json(body);
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("PATCH {url}"))?;
        self.parse_response(resp).await
    }

    async fn delete_json<T: DeserializeOwned>(&self, path: &str, base: Option<&str>) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self.http.delete(&url).header("Accept", "application/json");
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("DELETE {url}"))?;
        self.parse_response(resp).await
    }

    async fn parse_response<T: DeserializeOwned>(&self, resp: reqwest::Response) -> Result<T> {
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(api_status_error(status, &text).into());
        }
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).with_context(|| "Invalid JSON response from daemon")
    }

    pub async fn create_project(&self, path: &str, base: Option<&str>) -> Result<Project> {
        self.post_json("/api/projects", &json!({ "path": path }), base).await
    }

    pub async fn health(&self, base: Option<&str>) -> Result<DaemonHealthResponse> {
        self.get_json("/api/health", base).await
    }

    pub async fn bootstrap(&self, base: Option<&str>) -> Result<BootstrapSnapshot> {
        self.get_json("/api/bootstrap", base).await
    }

    pub async fn list_threads(&self, base: Option<&str>) -> Result<Vec<Thread>> {
        self.get_json::<LossyVec<Thread>>("/api/threads", base)
            .await
            .map(|v| v.0)
    }

    pub async fn search_threads(
        &self,
        query: &str,
        base: Option<&str>,
    ) -> Result<Vec<ThreadSearchMatch>> {
        let path = format!("/api/threads/search?q={}", encode_query(query));
        self.get_json(&path, base).await
    }

    pub async fn queue_auto_resume(
        &self,
        thread_id: &str,
        content: &str,
        attachments: Option<&[AttachmentInput]>,
        reason: Option<&str>,
        resume_at: Option<&str>,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}/auto-resume", encode_segment(thread_id));
        let mut body = json!({
            "content": content,
            "attachments": attachments,
            "reason": reason.unwrap_or("manual"),
        });
        if let Some(ra) = resume_at {
            body["resumeAt"] = json!(ra);
        }
        self.post_json(&path, &body, base).await
    }

    pub async fn change_queue(
        &self, thread_id: &str, event_id: &str, action: &str, content: Option<&str>, base: Option<&str>,
    ) -> Result<()> {
        let path = format!("/api/threads/{}/queue/{}", encode_segment(thread_id), encode_segment(event_id));
        let _: Value = self.patch_json(&path, &json!({"action": action, "content": content}), base).await?;
        Ok(())
    }

    pub async fn change_recovery(
        &self, thread_id: &str, action: &str, version: &str, base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}/auto-resume", encode_segment(thread_id));
        self.patch_json(&path, &json!({"action": action, "version": version}), base).await
    }

    pub async fn withdraw_queued_message(
        &self, thread_id: &str, event_id: &str, base: Option<&str>,
    ) -> Result<WithdrawnMessage> {
        let path = format!("/api/threads/{}/queue/{}", encode_segment(thread_id), encode_segment(event_id));
        self.delete_json(&path, base).await
    }

    pub async fn remove_auto_resume_item(
        &self,
        thread_id: &str,
        item_id: &str,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!(
            "/api/threads/{}/auto-resume/items/{}",
            encode_segment(thread_id),
            encode_segment(item_id)
        );
        self.delete_json(&path, base).await
    }

    pub async fn cancel_auto_resume(
        &self,
        thread_id: &str,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}/auto-resume", encode_segment(thread_id));
        self.delete_json(&path, base).await
    }

    pub async fn trigger_auto_resume_now(
        &self,
        thread_id: &str,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}/auto-resume/now", encode_segment(thread_id));
        self.post_empty(&path, base).await
    }

    /// Reads the quota the conversation waits for. It goes on when there is room again.
    pub async fn check_auto_resume(&self, thread_id: &str, base: Option<&str>) -> Result<Thread> {
        let path = format!("/api/threads/{}/auto-resume/check", encode_segment(thread_id));
        self.post_empty(&path, base).await
    }

    pub async fn create_thread(
        &self,
        input: &CreateThreadInput,
        base: Option<&str>,
    ) -> Result<Thread> {
        self.post_json("/api/threads", input, base).await
    }

    pub async fn update_thread(
        &self,
        thread_id: &str,
        patch: &Value,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}", encode_segment(thread_id));
        self.patch_json(&path, patch, base).await
    }

    pub async fn delete_thread(&self, thread_id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/threads/{}", encode_segment(thread_id));
        self.delete_json(&path, base).await
    }

    pub async fn history_page(
        &self,
        thread_id: &str,
        before: Option<i64>,
        // Makes an older page long enough to have this event.
        reach: Option<i64>,
        base: Option<&str>,
    ) -> Result<HistoryPageResponse> {
        let mut path = format!("/api/threads/{}/history", encode_segment(thread_id));
        if let Some(b) = before {
            path.push_str(&format!("?before={b}"));
            if let Some(seq) = reach {
                path.push_str(&format!("&reach={seq}"));
            }
        }
        self.get_json(&path, base).await
    }

    pub async fn get_thread_events(
        &self,
        thread_id: &str,
        after_seq: Option<i64>,
        base: Option<&str>,
    ) -> Result<Vec<ThreadEvent>> {
        let mut path = format!("/api/threads/{}/events", encode_segment(thread_id));
        if let Some(s) = after_seq {
            path.push_str(&format!("?afterSeq={s}"));
        }
        let val: Value = self.get_json(&path, base).await?;
        if val.is_array() {
            Ok(serde_json::from_value(val)?)
        } else if let Some(ev) = val.get("events") {
            Ok(serde_json::from_value(ev.clone())?)
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn send_message(
        &self,
        thread_id: &str,
        input: &SendMessageInput,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/threads/{}/messages", encode_segment(thread_id));
        self.post_json(&path, input, base).await
    }

    pub async fn stop_thread(&self, thread_id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/threads/{}/stop", encode_segment(thread_id));
        self.post_empty(&path, base).await
    }

    pub async fn stop_background_task(&self, thread_id: &str, task_id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!(
            "/api/threads/{}/background-tasks/{}/stop",
            encode_segment(thread_id),
            encode_segment(task_id)
        );
        self.post_empty(&path, base).await
    }

    pub async fn approve(
        &self,
        thread_id: &str,
        decision: &ApprovalDecisionInput,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/threads/{}/approve", encode_segment(thread_id));
        self.post_json(&path, decision, base).await
    }

    pub async fn answer_form(
        &self,
        thread_id: &str,
        reply: &FormReply,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/threads/{}/form", encode_segment(thread_id));
        self.post_json(&path, reply, base).await
    }

    pub async fn submit_secret(
        &self,
        thread_id: &str,
        input: &SecretSubmissionInput,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/threads/{}/secret", encode_segment(thread_id));
        self.post_json(&path, input, base).await
    }

    pub async fn upload_temp_file(
        &self,
        name: &str,
        mime_type: &str,
        bytes: Vec<u8>,
        base: Option<&str>,
        on_progress: impl Fn(u8) + Send + 'static,
    ) -> Result<UploadTempResponse> {
        let path = format!(
            "/api/uploads/temp?name={}&mimeType={}",
            encode_query(name),
            encode_query(mime_type)
        );
        let url = self.resolve_url(&path, base)?;
        let mut req = self
            .http
            .post(&url)
            .timeout(FILE_TIMEOUT)
            .header("Accept", "application/json")
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", bytes.len())
            .body(reqwest::Body::wrap_stream(in_steps(bytes, on_progress)));
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    /// Streams an attachment directly from disk in 64 KiB chunks without loading the whole file
    /// into RAM (critical for mobile devices uploading photos or videos).
    pub async fn upload_temp_file_from_path(
        &self,
        file_path: &std::path::Path,
        name: &str,
        mime_type: &str,
        base: Option<&str>,
        on_progress: impl Fn(u8) + Send + 'static,
    ) -> Result<UploadTempResponse> {
        use tokio::io::AsyncReadExt;

        let meta = tokio::fs::metadata(file_path)
            .await
            .with_context(|| format!("無法讀取檔案資訊：{}", file_path.display()))?;
        let total_len = meta.len();
        let file = tokio::fs::File::open(file_path)
            .await
            .with_context(|| format!("無法開啟檔案：{}", file_path.display()))?;

        let path = format!(
            "/api/uploads/temp?name={}&mimeType={}",
            encode_query(name),
            encode_query(mime_type)
        );
        let url = self.resolve_url(&path, base)?;
        on_progress(0);
        let stream = futures_util::stream::unfold(
            (file, 0u64, 0u8, on_progress),
            move |(mut f, mut sent, mut last_pct, cb)| async move {
                let mut buf = vec![0u8; 64 * 1024];
                match f.read(&mut buf).await {
                    Ok(0) => None,
                    Ok(n) => {
                        buf.truncate(n);
                        sent += n as u64;
                        let pct = if total_len == 0 {
                            100
                        } else {
                            ((sent.saturating_mul(100)) / total_len).min(100) as u8
                        };
                        if pct != last_pct {
                            last_pct = pct;
                            cb(pct);
                        }
                        Some((Ok::<Vec<u8>, std::io::Error>(buf), (f, sent, last_pct, cb)))
                    }
                    Err(e) => Some((Err(e), (f, sent, last_pct, cb))),
                }
            },
        );
        let mut req = self
            .http
            .post(&url)
            .timeout(FILE_TIMEOUT)
            .header("Accept", "application/json")
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", total_len)
            .body(reqwest::Body::wrap_stream(stream));
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    pub async fn create_instance(
        &self,
        input: &CreateInstanceInput,
        base: Option<&str>,
    ) -> Result<ProviderInstance> {
        self.post_json("/api/instances", input, base).await
    }

    pub async fn generate_pair_code(&self) -> Result<PairingBundle> {
        self.generate_pair_code_for(None).await
    }

    pub async fn generate_pair_code_for(&self, base: Option<&str>) -> Result<PairingBundle> {
        self.post_empty("/api/peers/pair-code", base).await
    }

    /// Redeems a pairing code against a daemon host (`POST /api/peers/redeem`).
    pub async fn redeem_pair_code(
        &self,
        pairing_code: &str,
        base: Option<&str>,
    ) -> Result<RedeemedPairing> {
        self.post_json(
            "/api/peers/redeem",
            &json!({ "pairingCode": pairing_code.trim(), "mobile": true }),
            base,
        )
        .await
    }

    /// Verifies that the stored origin token for `base_url` is accepted by the host.
    /// Returns `Ok(true)` on 2xx, `Ok(false)` on 401/403, and `Err` on transport/5xx failure.
    pub async fn verify_host_auth(&self, base_url: &str) -> Result<bool> {
        let url = self.resolve_url("/api/peers", Some(base_url))?;
        let mut req = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(6));
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status == reqwest::StatusCode::UNAUTHORIZED
            || status == reqwest::StatusCode::FORBIDDEN
        {
            Ok(false)
        } else {
            Err(anyhow!("主機驗證回應 {status}"))
        }
    }

    pub async fn get_peer_connections(&self) -> Result<Vec<PeerConnectionGrant>> {
        self.get_json("/api/peers/connections", None).await
    }

    /// Probe a peer URL via `/api/health` WITHOUT sending any Bearer credentials and verify
    /// its `environmentId` matches `expected_env_id` before any token is ever attached.
    pub async fn probe_peer_url(&self, expected_env_id: &str, url: &str) -> Result<String> {
        let cleaned = url.trim().trim_end_matches('/').to_string();
        if !self.matches_host(expected_env_id, &cleaned).await? {
            return Err(anyhow!("裝置識別碼不符"));
        }
        Ok(cleaned)
    }

    pub async fn matches_host(&self, expected_env_id: &str, cleaned: &str) -> Result<bool> {
        let health_url = format!("{cleaned}/api/health");
        let resp = self
            .http
            .get(&health_url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .with_context(|| format!("GET {health_url}"))?;
        let health: DaemonHealthResponse = self.parse_response(resp).await?;
        Ok(health.ok && !expected_env_id.is_empty()
            && health.environment_id.as_deref() == Some(expected_env_id))
    }

    /// Keeps the preferred address while it works, else takes the first other one to answer.
    pub async fn find_peer_url<'a>(
        &self,
        env_id: &str,
        preferred: Option<&'a String>,
        others: impl IntoIterator<Item = &'a String>,
    ) -> Option<String> {
        let mut probes: FuturesUnordered<_> = preferred.into_iter().chain(others).map(|url| async move {
            if !crate::pairing::direct_route(url) {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            self.probe_peer_url(env_id, url).await
        }).collect();
        while let Some(result) = probes.next().await {
            if let Ok(url) = result {
                return Some(url);
            }
        }
        None
    }

    /// `typed` asks for an error instead of the home folder when there is no such folder.
    pub async fn browse_dirs(&self, dir: &str, typed: bool, base: Option<&str>) -> Result<DirListing> {
        let query: String = url::form_urlencoded::byte_serialize(dir.as_bytes()).collect();
        let strict = if typed { "&strict=true" } else { "" };
        self.get_json(&format!("/api/fs/browse?dir={query}{strict}"), base).await
    }

    pub async fn create_folder(&self, parent: &str, name: &str, base: Option<&str>) -> Result<DirListing> {
        self.post_json("/api/fs/folder", &json!({ "parent": parent, "name": name }), base).await
    }

    pub async fn link_peer(
        &self,
        peer_url: Option<&str>,
        pairing_code: &str,
        name: Option<&str>,
    ) -> Result<EnvironmentPeer> {
        let mut body = json!({
            "pairingCode": pairing_code,
        });
        if let Some(u) = peer_url.map(str::trim).filter(|s| !s.is_empty()) {
            body["url"] = json!(u);
        }
        if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
            body["name"] = json!(n);
        }
        self.post_json("/api/peers/link", &body, None).await
    }

    pub async fn list_peers(&self, base: Option<&str>) -> Result<Vec<EnvironmentPeer>> {
        let val: Value = self.get_json("/api/peers", base).await?;
        if val.is_array() {
            Ok(serde_json::from_value(val)?)
        } else if let Some(peers) = val.get("peers") {
            Ok(serde_json::from_value(peers.clone())?)
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn group_members(&self) -> Result<GroupMembers> {
        self.get_json("/api/group", None).await
    }

    pub async fn leave_group(&self) -> Result<Value> {
        self.delete_json("/api/group", None).await
    }

    pub async fn delete_peer(&self, peer_id: &str) -> Result<Value> {
        if peer_id.starts_with("mobile_") {
            return self.delete_json(&format!("/api/group/members/{}", encode_segment(peer_id)), None).await;
        }
        let path = format!("/api/peers/{}", encode_segment(peer_id));
        self.delete_json(&path, None).await
    }

    pub async fn restart_tunnel(&self) -> Result<TunnelRestartResponse> {
        self.post_empty("/api/tunnel/restart", None).await
    }

    pub async fn get_maintenance_stats(&self, base: Option<&str>) -> Result<MaintenanceStats> {
        self.get_json("/api/maintenance/stats", base).await
    }

    pub async fn run_maintenance_cleanup(
        &self,
        close_idle_agents: bool,
        clean_temp_uploads: bool,
        base: Option<&str>,
    ) -> Result<MaintenanceCleanupResult> {
        self.post_json(
            "/api/maintenance/cleanup",
            &json!({
                "closeIdleAgents": close_idle_agents,
                "cleanTempUploads": clean_temp_uploads,
            }),
            base,
        )
        .await
    }

    pub async fn transcribe_voice(
        &self,
        audio_base64: &str,
        mime_type: &str,
        allow_empty: bool,
        base: Option<&str>,
    ) -> Result<String> {
        let val: Value = self
            .post_json(
                "/api/voice/transcribe",
                &json!({ "audioBase64": audio_base64, "mimeType": mime_type, "allowEmpty": allow_empty }),
                base,
            )
            .await?;
        Ok(val
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string())
    }

    pub async fn organize_thread(
        &self,
        thread_id: &str,
        action: &str,
        title: Option<&str>,
        base: Option<&str>,
    ) -> Result<Thread> {
        let path = format!("/api/threads/{}/organize", encode_segment(thread_id));
        let body = if let Some(t) = title {
            json!({ "action": action, "title": t })
        } else {
            json!({ "action": action })
        };
        self.post_json(&path, &body, base).await
    }

    // --- Diff & Files & Quick Look ---

    pub async fn get_diff(
        &self,
        thread_id: &str,
        base: Option<&str>,
    ) -> Result<Vec<DiffFileSummary>> {
        let path = format!("/api/threads/{}/diff", encode_segment(thread_id));
        let val: Value = self.get_json(&path, base).await?;
        if val.is_array() {
            Ok(serde_json::from_value(val)?)
        } else if let Some(files) = val.get("files") {
            Ok(serde_json::from_value(files.clone())?)
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn get_diff_file(
        &self,
        thread_id: &str,
        file_path: &str,
        base: Option<&str>,
    ) -> Result<FileDiffResponse> {
        let path = format!(
            "/api/threads/{}/diff/file?path={}",
            encode_segment(thread_id),
            encode_query(file_path)
        );
        self.get_json(&path, base).await
    }

    pub async fn list_files(
        &self,
        thread_id: &str,
        dir: Option<&str>,
        base: Option<&str>,
    ) -> Result<Vec<FileEntry>> {
        let mut path = format!("/api/threads/{}/files", encode_segment(thread_id));
        if let Some(d) = dir {
            if !d.is_empty() {
                path.push_str(&format!("?dir={}", encode_query(d)));
            }
        }
        let val: Value = self.get_json(&path, base).await?;
        if val.is_array() {
            Ok(serde_json::from_value(val)?)
        } else if let Some(entries) = val.get("entries") {
            Ok(serde_json::from_value(entries.clone())?)
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn inspect_entry(
        &self,
        thread_id: &str,
        event_id: Option<&str>,
        file_path: &str,
        subpath: Option<&str>,
        base: Option<&str>,
    ) -> Result<ThreadEntryResponse> {
        let mut endpoint = if let Some(eid) = event_id {
            format!(
                "/api/threads/{}/messages/{}/entry?path={}",
                encode_segment(thread_id),
                encode_segment(eid),
                encode_query(file_path)
            )
        } else {
            format!(
                "/api/threads/{}/entry?path={}",
                encode_segment(thread_id),
                encode_query(file_path)
            )
        };
        if let Some(sub) = subpath {
            if !sub.is_empty() {
                endpoint.push_str(&format!("&subpath={}", encode_query(sub)));
            }
        }
        self.get_json(&endpoint, base).await
    }

    /// Fetch raw file bytes from either the message-verified endpoint (when `event_id` is known)
    /// or the workspace raw endpoint, supporting `path` + `subpath` for anchored folder drill-down.
    pub async fn get_file_bytes(
        &self,
        thread_id: &str,
        event_id: Option<&str>,
        file_path: &str,
        subpath: Option<&str>,
        base: Option<&str>,
        on_progress: impl Fn(u8) + Send,
    ) -> Result<(Vec<u8>, String)> {
        let mut endpoint = if let Some(eid) = event_id {
            format!(
                "/api/threads/{}/messages/{}/file?path={}",
                encode_segment(thread_id),
                encode_segment(eid),
                encode_query(file_path)
            )
        } else {
            format!(
                "/api/threads/{}/file/raw?path={}",
                encode_segment(thread_id),
                encode_query(file_path)
            )
        };
        if let Some(sub) = subpath {
            if !sub.is_empty() {
                endpoint.push_str(&format!("&subpath={}", encode_query(sub)));
            }
        }
        let url = self.resolve_url(&endpoint, base)?;
        let mut req = self.http.get(&url).timeout(FILE_TIMEOUT);
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                if let Some(msg) = v
                    .get("error")
                    .or_else(|| v.get("message"))
                    .and_then(|m| m.as_str())
                {
                    return Err(ApiStatusError {
                        status: status.as_u16(),
                        message: Some(msg.to_owned()),
                        display: msg.to_owned(),
                    }
                    .into());
                }
            }
            let display = format!("讀取檔案失敗 ({status})");
            return Err(ApiStatusError {
                status: status.as_u16(),
                message: Some(display.clone()),
                display,
            }
            .into());
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        Ok((read_in_steps(resp, on_progress).await?, content_type))
    }

    // --- Providers, Runtimes, Tools, Usage, Processes, Settings ---

    pub async fn list_instances(&self, base: Option<&str>) -> Result<Vec<ProviderInstance>> {
        self.get_json::<LossyVec<ProviderInstance>>("/api/instances", base)
            .await
            .map(|v| v.0)
    }

    pub async fn get_instance_storage(
        &self,
        id: &str,
        base: Option<&str>,
    ) -> Result<Vec<StorageLocation>> {
        let path = format!("/api/instances/{}/storage", encode_segment(id));
        self.get_json(&path, base).await
    }

    pub async fn refresh_instance(&self, id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/instances/{}/refresh", encode_segment(id));
        self.post_empty(&path, base).await
    }

    pub async fn list_tools(&self, base: Option<&str>) -> Result<Vec<ToolInfo>> {
        self.get_json("/api/tools", base).await
    }

    pub async fn install_tool(&self, id: &str, base: Option<&str>) -> Result<Vec<ToolInfo>> {
        let path = format!("/api/tools/{}/install", encode_segment(id));
        self.post_empty(&path, base).await
    }

    pub async fn list_runtimes(&self, base: Option<&str>) -> Result<Vec<AcpRuntimeInfo>> {
        self.get_json::<LossyVec<AcpRuntimeInfo>>("/api/runtimes", base)
            .await
            .map(|v| v.0)
    }

    pub async fn list_processes(&self, base: Option<&str>) -> Result<Vec<TrackedProcess>> {
        self.get_json("/api/processes", base).await
    }

    pub async fn get_settings(&self, base: Option<&str>) -> Result<AppSettings> {
        self.get_json("/api/settings", base).await
    }

    pub async fn update_instance(
        &self,
        id: &str,
        patch: &UpdateInstanceInput,
        base: Option<&str>,
    ) -> Result<ProviderInstance> {
        let path = format!("/api/instances/{}", encode_segment(id));
        self.patch_json(&path, patch, base).await
    }

    pub async fn delete_instance(&self, id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/instances/{}", encode_segment(id));
        self.delete_json(&path, base).await
    }

    pub async fn login_instance(&self, id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/instances/{}/login", encode_segment(id));
        self.post_empty(&path, base).await
    }

    pub async fn discover_models(
        &self,
        id: &str,
        cwd: &str,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/instances/{}/models", encode_segment(id));
        self.post_json(&path, &json!({ "cwd": cwd }), base).await
    }

    pub async fn check_runtime(
        &self,
        driver: DriverKind,
        base: Option<&str>,
    ) -> Result<AcpRuntimeInfo> {
        let path = format!("/api/runtimes/{}/check", driver.as_str());
        self.post_empty(&path, base).await
    }

    pub async fn update_runtime_with_options(
        &self,
        driver: DriverKind,
        install_node: bool,
        background: bool,
        base: Option<&str>,
    ) -> Result<AcpRuntimeInfo> {
        let mut params = Vec::new();
        if install_node {
            params.push("installNode=true");
        }
        if background {
            params.push("background=true");
        }
        let path = if params.is_empty() {
            format!("/api/runtimes/{}/update", driver.as_str())
        } else {
            format!("/api/runtimes/{}/update?{}", driver.as_str(), params.join("&"))
        };
        self.post_empty(&path, base).await
    }

    pub async fn patch_runtime(
        &self,
        driver: DriverKind,
        custom_binary_path: Option<String>,
        base: Option<&str>,
    ) -> Result<AcpRuntimeInfo> {
        let path = format!("/api/runtimes/{}", driver.as_str());
        self.patch_json(&path, &json!({ "customBinaryPath": custom_binary_path }), base)
            .await
    }

    pub async fn refresh_usage(&self, base: Option<&str>) -> Result<Vec<ProviderUsageSnapshot>> {
        self.post_empty::<LossyVec<ProviderUsageSnapshot>>("/api/usage/refresh", base)
            .await
            .map(|v| v.0)
    }

    /// For a view that opened: the service only reads again what is a few minutes old.
    pub async fn refresh_old_usage(&self, base: Option<&str>) -> Result<Vec<ProviderUsageSnapshot>> {
        self.post_empty::<LossyVec<ProviderUsageSnapshot>>("/api/usage/refresh?automatic=true", base)
            .await
            .map(|v| v.0)
    }

    pub async fn token_usage(&self, days: u32, base: Option<&str>) -> Result<TokenUsageReport> {
        self.get_json(&format!("/api/usage/tokens?days={days}"), base).await
    }

    /// Reads new conversation logs first; the very first read of a long history takes a while.
    pub async fn refresh_token_usage(
        &self,
        days: u32,
        base: Option<&str>,
    ) -> Result<TokenUsageReport> {
        let url = self.resolve_url(&format!("/api/usage/tokens/refresh?days={days}"), base)?;
        let mut req = self.http.post(&url).timeout(Duration::from_secs(180));
        if let Some(tok) = self.token_for_url(&url) {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    pub async fn kill_process(&self, id: &str, base: Option<&str>) -> Result<Value> {
        let path = format!("/api/processes/{}/kill", encode_segment(id));
        self.post_empty(&path, base).await
    }

    pub async fn kill_orphan_processes(&self, base: Option<&str>) -> Result<Value> {
        self.post_empty("/api/processes/kill-orphans", base).await
    }

    pub async fn patch_settings(&self, patch: &Value, base: Option<&str>) -> Result<AppSettings> {
        self.patch_json("/api/settings", patch, base).await
    }

    pub async fn list_themes(&self, base: Option<&str>) -> Result<Vec<Value>> {
        self.get_json("/api/themes", base).await
    }

    /// A picture of a web page, always from this computer's own daemon.
    pub async fn html_preview(
        &self,
        html: &str,
        width: u32,
        scale: f32,
        dark: bool,
        plain: bool,
    ) -> Result<HtmlPicture> {
        let body = json!({ "html": html, "width": width, "scale": scale, "dark": dark, "plain": plain });
        self.post_json("/api/html-preview", &body, None).await
    }

    pub async fn delete_theme(&self, id: &str) -> Result<Value> {
        self.delete_json(&format!("/api/themes/{}", encode_segment(id)), None).await
    }

    pub async fn import_theme(&self, id: &str, theme: &ThemeJsonV1) -> Result<Value> {
        self.post_json("/api/themes/import", &json!({ "id": id, "theme": theme }), None)
            .await
    }

    pub async fn shutdown(&self, for_update: bool) -> Result<Value> {
        let path = if for_update {
            "/api/shutdown?forUpdate=1"
        } else {
            "/api/shutdown"
        };
        self.post_empty(path, None).await
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct HtmlPicture {
    /// PNG as base64. None when this computer has no browser to draw with.
    pub png: Option<String>,
    pub document: Option<String>,
}

pub fn build_ws_url(base_url: &str) -> Result<String> {
    let mut parsed = Url::parse(base_url).with_context(|| format!("Invalid daemon URL {base_url}"))?;
    let scheme = if parsed.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    parsed
        .set_scheme(scheme)
        .map_err(|_| anyhow!("Failed to set WebSocket scheme"))?;
    parsed.set_path("/ws");
    {
        let mut pairs = parsed.query_pairs_mut();
        pairs.clear();
        pairs.append_pair("subscriptions", "explicit");
    }
    Ok(parsed.to_string())
}

/// A large file over a slow connection takes far longer than any other request.
const FILE_TIMEOUT: Duration = Duration::from_secs(600);

/// Reads an answer and tells how much of it is here, when its size is known.
async fn read_in_steps(mut resp: reqwest::Response, on_progress: impl Fn(u8) + Send) -> Result<Vec<u8>> {
    let total = resp.content_length().unwrap_or(0);
    let (mut bytes, mut told) = (Vec::new(), 0);
    while let Some(chunk) = resp.chunk().await? {
        bytes.extend_from_slice(&chunk);
        let percent = (bytes.len() as u64 * 100).checked_div(total).unwrap_or(0).min(100) as u8;
        if percent > told {
            told = percent;
            on_progress(percent);
        }
    }
    Ok(bytes)
}

/// Hands out a file in pieces and tells how much is gone. The answer still has to arrive after the
/// last piece, so this stops at 99.
fn in_steps(
    bytes: Vec<u8>,
    on_progress: impl Fn(u8) + Send + 'static,
) -> impl futures_util::Stream<Item = std::io::Result<Vec<u8>>> + Send + 'static {
    const STEP: usize = 128 * 1024;
    let mut told = 0;
    futures_util::stream::iter((0..bytes.len().div_ceil(STEP)).map(move |i| {
        let start = i * STEP;
        let percent = (start * 100 / bytes.len()).min(99) as u8;
        if percent > told {
            told = percent;
            on_progress(percent);
        }
        Ok(bytes[start..(start + STEP).min(bytes.len())].to_vec())
    }))
}

/// A non-2xx HTTP answer from the daemon, carrying its status code and optional explanation
/// while keeping the exact display wording callers expect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiStatusError {
    pub status: u16,
    pub message: Option<String>,
    display: String,
}

impl ApiStatusError {
    pub fn is_gateway(&self) -> bool {
        matches!(self.status, 502..=504 | 520..=530)
    }
}

impl std::fmt::Display for ApiStatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for ApiStatusError {}

fn api_status_error(status: reqwest::StatusCode, text: &str) -> ApiStatusError {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(msg) = v
            .get("error")
            .or_else(|| v.get("message"))
            .and_then(|m| m.as_str())
        {
            return ApiStatusError {
                status: status.as_u16(),
                message: Some(msg.to_owned()),
                display: msg.to_owned(),
            };
        }
    }
    if !text.trim_start().starts_with('<') && !text.trim().is_empty() {
        let snippet: String = text.chars().take(200).collect();
        return ApiStatusError {
            status: status.as_u16(),
            message: Some(snippet.clone()),
            display: format!("{status}: {snippet}"),
        };
    }
    ApiStatusError {
        status: status.as_u16(),
        message: None,
        display: status.to_string(),
    }
}

/// Classified transport or HTTP status failure from [`ApiClient`], so callers outside
/// `tavcode-client-core` do not need to depend on `reqwest` directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiErrorKind {
    Status { status: u16, message: Option<String> },
    TimedOut,
    Unreachable(String),
    Dropped(String),
    Other(String),
}

/// Classifies an [`ApiClient`] error for mapping into UI/wire errors.
pub fn classify_error(error: &anyhow::Error) -> ApiErrorKind {
    for cause in error.chain() {
        if let Some(status_err) = cause.downcast_ref::<ApiStatusError>() {
            return ApiErrorKind::Status {
                status: status_err.status,
                message: status_err.message.clone(),
            };
        }
        if let Some(req_err) = cause.downcast_ref::<reqwest::Error>() {
            if req_err.is_timeout() {
                return ApiErrorKind::TimedOut;
            }
            if req_err.is_connect() {
                return ApiErrorKind::Unreachable(req_err.to_string());
            }
            if req_err.is_body() || req_err.is_decode() {
                return ApiErrorKind::Dropped(req_err.to_string());
            }
            return ApiErrorKind::Unreachable(req_err.to_string());
        }
    }
    if is_unreachable(error) {
        return ApiErrorKind::Unreachable(error.to_string());
    }
    ApiErrorKind::Other(error.to_string())
}

/// Whether a request failed on its way, so the same request can work a moment later.
pub fn is_unreachable(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<reqwest::Error>()
            || cause
                .downcast_ref::<ApiStatusError>()
                .is_some_and(|e| e.is_gateway() && e.message.is_none())
    })
}

#[test]
fn only_failures_on_the_way_are_unreachable() {
    let gateway = anyhow::Error::from(api_status_error(reqwest::StatusCode::BAD_GATEWAY, "<html>bad gateway</html>"));
    assert!(is_unreachable(&gateway.context("GET /api/threads")));
    let request = Client::new().get("not a url").build().unwrap_err();
    assert!(is_unreachable(&anyhow::Error::from(request).context("GET /api/threads")));
    let not_found = anyhow::Error::from(api_status_error(
        reqwest::StatusCode::NOT_FOUND,
        r#"{"error":"Thread not found"}"#,
    ));
    assert!(!is_unreachable(&not_found));
    assert_eq!(not_found.to_string(), "Thread not found");
    let status = not_found.downcast_ref::<ApiStatusError>().unwrap();
    assert_eq!((status.status, status.message.as_deref()), (404, Some("Thread not found")));
    let plain = api_status_error(reqwest::StatusCode::BAD_REQUEST, "bad input");
    assert_eq!(plain.to_string(), "400 Bad Request: bad input");
    let empty_gateway = api_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "");
    assert_eq!(empty_gateway.to_string(), "503 Service Unavailable");
}

pub fn encode_segment(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn encode_query(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[cfg(test)]
#[tokio::test]
async fn an_upload_arrives_whole_and_tells_its_progress() {
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let sent: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let size = sent.len();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (mut got, mut chunk) = (Vec::new(), vec![0; 64 * 1024]);
        let head = loop {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "closed early");
            got.extend_from_slice(&chunk[..n]);
            if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                if got.len() >= end + 4 + size {
                    break end + 4;
                }
            }
        };
        let body = r#"{"files":[{"name":"a.bin","mimeType":"application/octet-stream","path":"C:/tmp/a.bin"}]}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(answer.as_bytes()).await.unwrap();
        (String::from_utf8_lossy(&got[..head]).to_lowercase(), got[head..].to_vec())
    });

    let told = Arc::new(Mutex::new(Vec::new()));
    let tell = told.clone();
    let answer = ApiClient::new(format!("http://{address}"), None)
        .upload_temp_file("a.bin", "application/octet-stream", sent.clone(), None, move |p| tell.lock().unwrap().push(p))
        .await
        .unwrap();
    let (head, got) = server.await.unwrap();
    assert_eq!(answer.files[0].path, "C:/tmp/a.bin");
    assert!(head.contains(&format!("content-length: {size}")) && !head.contains("chunked"), "{head}");
    assert!(got == sent);
    let told = told.lock().unwrap();
    assert!(told.len() > 3 && told.is_sorted() && *told.last().unwrap() <= 99, "{told:?}");
}

#[cfg(test)]
#[tokio::test]
async fn a_download_tells_its_progress_and_fails_when_cut_off() {
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const SIZE: usize = 700_000;
    for sent in [SIZE, SIZE / 2] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 4096]).await.unwrap();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\n\r\n");
            socket.write_all(head.as_bytes()).await.unwrap();
            for piece in vec![7u8; sent].chunks(50_000) {
                socket.write_all(piece).await.unwrap();
            }
        });
        let told = Mutex::new(Vec::new());
        let got = ApiClient::new(format!("http://{address}"), None)
            .get_file_bytes("t", None, "a.bin", None, None, |p| told.lock().unwrap().push(p))
            .await;
        let told = told.into_inner().unwrap();
        assert!(told.len() > 3 && told.is_sorted(), "{told:?}");
        if sent == SIZE {
            assert_eq!((got.unwrap().0.len(), told.last()), (SIZE, Some(&100)));
        } else {
            assert!(got.is_err() && *told.last().unwrap() <= 50);
        }
    }
}
