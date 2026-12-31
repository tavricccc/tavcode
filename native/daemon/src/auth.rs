use crate::db::DaemonStore;
use axum::http::{HeaderMap, Uri};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use percent_encoding::percent_decode_str;
use sha2::Sha256;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use subtle::ConstantTimeEq;

pub const SESSION_COOKIE_NAME: &str = "tavcode_session";

type HmacSha256 = Hmac<Sha256>;

pub fn parse_cookies(header: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(h) = header else { return out };
    for part in h.split(';') {
        let Some(idx) = part.find('=') else { continue };
        if idx == 0 {
            continue;
        }
        let key = part[..idx].trim();
        let val = part[idx + 1..].trim();
        if let Ok(decoded) = percent_decode_str(val).decode_utf8() {
            out.insert(key.to_string(), decoded.into_owned());
        }
    }
    out
}

pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback())
                    .unwrap_or(false)
        }
    }
}

pub fn is_direct_local_request(headers: &HeaderMap, remote_addr: SocketAddr) -> bool {
    const PROXY_HEADERS: [&str; 6] = [
        "cf-connecting-ip",
        "cf-ray",
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
    ];
    for name in PROXY_HEADERS {
        if headers.contains_key(name) {
            return false;
        }
    }
    if let Some(host) = headers.get("host").and_then(|v| v.to_str().ok()) {
        let host_lower = host.to_ascii_lowercase();
        let is_local_host = host_lower == "127.0.0.1"
            || host_lower.starts_with("127.0.0.1:")
            || host_lower == "localhost"
            || host_lower.starts_with("localhost:")
            || host_lower == "[::1]"
            || host_lower.starts_with("[::1]:");
        if !is_local_host {
            return false;
        }
    }
    is_loopback_ip(remote_addr.ip())
}

pub fn timing_safe_match(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    ab.ct_eq(bb).into()
}

pub fn client_grant(token: &str, id: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(token.as_bytes()).expect("HMAC accepts any key length");
    mac.update(format!("tavcode-client:{id}").as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

pub fn extract_auth_token(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if auth.len() > 7 && auth[..7].eq_ignore_ascii_case("bearer ") {
            let tok = auth[7..].trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }
    if let Some(q) = uri.query() {
        for pair in q.split('&') {
            if let Some(val) = pair.strip_prefix("token=") {
                if let Ok(decoded) = percent_decode_str(val).decode_utf8() {
                    if !decoded.is_empty() {
                        return Some(decoded.into_owned());
                    }
                }
            }
        }
    }
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Some(orig) = origin {
        if orig != format!("http://{host}") && orig != format!("https://{host}") {
            return None;
        }
    }
    let cookies = parse_cookies(headers.get("cookie").and_then(|v| v.to_str().ok()));
    cookies.get(SESSION_COOKIE_NAME).filter(|s| !s.is_empty()).cloned()
}

pub fn accepts_token(store: &DaemonStore, token: &str) -> bool {
    if crate::peers::group::mobile_id(store, token).is_some() || timing_safe_match(token, &store.get_remote_auth_token()) {
        return true;
    }
    let id = store.get_environment_id();
    for p in store.list_peers() {
        let key = store.get_kv::<String>(&format!("access:{}", p.peer.id), String::new());
        if !key.is_empty()
            && (timing_safe_match(token, &key) || timing_safe_match(token, &client_grant(&key, &id)))
        {
            return true;
        }
    }
    false
}

pub fn is_authorized_request(
    headers: &HeaderMap,
    uri: &Uri,
    remote_addr: SocketAddr,
    store: &DaemonStore,
) -> bool {
    let provided = extract_auth_token(headers, uri);
    if let Some(token) = provided.as_deref().filter(|t| t.starts_with("mobile_") && t.contains('.')) {
        return crate::peers::group::mobile_id(store, token).is_some();
    }
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    let same_origin = match origin {
        None => true,
        Some(orig) => orig == format!("http://{host}") || orig == format!("https://{host}"),
    };
    let dev_origin = matches!(
        origin,
        Some("http://localhost:5173") | Some("http://127.0.0.1:5173")
    );
    if is_direct_local_request(headers, remote_addr) && (same_origin || dev_origin) {
        return true;
    }
    // The switch trusts whoever a tunnel lets through, never a whole network.
    if !store.get_app_settings().remote_auth_enabled && is_loopback_ip(remote_addr.ip()) {
        return true;
    }
    let Some(provided) = provided else {
        return false;
    };
    accepts_token(store, &provided)
}
