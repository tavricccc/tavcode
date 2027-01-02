//! Recent conversations of one host, kept on this device to show them before the host answers and
//! while it is out of reach. Each conversation has a file of its own, so a save only writes what changed.

use crate::protocol::{Project, Thread, ThreadEvent, ThreadStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Conversations in the list, and how many of them keep their messages.
const MAX_LISTED: usize = 200;
const MAX_THREADS: usize = 24;
const MAX_EVENTS: usize = 300;
const MAX_THREAD_BYTES: usize = 1024 * 1024;
const INDEX: &str = "threads.json";
const LAST_HOST: &str = "last-host";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedThreads {
    /// Seconds since 1970.
    pub saved_at: u64,
    #[serde(default, deserialize_with = "crate::protocol::deserialize_skip_unknown")]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub projects: Vec<Project>,
}

/// The conversations worth listing, newest first.
pub fn recent(threads: &[Thread]) -> Vec<Thread> {
    let mut main: Vec<&Thread> = threads.iter().filter(|t| t.parent_thread_id.is_none()).collect();
    main.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    main.into_iter().take(MAX_LISTED).cloned().collect()
}

#[derive(Debug, Clone)]
pub struct OfflineCache {
    root: PathBuf,
    host: String,
}

impl OfflineCache {
    pub fn new(data_dir: &Path, host: &str) -> Self {
        Self { root: root(data_dir), host: file_name(host) }
    }

    /// The host saved last, for a client that has no other way to know which one it had.
    pub fn last(data_dir: &Path) -> Option<Self> {
        let host = std::fs::read_to_string(root(data_dir).join(LAST_HOST)).ok()?;
        Some(Self::new(data_dir, host.trim()))
    }

    fn dir(&self) -> PathBuf {
        self.root.join(&self.host)
    }

    fn events_path(&self, thread_id: &str) -> PathBuf {
        self.dir().join(format!("{}.events.json", file_name(thread_id)))
    }

    /// Writes the list and the changed conversations. Messages are kept for the newest
    /// conversations and the `open` ones.
    pub fn save(
        &self,
        list: &CachedThreads,
        open: &HashSet<String>,
        changed: Vec<(String, Arc<Vec<ThreadEvent>>)>,
    ) -> io::Result<()> {
        let kept: HashSet<&str> = list
            .threads
            .iter()
            .enumerate()
            .filter(|(at, thread)| *at < MAX_THREADS || open.contains(&thread.id))
            .map(|(_, thread)| thread.id.as_str())
            .collect();
        std::fs::create_dir_all(self.dir())?;
        for (id, events) in changed {
            if !kept.contains(id.as_str()) {
                continue;
            }
            let bytes = newest_events(&events)?;
            // The interface copies a list it shares, so let go before the slow part.
            drop(events);
            write(&self.events_path(&id), &bytes)?;
        }
        write(&self.dir().join(INDEX), &serde_json::to_vec(list)?)?;
        write(&self.root.join(LAST_HOST), self.host.as_bytes())?;

        let kept: HashSet<PathBuf> = kept.into_iter().map(|id| self.events_path(id)).collect();
        for entry in std::fs::read_dir(self.dir())?.flatten() {
            let path = entry.path();
            if path.to_string_lossy().ends_with(".events.json") && !kept.contains(&path) {
                std::fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    pub fn threads(&self) -> Option<CachedThreads> {
        let mut list: CachedThreads = read(&self.dir().join(INDEX))?;
        for thread in &mut list.threads {
            // Nobody knows whether it is still at work.
            if matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval) {
                thread.status = ThreadStatus::Idle;
            }
            thread.background_tasks.clear();
            thread.active_subagents = 0;
            thread.asks = false;
        }
        (!list.threads.is_empty()).then_some(list)
    }

    /// `None` when the conversation was never opened on this device.
    pub fn events(&self, thread_id: &str) -> Option<Vec<ThreadEvent>> {
        read(&self.events_path(thread_id))
    }

    /// Forgets the host, such as after its pairing was removed.
    pub fn remove(&self) -> io::Result<()> {
        match std::fs::remove_dir_all(self.dir()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("offline-cache")
}

fn file_name(id: &str) -> String {
    let name: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if name.is_empty() { "default".into() } else { name }
}

/// The end of a conversation as a JSON list, within the limits.
fn newest_events(events: &[ThreadEvent]) -> io::Result<Vec<u8>> {
    let mut size = 2;
    let mut rows = Vec::new();
    for event in events.iter().rev().take(MAX_EVENTS) {
        let row = serde_json::to_string(event)?;
        size += row.len() + 1;
        if size > MAX_THREAD_BYTES {
            break;
        }
        rows.push(row);
    }
    rows.reverse();
    Ok(format!("[{}]", rows.join(",")).into_bytes())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A crash leaves either the old file or the new one.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn thread(id: &str, updated_at: &str) -> Thread {
        serde_json::from_value(json!({
            "id": id, "title": id, "cwd": "/work", "status": "idle",
            "providerInstanceId": "inst_1", "providerDriver": "codex",
            "environmentId": "env_home", "environmentName": "Home",
            "createdAt": "2026-12-30T00:00:00Z", "updatedAt": updated_at
        }))
        .unwrap()
    }

    fn events(thread_id: &str, count: i64, text: &str) -> Arc<Vec<ThreadEvent>> {
        let event = |seq| ThreadEvent {
            id: format!("ev_{seq}"),
            thread_id: thread_id.into(),
            seq,
            kind: "assistant_message".into(),
            payload: HashMap::from([("content".into(), json!(text))]),
            created_at: "2026-12-30T00:00:00Z".into(),
        };
        Arc::new((0..count).map(event).collect())
    }

    #[test]
    fn keeps_recent_conversations_and_their_newest_messages() {
        let dir = std::env::temp_dir().join(format!("tavcode_offline_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = OfflineCache::new(&dir, "env_home");
        let mut all: Vec<Thread> = (0..30)
            .map(|i| thread(&format!("t_{i:02}"), &format!("2026-12-30T00:{i:02}:00Z")))
            .collect();
        all[29].status = ThreadStatus::Running;
        let open = HashSet::from(["t_01".to_string()]);
        let list = |threads: &[Thread]| CachedThreads { projects: vec![], saved_at: 1, threads: recent(threads) };

        let first = vec![
            ("t_29".to_string(), events("t_29", 350, "short")),
            ("t_28".to_string(), events("t_28", 20, &"x".repeat(100_000))),
            ("t_01".to_string(), events("t_01", 1, "open")),
            ("t_00".to_string(), events("t_00", 1, "old")),
        ];
        cache.save(&list(&all), &open, first).unwrap();
        let last = OfflineCache::last(&dir).unwrap();
        let loaded = last.threads().unwrap();
        assert_eq!((loaded.threads.len(), loaded.threads[0].id.as_str()), (30, "t_29"));
        assert_eq!(loaded.threads[0].status, ThreadStatus::Idle);
        assert!(last.events("t_01").is_some() && last.events("t_00").is_none());
        assert_eq!(last.events("t_29").unwrap().first().unwrap().seq, 50);
        let large = last.events("t_28").unwrap();
        assert!(large.len() < 20 && large.last().unwrap().seq == 19);

        // A save without news keeps what is there, and a removed conversation loses its file.
        cache.save(&list(&all[..29]), &open, Vec::new()).unwrap();
        assert!(cache.events("t_29").is_none());
        assert!(cache.events("t_28").is_some());

        cache.remove().unwrap();
        assert!(cache.threads().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
