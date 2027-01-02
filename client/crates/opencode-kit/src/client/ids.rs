//! Ids the app makes before the server has seen them, as the server makes its own.

/// A new message id the daemon accepts (`is_event_id`): `evt_`, 12 hex digits of
/// `ms * 0x1000 + counter` (its low 48 bits) and 14 random base62 characters. They sort by time,
/// so a message sent now lands after the others sent from here.
pub fn message_id() -> String {
    message_id_at(now_ms())
}

/// A new conversation id the daemon accepts (`is_thread_id`): `thr_`, then the message id's
/// digits with the time inverted, so newer sessions sort first. It names a folder and a branch,
/// so its letters are all lowercase.
pub fn session_id() -> String {
    id_at("thr", now_ms(), true).to_ascii_lowercase()
}

fn now_ms() -> u64 {
    // opencode-kit sits below opencode-platform; rune_core::time::SystemTime is wasm32-safe for timestamped IDs.
    #[allow(clippy::disallowed_methods)]
    rune_core::time::SystemTime::now().duration_since(rune_core::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub(super) fn message_id_at(ms: u64) -> String {
    id_at("evt", ms, false)
}

pub(super) fn id_at(prefix: &str, ms: u64, descending: bool) -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::{Mutex, PoisonError};
    static LAST: Mutex<(u64, u64)> = Mutex::new((0, 0));
    let counter = {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if last.0 != ms {
            *last = (ms, 0);
        }
        last.1 += 1;
        last.1
    };
    let mut value = ms.wrapping_mul(0x1000).wrapping_add(counter);
    if descending {
        value = !value;
    }
    let value = value & 0xffff_ffff_ffff;
    const CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut out = format!("{prefix}_{value:012x}");
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(value);
    let mut r = h.finish();
    for k in 0..14 {
        if k == 7 {
            h.write_u64(r);
            r = h.finish();
        }
        out.push(CHARS[(r % 62) as usize] as char);
        r /= 62;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daemon refuses a conversation or message whose id breaks its rule (`is_thread_id` and
    /// `is_event_id` in `native/daemon/src/protocol.rs`).
    #[test]
    fn ids_follow_the_daemons_rules() {
        for _ in 0..200 {
            let thread = session_id();
            let rest = thread.strip_prefix("thr_").expect("thread prefix");
            assert!((8..=32).contains(&rest.len()), "{thread}");
            assert!(rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "{thread}");

            let message = message_id();
            let rest = message.strip_prefix("evt_").expect("event prefix");
            assert!((8..=40).contains(&rest.len()), "{message}");
            assert!(rest.bytes().all(|b| b.is_ascii_alphanumeric()), "{message}");
        }
    }
}
