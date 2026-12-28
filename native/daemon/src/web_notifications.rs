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
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;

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

pub fn valid_subscription(s: &PushSubscription) -> bool {
    if s.endpoint.len() > 2048 {
        return false;
    }
    let Ok(u) = Url::parse(&s.endpoint) else {
        return false;
    };
    if u.scheme() != "https" || u.port().is_some() || !u.username().is_empty() || u.password().is_some() {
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
    "https://github.com/tavricccc/tavcode".to_string()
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

    // PRK_key = HKDF-Extract(auth_secret, ecdh_secret)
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

    // Plaintext + 0x02 delimiter (final record)
    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02);

    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|e| format!("aes key: {e}"))?;
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), padded.as_ref())
        .map_err(|e| format!("aes encrypt: {e}"))?;

    // RFC 8188 header: salt (16) || rs (4, BE) || idlen (1) || keyid (65) || ciphertext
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

pub struct WebNotifications {
    store: Arc<DaemonStore>,
    states: Mutex<HashMap<String, ThreadStatus>>,
    http: reqwest::Client,
}

impl WebNotifications {
    pub fn new(store: Arc<DaemonStore>) -> Self {
        let mut initial = HashMap::new();
        for t in store.list_threads(&Default::default()) {
            initial.insert(t.id, t.status);
        }
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            store,
            states: Mutex::new(initial),
            http,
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
        self.store.set_kv("pushSubscriptions", &list);
    }

    pub fn changed(&self, thread: &Thread) {
        let previous = {
            let mut states = self.states.lock();
            states.insert(thread.id.clone(), thread.status)
        };
        if previous == Some(thread.status) {
            return;
        }
        if thread.status == ThreadStatus::NeedsApproval {
            self.send(&thread.id, "等待核准");
        } else if thread.status == ThreadStatus::Error {
            self.send(&thread.id, failure_notice(thread.auto_resume.as_ref()));
        } else if thread.status == ThreadStatus::Idle
            && previous == Some(ThreadStatus::Running)
            && !self.store.get_app_settings().only_notify_when_needs_you
        {
            self.send(&thread.id, "已完成");
        }
    }

    pub fn send(&self, thread_id: &str, body: &str) {
        let settings = self.store.get_app_settings();
        if !settings.notifications_enabled {
            return;
        }
        let subs = self.subscriptions();
        if subs.is_empty() {
            return;
        }
        let env_subj = std::env::var("TAVCODE_VAPID_SUBJECT").ok();
        let subject = resolve_vapid_subject(
            Some(settings.tunnel_hostname.as_str()),
            env_subj.as_deref(),
        );
        let keys = self.keys();
        let payload = json!({ "threadId": thread_id, "body": body }).to_string();
        let http = self.http.clone();
        let store = self.store.clone();

        for sub in subs {
            let payload_bytes = payload.as_bytes().to_vec();
            let subject = subject.clone();
            let keys = keys.clone();
            let http = http.clone();
            let store = store.clone();
            tokio::spawn(async move {
                let Ok(encrypted) = encrypt_web_push_payload(
                    &sub.keys.p256dh,
                    &sub.keys.auth,
                    &payload_bytes,
                ) else {
                    return;
                };
                let Ok(auth_header) = build_vapid_auth_header(&sub.endpoint, &subject, &keys) else {
                    return;
                };
                let res = http
                    .post(&sub.endpoint)
                    .header("TTL", "600")
                    .header("Content-Encoding", "aes128gcm")
                    .header("Content-Type", "application/octet-stream")
                    .header("Authorization", auth_header)
                    .body(encrypted)
                    .send()
                    .await;
                if let Ok(resp) = res {
                    let status = resp.status().as_u16();
                    if status == 404 || status == 410 {
                        let list: Vec<PushSubscription> = store
                            .get_kv::<Vec<PushSubscription>>("pushSubscriptions", Vec::new())
                            .into_iter()
                            .filter(|s| s.endpoint != sub.endpoint)
                            .collect();
                        store.set_kv("pushSubscriptions", &list);
                    }
                }
            });
        }
    }
}
