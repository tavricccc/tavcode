use rand::Rng;
pub use tavcode_protocol::*;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn make_short_thread_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(12);
    out.push_str("thr_");
    for _ in 0..8 {
        let idx = rng.gen_range(0..ALPHABET.len());
        out.push(ALPHABET[idx] as char);
    }
    out
}

/// Whether a client-chosen conversation id is safe to use as a folder and branch name.
pub fn is_thread_id(id: &str) -> bool {
    id.strip_prefix("thr_").is_some_and(|rest| {
        (8..=32).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

/// Whether a client-chosen message id can be stored as the id of its event.
pub fn is_event_id(id: &str) -> bool {
    id.strip_prefix("evt_").is_some_and(|rest| {
        (8..=40).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

pub fn normalize_instance_name(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let mut out = String::with_capacity(lower.len().min(32));
    let mut prev_dash = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    trimmed.chars().take(32).collect()
}

pub fn derive_badge(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(2)
        .collect();
    if clean.is_empty() {
        "AG".to_string()
    } else {
        clean
    }
}

#[test]
fn client_chosen_ids_stay_safe_as_names() {
    assert!(is_thread_id("thr_0123456789abcdef") && is_thread_id(&make_short_thread_id()));
    for bad in ["thr_", "thr_../../etc", "thr_ABCDEFGH", "ses_12345678", "thr_abc defgh"] {
        assert!(!is_thread_id(bad), "{bad}");
    }
    assert!(is_event_id("evt_0123456789abAZ") && !is_event_id("evt_a b") && !is_event_id("msg_0123456789"));
}
