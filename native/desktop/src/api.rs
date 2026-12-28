//! Async HTTP client for the tavcode daemon REST API.
//! Supports per-device routing (`base_url`) for multi-device peers and Bearer auth.

use crate::protocol::*;
use anyhow::{Context, Result, anyhow};
use reqwest::Client;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct ApiClient {
    http: Client,
    default_base_url: String,
    auth_token: Option<String>,
}

impl ApiClient {
    pub fn new(base_url: impl Into<String>, auth_token: Option<String>) -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| Client::new());
        let cleaned = base_url.into().trim_end_matches('/').to_string();
        Self {
            http,
            default_base_url: cleaned,
            auth_token,
        }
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
        if let Some(tok) = &self.auth_token {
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
        if let Some(tok) = &self.auth_token {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        self.parse_response(resp).await
    }

    async fn post_empty<T: DeserializeOwned>(&self, path: &str, base: Option<&str>) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self.http.post(&url).header("Accept", "application/json");
        if let Some(tok) = &self.auth_token {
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
        if let Some(tok) = &self.auth_token {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("PATCH {url}"))?;
        self.parse_response(resp).await
    }

    async fn delete_json<T: DeserializeOwned>(&self, path: &str, base: Option<&str>) -> Result<T> {
        let url = self.resolve_url(path, base)?;
        let mut req = self.http.delete(&url).header("Accept", "application/json");
        if let Some(tok) = &self.auth_token {
            req = req.bearer_auth(tok);
        }
        let resp = req.send().await.with_context(|| format!("DELETE {url}"))?;
        self.parse_response(resp).await
    }

    async fn parse_response<T: DeserializeOwned>(&self, resp: reqwest::Response) -> Result<T> {
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                if let Some(msg) = v
                    .get("error")
                    .or_else(|| v.get("message"))
                    .and_then(|m| m.as_str())
                {
                    return Err(anyhow!("{msg}"));
                }
            }
            if !text.trim_start().starts_with('<') && !text.trim().is_empty() {
                let snippet: String = text.chars().take(200).collect();
                return Err(anyhow!("{status}: {snippet}"));
            }
            return Err(anyhow!("{status}"));
        }
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).with_context(|| "Invalid JSON response from daemon")
    }

    pub async fn health(&self, base: Option<&str>) -> Result<DaemonHealthResponse> {
        self.get_json("/api/health", base).await
    }

    pub async fn bootstrap(&self, base: Option<&str>) -> Result<BootstrapSnapshot> {
        self.get_json("/api/bootstrap", base).await
    }

    pub async fn list_threads(&self, base: Option<&str>) -> Result<Vec<Thread>> {
        self.get_json("/api/threads", base).await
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
        base: Option<&str>,
    ) -> Result<HistoryPageResponse> {
        let mut path = format!("/api/threads/{}/history", encode_segment(thread_id));
        if let Some(b) = before {
            path.push_str(&format!("?before={b}"));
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

    pub async fn approve(
        &self,
        thread_id: &str,
        decision: &ApprovalDecisionInput,
        base: Option<&str>,
    ) -> Result<Value> {
        let path = format!("/api/threads/{}/approve", encode_segment(thread_id));
        self.post_json(&path, decision, base).await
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

    pub async fn get_file(
        &self,
        thread_id: &str,
        file_path: &str,
        base: Option<&str>,
    ) -> Result<FileContentResponse> {
        let path = format!(
            "/api/threads/{}/file?path={}",
            encode_segment(thread_id),
            encode_query(file_path)
        );
        self.get_json(&path, base).await
    }

    /// Fetch raw file bytes from either the message-verified endpoint (when `event_id` is known)
    /// or the workspace raw endpoint. Used for image preview and remote-only download.
    pub async fn get_file_bytes(
        &self,
        thread_id: &str,
        event_id: Option<&str>,
        file_path: &str,
        base: Option<&str>,
    ) -> Result<(Vec<u8>, String)> {
        let endpoint = if let Some(eid) = event_id {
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
        let url = self.resolve_url(&endpoint, base)?;
        let mut req = self.http.get(&url);
        if let Some(tok) = &self.auth_token {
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
                    return Err(anyhow!("{msg}"));
                }
            }
            return Err(anyhow!("讀取檔案失敗 ({status})"));
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = resp.bytes().await?.to_vec();
        Ok((bytes, content_type))
    }

    // --- Providers, Runtimes, Usage, Processes, Settings ---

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
    ) -> Result<Vec<ProviderModelInfo>> {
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

    pub async fn update_runtime(
        &self,
        driver: DriverKind,
        base: Option<&str>,
    ) -> Result<AcpRuntimeInfo> {
        let path = format!("/api/runtimes/{}/update", driver.as_str());
        self.post_empty(&path, base).await
    }

    pub async fn refresh_usage(&self, base: Option<&str>) -> Result<Vec<ProviderUsageSnapshot>> {
        self.post_empty("/api/usage/refresh", base).await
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

    pub async fn shutdown(&self, for_update: bool) -> Result<Value> {
        let path = if for_update {
            "/api/shutdown?forUpdate=1"
        } else {
            "/api/shutdown"
        };
        self.post_empty(path, None).await
    }
}

pub fn build_ws_url(base_url: &str, auth_token: Option<&str>) -> Result<String> {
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
        if let Some(tok) = auth_token {
            pairs.append_pair("token", tok);
        }
    }
    Ok(parsed.to_string())
}

fn encode_segment(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn encode_query(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
