//! Offline cache of recent conversations and messages per host environment.
//! Allows mobile and remote clients to browse recent threads and replies when
//! the daemon host is temporarily unreachable.

use crate::protocol::{Thread, ThreadEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CACHE_DIR: &str = "offline-cache";
const MAX_CACHED_THREADS: usize = 24;
const MAX_EVENTS_PER_THREAD: usize = 300;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CachedHostSnapshot {
    pub environment_id: String,
    pub saved_at_epoch_secs: u64,
    pub threads: Vec<Thread>,
    pub events_by_thread: HashMap<String, Vec<ThreadEvent>>,
}

impl CachedHostSnapshot {
    /// Captures the most recent threads (ordered by `updated_at` descending) and
    /// trims each thread's event list to the trailing `MAX_EVENTS_PER_THREAD` entries.
    pub fn from_live(
        environment_id: impl Into<String>,
        threads: &[Thread],
        events_by_thread: &HashMap<String, Vec<ThreadEvent>>,
        now_epoch_secs: u64,
    ) -> Self {
        let mut sorted: Vec<Thread> = threads.to_vec();
        sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        sorted.truncate(MAX_CACHED_THREADS);

        let mut cached_events = HashMap::with_capacity(sorted.len());
        for th in &sorted {
            if let Some(evs) = events_by_thread.get(&th.id) {
                let slice = if evs.len() > MAX_EVENTS_PER_THREAD {
                    &evs[evs.len() - MAX_EVENTS_PER_THREAD..]
                } else {
                    evs.as_slice()
                };
                cached_events.insert(th.id.clone(), slice.to_vec());
            }
        }

        Self {
            environment_id: environment_id.into(),
            saved_at_epoch_secs: now_epoch_secs,
            threads: sorted,
            events_by_thread: cached_events,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

fn cache_file_path(data_dir: &Path, environment_id: &str) -> PathBuf {
    let safe_id: String = environment_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if safe_id.is_empty() {
        "default".to_string()
    } else {
        safe_id
    };
    data_dir.join(CACHE_DIR).join(format!("{name}.json"))
}

/// Saves a host's recent conversation snapshot atomically (write `.part`, then rename).
pub fn save_host_snapshot(data_dir: &Path, snapshot: &CachedHostSnapshot) -> std::io::Result<()> {
    let path = cache_file_path(data_dir, &snapshot.environment_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = path.with_extension("json.part");
    let bytes = serde_json::to_vec(snapshot)?;
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, &path)
}

/// Loads the last saved offline snapshot for `environment_id`, returning `None` if missing or corrupt.
pub fn load_host_snapshot(data_dir: &Path, environment_id: &str) -> Option<CachedHostSnapshot> {
    let path = cache_file_path(data_dir, environment_id);
    let raw = std::fs::read(&path).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// Deletes the cached offline snapshot for a removed host.
pub fn remove_host_snapshot(data_dir: &Path, environment_id: &str) {
    let path = cache_file_path(data_dir, environment_id);
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_thread(id: &str, updated_at: &str) -> Thread {
        serde_json::from_value(json!({
            "id": id,
            "title": format!("Thread {id}"),
            "cwd": "/work",
            "status": "idle",
            "providerInstanceId": "inst_1",
            "providerDriver": "codex",
            "environmentId": "env_home",
            "environmentName": "Home",
            "createdAt": "2026-12-30T00:00:00Z",
            "updatedAt": updated_at
        }))
        .unwrap()
    }

    fn sample_event(thread_id: &str, seq: i64) -> ThreadEvent {
        let mut payload = HashMap::new();
        payload.insert("content".into(), json!(format!("reply {seq}")));
        ThreadEvent {
            id: format!("ev_{seq}"),
            thread_id: thread_id.into(),
            seq,
            kind: "assistant_message".into(),
            payload,
            created_at: "2026-12-30T00:00:00Z".into(),
        }
    }

    #[test]
    fn caches_most_recent_threads_and_trailing_events_atomically() {
        let dir = std::env::temp_dir().join(format!("tavcode_offline_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let threads: Vec<Thread> = (0..30)
            .map(|i| sample_thread(&format!("t_{i:02}"), &format!("2026-12-30T00:{i:02}:00Z")))
            .collect();
        let mut events_map = HashMap::new();
        events_map.insert(
            "t_29".to_string(),
            (0..350).map(|s| sample_event("t_29", s)).collect(),
        );

        let snap = CachedHostSnapshot::from_live("env_home", &threads, &events_map, 1_798_640_000);
        assert_eq!(snap.threads.len(), MAX_CACHED_THREADS);
        assert_eq!(snap.threads[0].id, "t_29");
        assert_eq!(snap.events_by_thread["t_29"].len(), MAX_EVENTS_PER_THREAD);
        assert_eq!(snap.events_by_thread["t_29"][0].seq, 50);

        save_host_snapshot(&dir, &snap).unwrap();
        let loaded = load_host_snapshot(&dir, "env_home").unwrap();
        assert_eq!(loaded.threads.len(), MAX_CACHED_THREADS);
        assert_eq!(loaded.threads[0].id, "t_29");
        assert_eq!(loaded.events_by_thread["t_29"].len(), MAX_EVENTS_PER_THREAD);

        remove_host_snapshot(&dir, "env_home");
        assert!(load_host_snapshot(&dir, "env_home").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
