pub mod agent_sessions;
pub mod compaction;
mod remote_reports;
pub mod waits;
mod live;
mod schema;
mod rows;
mod settings;
mod scheduled_tasks;
mod projects;
mod provider_instances;
mod threads;
mod events;
mod search;
mod usage;
mod processes;
mod peers;

use schema::*;
use rows::*;
pub use threads::*;
pub use events::*;
pub use search::*;
pub use usage::*;
pub use peers::*;

use crate::protocol::{derive_badge, make_short_thread_id, normalize_instance_name};
use crate::tokens::{TokenRecord, TokenSource};
use crate::types::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use compaction::{
    compact_full_database, compact_thread_events_in_db, compare_semver,
    get_database_freelist_bytes, CompactionCounts, DatabaseCompactionReport,
    DB_COMPACTION_TARGET_VERSION,
};
use parking_lot::{Mutex, RwLock};
use rand::RngCore;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn random_base64url(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub struct BootstrapCoreData {
    pub projects: Vec<Project>,
    pub instances: Vec<ProviderInstance>,
    pub threads: Vec<Thread>,
    pub usage: Vec<ProviderUsageSnapshot>,
    pub processes: Vec<TrackedProcess>,
    pub peers: Vec<EnvironmentPeer>,
}

pub struct DaemonStore {
    pub db_path: PathBuf,
    writer: Mutex<Connection>,
    readers: OnceLock<Vec<Mutex<Connection>>>,
    next_reader: AtomicUsize,
    env_id_cache: RwLock<Option<String>>,
    settings_gen: AtomicU64,
    settings_cache: RwLock<Option<AppSettings>>,
    search_index_gen: AtomicU64,
    search_build_lock: Mutex<()>,
    search_index: RwLock<SearchIndexState>,
    background_tasks: RwLock<HashMap<String, Vec<ThreadBackgroundTask>>>,
    /// What tavcode itself does or waits for in a conversation.
    own_tasks: RwLock<HashMap<String, Vec<ThreadBackgroundTask>>>,
    /// The questions to the user that are open, by conversation.
    questions: RwLock<HashMap<String, HashSet<String>>>,
}

impl DaemonStore {
    pub fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let writer = Connection::open(db_path)?;
        configure_connection(&writer)?;
        init_schema(&writer)?;

        let store = Self {
            db_path: db_path.to_path_buf(),
            writer: Mutex::new(writer),
            readers: OnceLock::new(),
            next_reader: AtomicUsize::new(0),
            env_id_cache: RwLock::new(None),
            settings_gen: AtomicU64::new(0),
            settings_cache: RwLock::new(None),
            search_index_gen: AtomicU64::new(0),
            search_build_lock: Mutex::new(()),
            search_index: RwLock::new(SearchIndexState::Empty),
            background_tasks: RwLock::default(),
            own_tasks: RwLock::default(),
            questions: RwLock::default(),
        };
        store.ensure_defaults();
        Ok(store)
    }

    pub fn warm_read_pool(&self) {
        let _ = self.readers.get_or_init(|| {
            let mut readers = Vec::with_capacity(8);
            for _ in 0..8 {
                if let Ok(rc) = Connection::open_with_flags(
                    &self.db_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                ) {
                    let _ = rc.execute_batch(
                        "PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY; PRAGMA busy_timeout = 5000; PRAGMA mmap_size = 67108864;",
                    );
                    readers.push(Mutex::new(rc));
                }
            }
            readers
        });
    }

    fn current_data_version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap_or(0)
    }

    fn read_conn(&self) -> parking_lot::MutexGuard<'_, Connection> {
        if let Some(readers) = self.readers.get() {
            if !readers.is_empty() {
                let idx = self.next_reader.fetch_add(1, Ordering::Relaxed) % readers.len();
                return readers[idx].lock();
            }
        }
        self.writer.lock()
    }

    pub fn load_bootstrap_core(&self) -> BootstrapCoreData {
        let conn = self.read_conn();
        let projects: Vec<Project> = conn
            .prepare_cached(
                "SELECT id, environment_id, name, monogram, path, created_at, updated_at FROM projects ORDER BY updated_at DESC",
            )
            .ok()
            .and_then(|mut s| s.query_map([], map_project).ok().map(|it| it.filter_map(Result::ok).collect()))
            .unwrap_or_default();

        let instances: Vec<ProviderInstance> = conn
            .prepare_cached(
                "SELECT id, name, display_name, badge, driver, enabled, show_in_usage, config_mode,
                        share_host_config, config_dir, account_dir, command, launch_args_json, env_json,
                        default_model, models_json, account_email, plan_label, cli_version, signed_in,
                        created_at, updated_at
                 FROM provider_instances ORDER BY created_at ASC",
            )
            .ok()
            .and_then(|mut s| s.query_map([], map_provider_instance).ok().map(|it| it.filter_map(Result::ok).collect()))
            .unwrap_or_default();

        let valid_usage_ids: HashSet<&str> = instances
            .iter()
            .filter(|i| i.enabled && i.show_in_usage)
            .map(|i| i.id.as_str())
            .collect();

        let threads: Vec<Thread> = conn
            .prepare_cached(&format!("SELECT {THREAD_COLS} FROM threads ORDER BY last_message_at DESC, updated_at DESC"))
            .ok()
            .and_then(|mut s| s.query_map([], map_thread).ok()
                .map(|it| it.filter_map(Result::ok).map(|thread| self.with_live_state(thread)).collect()))
            .unwrap_or_default();

        let usage: Vec<ProviderUsageSnapshot> = conn
            .prepare_cached(
                "SELECT provider_instance_id, environment_id, environment_name, provider_instance_name,
                        driver, display_name, badge, available, reason, message, windows_json, checked_at
                 FROM usage_snapshots ORDER BY display_name ASC",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map([], map_usage_snapshot)
                    .ok()
                    .map(|it| {
                        it.filter_map(Result::ok)
                            .filter(|u| valid_usage_ids.contains(u.provider_instance_id.as_str()))
                            .collect()
                    })
            })
            .unwrap_or_default();

        let processes: Vec<TrackedProcess> = conn
            .prepare_cached(
                "SELECT id, environment_id, environment_name, pid, creation_time, thread_id, thread_title,
                        label, command_line, cwd, ports_json, memory_mb, started_at, status
                 FROM tracked_processes ORDER BY started_at DESC",
            )
            .ok()
            .and_then(|mut s| s.query_map([], map_tracked_process).ok().map(|it| it.filter_map(Result::ok).collect()))
            .unwrap_or_default();

        let peers: Vec<EnvironmentPeer> = conn
            .prepare_cached(
                "SELECT id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                        tunnel_hostname, tunnel_running, token, created_at, updated_at
                 FROM peers ORDER BY created_at ASC",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map([], map_peer)
                    .ok()
                    .map(|it| it.filter_map(Result::ok).map(|p| p.peer).collect())
            })
            .unwrap_or_default();

        BootstrapCoreData {
            projects,
            instances,
            threads,
            usage,
            processes,
            peers,
        }
    }

    pub fn get_db_file_sizes(&self) -> (u64, u64) {
        let db_bytes = std::fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
        let wal_path = PathBuf::from(format!("{}-wal", self.db_path.display()));
        let wal_bytes = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
        (db_bytes, wal_bytes)
    }

    pub fn vacuum_if_fragmented(&self, min_freelist_bytes: u64) -> bool {
        let conn = self.writer.lock();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        if get_database_freelist_bytes(&conn) < min_freelist_bytes {
            return false;
        }
        conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;")
            .is_ok()
    }
}

