use crate::db::DaemonStore;
use crate::shared::failure_notice;
use crate::types::{Thread, ThreadStatus};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hkdf::Hkdf;
use p256::ecdh::EphemeralSecret;
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use parking_lot::Mutex;
use rand::rngs::OsRng;
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use url::Url;

pub const MAX_PUSH_SUBSCRIPTIONS: usize = 50;
pub const DEFAULT_DEDUP_WINDOW_MS: i64 = 5_000;
const REPLY_PREVIEW_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebPushKind {
    NeedsApproval,
    Error,
    Completed,
    FormRequest,
}

impl WebPushKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            WebPushKind::NeedsApproval => "needs_approval",
            WebPushKind::Error => "error",
            WebPushKind::Completed => "completed",
            WebPushKind::FormRequest => "form_request",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebPushPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub thread_id: String,
    pub body: String,
    pub environment_id: String,
    pub kind: WebPushKind,
    pub tag: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VapidKeys {
    pub public_key: String,
    pub private_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushSubscriptionKeys {
    pub auth: String,
    pub p256dh: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushSubscription {
    pub endpoint: String,
    pub keys: PushSubscriptionKeys,
}

pub type PushSendResult = Result<(), PushSendError>;

#[derive(Debug, Clone)]
pub struct PushSendError {
    pub status_code: Option<u16>,
    pub code: Option<String>,
}

pub type CustomPushSender = Arc<
    dyn Fn(PushSubscription, String) -> Pin<Box<dyn Future<Output = PushSendResult> + Send>>
        + Send
        + Sync,
>;

pub fn valid_subscription(s: &PushSubscription) -> bool {
    if s.endpoint.len() > 2048 {
        return false;
    }
    let Ok(u) = Url::parse(&s.endpoint) else {
        return false;
    };
    if u.scheme() != "https"
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let host_ok = host == "fcm.googleapis.com"
        || host == "updates.push.services.mozilla.com"
        || host == "push.apple.com"
        || host.ends_with(".push.apple.com")
        || host == "notify.windows.com"
        || host.ends_with(".notify.windows.com");
    if !host_ok {
        return false;
    }
    let is_b64url = |v: &str| {
        v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    s.keys.auth.len() == 22
        && is_b64url(&s.keys.auth)
        && s.keys.p256dh.len() == 87
        && is_b64url(&s.keys.p256dh)
}

pub fn resolve_vapid_subject(
    tunnel_hostname: Option<&str>,
    env_subject: Option<&str>,
) -> String {
    let try_valid = |raw: Option<&str>| -> Option<String> {
        let trimmed = raw?.trim();
        if trimmed.is_empty() {
            return None;
        }
        let u = Url::parse(trimmed).ok()?;
        let scheme = u.scheme();
        if scheme != "https" && scheme != "mailto" {
            return None;
        }
        if u.host_str() == Some("localhost") {
            return None;
        }
        if scheme == "https" {
            Some(u.origin().ascii_serialization())
        } else {
            Some(trimmed.to_string())
        }
    };

    if let Some(v) = try_valid(env_subject) {
        return v;
    }
    if let Some(host) = tunnel_hostname.map(str::trim).filter(|s| !s.is_empty()) {
        let cleaned = host
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/');
        if let Some(v) = try_valid(Some(&format!("https://{cleaned}"))) {
            return v;
        }
    }
    "https://github.com/tavcode-dev/tavcode".to_string()
}

pub fn generate_vapid_keys() -> VapidKeys {
    let secret = SecretKey::random(&mut OsRng);
    let pub_point = secret.public_key().to_encoded_point(false);
    VapidKeys {
        public_key: URL_SAFE_NO_PAD.encode(pub_point.as_bytes()),
        private_key: URL_SAFE_NO_PAD.encode(secret.to_bytes()),
    }
}

/// RFC 8291 (aes128gcm) Web Push payload encryption.
pub fn encrypt_web_push_payload(
    p256dh_b64: &str,
    auth_b64: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let ua_pub_bytes = URL_SAFE_NO_PAD
        .decode(p256dh_b64)
        .map_err(|e| format!("invalid p256dh: {e}"))?;
    let auth_secret = URL_SAFE_NO_PAD
        .decode(auth_b64)
        .map_err(|e| format!("invalid auth: {e}"))?;
    let ua_pub = PublicKey::from_sec1_bytes(&ua_pub_bytes)
        .map_err(|e| format!("invalid p256 public key: {e}"))?;

    let as_secret = EphemeralSecret::random(&mut OsRng);
    let as_pub = PublicKey::from(&as_secret);
    let as_pub_bytes = as_pub.to_encoded_point(false).as_bytes().to_vec();
    let shared = as_secret.diffie_hellman(&ua_pub);

    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);

    let hk_auth = Hkdf::<Sha256>::new(Some(&auth_secret), shared.raw_secret_bytes());
    let mut key_info = Vec::with_capacity(14 + ua_pub_bytes.len() + as_pub_bytes.len());
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(&ua_pub_bytes);
    key_info.extend_from_slice(&as_pub_bytes);
    let mut ikm = [0u8; 32];
    hk_auth
        .expand(&key_info, &mut ikm)
        .map_err(|e| format!("hkdf ikm: {e}"))?;

    let hk_msg = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let mut cek = [0u8; 16];
    hk_msg
        .expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|e| format!("hkdf cek: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    hk_msg
        .expand(b"Content-Encoding: nonce\0", &mut nonce_bytes)
        .map_err(|e| format!("hkdf nonce: {e}"))?;

    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02);

    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|e| format!("aes key: {e}"))?;
    #[allow(deprecated)]
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, padded.as_ref())
        .map_err(|e| format!("aes encrypt: {e}"))?;

    let rs: u32 = 4096;
    let mut body = Vec::with_capacity(16 + 4 + 1 + as_pub_bytes.len() + ciphertext.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&rs.to_be_bytes());
    body.push(as_pub_bytes.len() as u8);
    body.extend_from_slice(&as_pub_bytes);
    body.extend_from_slice(&ciphertext);
    Ok(body)
}

/// RFC 8292 VAPID ES256 JWT.
pub fn build_vapid_auth_header(
    endpoint: &str,
    subject: &str,
    keys: &VapidKeys,
) -> Result<String, String> {
    let url = Url::parse(endpoint).map_err(|e| format!("invalid endpoint: {e}"))?;
    let aud = url.origin().ascii_serialization();
    let exp = chrono::Utc::now().timestamp() + 12 * 3600;

    let header_b64 = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = json!({ "aud": aud, "exp": exp, "sub": subject });
    let claims_b64 = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signing_input = format!("{header_b64}.{claims_b64}");

    let priv_bytes = URL_SAFE_NO_PAD
        .decode(&keys.private_key)
        .map_err(|e| format!("invalid vapid private key: {e}"))?;
    let signing_key = SigningKey::from_slice(&priv_bytes)
        .map_err(|e| format!("invalid p256 signing key: {e}"))?;
    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    let jwt = format!("{signing_input}.{sig_b64}");

    Ok(format!("vapid t={jwt}, k={}", keys.public_key))
}

/// The start of a reply as one line of plain text. Every client shows it as it is.
fn reply_preview(markdown: &str) -> Option<String> {
    static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            (r"(?s)```.*?(```|\z)", " "),
            (r"!?\[([^\]\n]*)\]\([^)\n]*\)", "$1"),
            // Table rules, then the marks that start a line.
            (r"(?m)^\s*\|?[\s:|-]*-{3,}[\s:|-]*$", ""),
            (r"(?m)^\s*(#{1,6}|>|[-*+])\s+", ""),
            (r"\*\*|~~|`|\*", ""),
            (r"\s*\|\s*", " "),
            (r"\s+", " "),
        ]
        .map(|(pattern, with)| (Regex::new(pattern).expect("valid pattern"), with))
        .into()
    });
    let text = RULES.iter().fold(markdown.to_owned(), |text, (rule, with)| {
        rule.replace_all(&text, *with).into_owned()
    });
    let text = text.trim();
    let mut short: String = text.chars().take(REPLY_PREVIEW_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    (!short.is_empty()).then_some(short)
}

#[test]
fn reply_previews_are_plain_text() {
    let reply = "## 結果\n\n**修好了** `main_loop.rs`，見 [紀錄](file:///C:/a.md)。\n\n| 項目 | 值 |\n| --- | --- |\n| a | 1 |\n\n```rust\nfn x() {}\n```\n- 完成";
    assert_eq!(reply_preview(reply).unwrap(), "結果 修好了 main_loop.rs，見 紀錄。 項目 值 a 1 完成");
    assert_eq!(reply_preview("```\ncode\n```"), None);
    let long = reply_preview(&"字".repeat(500)).unwrap();
    assert_eq!(long.chars().count(), REPLY_PREVIEW_CHARS + 1);
}

pub struct WebNotifications {
    store: Arc<DaemonStore>,
    states: Mutex<HashMap<String, ThreadStatus>>,
    recent_sends: Mutex<HashMap<String, i64>>,
    http: reqwest::Client,
    relay: Mutex<Option<Arc<dyn Fn(&WebPushPayload) + Send + Sync>>>,
    custom_sender: Option<CustomPushSender>,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    dedup_window_ms: i64,
}

impl WebNotifications {
    pub fn new(store: Arc<DaemonStore>) -> Self {
        Self::with_options(
            store,
            None,
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
            DEFAULT_DEDUP_WINDOW_MS,
        )
    }

    pub fn with_options(
        store: Arc<DaemonStore>,
        custom_sender: Option<CustomPushSender>,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
        dedup_window_ms: i64,
    ) -> Self {
        let mut initial = HashMap::new();
        for (id, status) in store.list_thread_statuses() {
            initial.insert(id, status);
        }
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            store,
            states: Mutex::new(initial),
            recent_sends: Mutex::new(HashMap::new()),
            http,
            relay: Mutex::new(None),
            custom_sender,
            clock,
            dedup_window_ms,
        }
    }

    pub fn keys(&self) -> VapidKeys {
        if let Some(keys) = self.store.get_kv::<Option<VapidKeys>>("pushKeys", None) {
            return keys;
        }
        let generated = generate_vapid_keys();
        self.store.set_kv("pushKeys", &generated);
        generated
    }

    pub fn subscriptions(&self) -> Vec<PushSubscription> {
        self.store.get_kv("pushSubscriptions", Vec::new())
    }

    pub fn update(&self, endpoint: &str, sub: Option<PushSubscription>) {
        let mut list: Vec<PushSubscription> = self
            .subscriptions()
            .into_iter()
            .filter(|s| s.endpoint != endpoint)
            .collect();
        if let Some(s) = sub {
            list.push(PushSubscription {
                endpoint: endpoint.to_string(),
                keys: s.keys,
            });
        }
        if list.len() > MAX_PUSH_SUBSCRIPTIONS {
            let drain_count = list.len() - MAX_PUSH_SUBSCRIPTIONS;
            list.drain(0..drain_count);
        }
        self.store.set_kv("pushSubscriptions", &list);
    }

    pub fn removed(&self, thread_id: &str) {
        self.states.lock().remove(thread_id);
        let prefix = format!("{thread_id}:");
        self.recent_sends.lock().retain(|k, _| !k.starts_with(&prefix));
    }

    fn clear_dedup(&self, thread_id: &str, kind: WebPushKind) {
        let exact = format!("{thread_id}:{}", kind.as_str());
        let prefix = format!("{exact}:");
        self.recent_sends
            .lock()
            .retain(|k, _| k != &exact && !k.starts_with(&prefix));
    }

    /// A question also makes the conversation wait. Its own notification already said so.
    fn asked_recently(&self, thread_id: &str) -> bool {
        let prefix = format!("{thread_id}:{}", WebPushKind::FormRequest.as_str());
        let now = (self.clock)();
        self.recent_sends
            .lock()
            .iter()
            .any(|(key, sent_at)| key.starts_with(&prefix) && now - sent_at < self.dedup_window_ms)
    }

    /// Sends what the new status calls for, and returns the reply of a conversation that finished.
    pub fn changed(&self, thread: &Thread) -> Option<String> {
        let previous = {
            let mut states = self.states.lock();
            states.insert(thread.id.clone(), thread.status)
        };
        if previous == Some(thread.status) {
            return None;
        }
        if previous == Some(ThreadStatus::NeedsApproval) {
            self.clear_dedup(&thread.id, WebPushKind::NeedsApproval);
        }
        if previous == Some(ThreadStatus::Error) {
            self.clear_dedup(&thread.id, WebPushKind::Error);
        }
        if thread.status == ThreadStatus::NeedsApproval && !self.asked_recently(&thread.id) {
            self.send(&thread.id, "等待核准", WebPushKind::NeedsApproval, None);
        }
        if thread.status == ThreadStatus::Error {
            self.send(
                &thread.id,
                failure_notice(thread.auto_resume.as_ref(), self.store.get_app_settings().auto_resume_enabled),
                WebPushKind::Error,
                None,
            );
        }
        if thread.status == ThreadStatus::Idle
            && previous == Some(ThreadStatus::Running)
            && thread.parent_thread_id.is_none()
        {
            let reply = self.final_reply(&thread.id);
            if !self.store.get_app_settings().only_notify_when_needs_you {
                let body = reply.as_deref().unwrap_or("已完成");
                self.send(&thread.id, body, WebPushKind::Completed, None);
            }
            return reply;
        }
        None
    }

    fn final_reply(&self, thread_id: &str) -> Option<String> {
        // A user message on top means the last turn ended without a reply.
        let kinds = ["assistant_message", "user_message"];
        let last = self.store.get_latest_thread_event_by_kinds(thread_id, &kinds)?;
        if last.kind != "assistant_message" {
            return None;
        }
        reply_preview(last.payload["content"].as_str()?)
    }

    pub fn notify_form_request(&self, thread_id: &str, request_id: Option<&str>) {
        self.send(
            thread_id,
            "有問題等你回答",
            WebPushKind::FormRequest,
            request_id,
        );
    }

    pub fn send(
        &self,
        thread_id: &str,
        body: &str,
        kind: WebPushKind,
        dedup_id: Option<&str>,
    ) {
        let settings = self.store.get_app_settings();
        if !settings.notifications_enabled {
            return;
        }
        let timestamp = (self.clock)();
        let dedup_key = match dedup_id {
            Some(id) if !id.is_empty() => format!("{thread_id}:{}:{id}", kind.as_str()),
            _ => format!("{thread_id}:{}", kind.as_str()),
        };
        {
            let mut recent = self.recent_sends.lock();
            if let Some(&last_sent) = recent.get(&dedup_key) {
                if timestamp - last_sent < self.dedup_window_ms {
                    return;
                }
            }
            recent.insert(dedup_key, timestamp);
            if recent.len() > 200 {
                recent.retain(|_, &mut sent_at| timestamp - sent_at < self.dedup_window_ms);
            }
        }

        let environment_id = self.store.get_environment_id();
        let payload = WebPushPayload {
            title: self.store.get_thread(thread_id).map(|t| t.title),
            thread_id: thread_id.to_string(),
            body: body.to_string(),
            environment_id: environment_id.clone(),
            kind,
            tag: format!("tavcode:{environment_id}:{thread_id}"),
            timestamp,
        };
        if let Some(relay) = self.relay.lock().clone() {
            relay(&payload);
        }
        self.deliver(&payload);
    }

    /// A browser can only subscribe to one device. The other paired devices hand their
    /// notifications to that one with this callback.
    pub fn set_relay(&self, relay: Arc<dyn Fn(&WebPushPayload) + Send + Sync>) {
        *self.relay.lock() = Some(relay);
    }

    /// Notification of a paired device, for the browsers subscribed to this one.
    pub fn deliver_relayed(&self, mut payload: WebPushPayload, device: &str) {
        let settings = self.store.get_app_settings();
        if !settings.notifications_enabled
            || (settings.only_notify_when_needs_you && payload.kind == WebPushKind::Completed)
        {
            return;
        }
        payload.title = Some(match payload.title.filter(|t| !t.is_empty()) {
            Some(title) => format!("{title} · {device}"),
            None => device.to_string(),
        });
        self.deliver(&payload);
    }

    fn deliver(&self, payload: &WebPushPayload) {
        let subs = self.subscriptions();
        if subs.is_empty() {
            return;
        }
        let settings = self.store.get_app_settings();
        let payload = serde_json::to_string(payload).unwrap_or_default();

        let env_subj = std::env::var("TAVCODE_VAPID_SUBJECT").ok();
        let subject = resolve_vapid_subject(
            Some(settings.tunnel_hostname.as_str()),
            env_subj.as_deref(),
        );
        let keys = self.keys();
        let http = self.http.clone();
        let store = self.store.clone();
        let custom_sender = self.custom_sender.clone();

        for sub in subs {
            let payload_str = payload.clone();
            let subject = subject.clone();
            let keys = keys.clone();
            let http = http.clone();
            let store = store.clone();
            let custom_sender = custom_sender.clone();
            tokio::spawn(async move {
                let res = if let Some(sender) = custom_sender {
                    sender(sub.clone(), payload_str).await
                } else {
                    match (
                        encrypt_web_push_payload(
                            &sub.keys.p256dh,
                            &sub.keys.auth,
                            payload_str.as_bytes(),
                        ),
                        build_vapid_auth_header(&sub.endpoint, &subject, &keys),
                    ) {
                        (Ok(encrypted), Ok(auth_header)) => match http
                            .post(&sub.endpoint)
                            .header("TTL", "600")
                            .header("Content-Encoding", "aes128gcm")
                            .header("Content-Type", "application/octet-stream")
                            .header("Authorization", auth_header)
                            .body(encrypted)
                            .send()
                            .await
                        {
                            Ok(resp) if resp.status().is_success() => Ok(()),
                            Ok(resp) => Err(PushSendError {
                                status_code: Some(resp.status().as_u16()),
                                code: None,
                            }),
                            Err(_) => Err(PushSendError {
                                status_code: None,
                                code: Some("NETWORK_ERROR".to_string()),
                            }),
                        },
                        _ => Err(PushSendError {
                            status_code: None,
                            code: Some("CRYPTO_ERROR".to_string()),
                        }),
                    }
                };

                if let Err(err) = res {
                    if matches!(err.status_code, Some(404) | Some(410)) {
                        let list: Vec<PushSubscription> = store
                            .get_kv::<Vec<PushSubscription>>("pushSubscriptions", Vec::new())
                            .into_iter()
                            .filter(|s| s.endpoint != sub.endpoint)
                            .collect();
                        store.set_kv("pushSubscriptions", &list);
                    } else {
                        // Safe logging: never log endpoint URL or secrets
                        let label = err
                            .status_code
                            .map(|c| c.to_string())
                            .or_else(|| {
                                err.code.filter(|c| {
                                    !c.is_empty()
                                        && c.len() <= 32
                                        && c.bytes().all(|b| {
                                            b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
                                        })
                                })
                            })
                            .unwrap_or_else(|| "unknown".to_string());
                        eprintln!("Web Push failed {label}");
                    }
                }
            });
        }
    }
}
