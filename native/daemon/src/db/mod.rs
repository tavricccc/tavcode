pub mod agent_sessions;
pub mod compaction;
mod remote_reports;
pub mod waits;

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
use serde_json::value::RawValue;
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

#[derive(Debug, Clone)]
pub struct StoredPeer {
    pub peer: EnvironmentPeer,
    pub token: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct ThreadListFilter {
    pub project_id: Option<String>,
    pub environment_id: Option<String>,
    pub status: Option<ThreadStatus>,
    pub parent_thread_id: Option<Option<String>>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct CreateThreadRecordInput {
    pub id: Option<String>,
    pub environment_id: String,
    pub environment_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub project_monogram: Option<String>,
    pub parent_thread_id: Option<String>,
    pub title: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub base_commit: Option<String>,
    pub provider_instance_id: String,
    pub provider_instance_name: String,
    pub provider_driver: DriverKind,
    pub provider_badge: String,
    pub model: String,
    pub thinking_level: ThinkingLevel,
    pub runtime_mode: RuntimeMode,
    pub acp_session_id: Option<String>,
    pub status: Option<ThreadStatus>,
}

#[derive(Debug, Clone, Default)]
pub struct ThreadPatch {
    pub title: Option<String>,
    pub branch: Option<Option<String>>,
    pub base_commit: Option<Option<String>>,
    pub worktree_path: Option<Option<String>>,
    pub provider_instance_id: Option<String>,
    pub provider_instance_name: Option<String>,
    pub provider_driver: Option<DriverKind>,
    pub provider_badge: Option<String>,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub runtime_mode: Option<RuntimeMode>,
    pub acp_session_id: Option<Option<String>>,
    pub status: Option<ThreadStatus>,
    pub settled: Option<bool>,
    pub dismissed: Option<bool>,
    pub unread: Option<bool>,
    pub auto_resume: Option<Option<ThreadAutoResume>>,
    pub diff_added: Option<i64>,
    pub diff_removed: Option<i64>,
    pub active_subagents: Option<i64>,
    pub total_subagents: Option<i64>,
    pub context_used: Option<i64>,
    pub context_max: Option<i64>,
    pub last_message_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub events: Vec<ThreadEvent>,
    pub before: i64,
    pub turns: Vec<ThreadEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<ThreadEvent>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawThreadEvent {
    pub seq: i64,
    pub id: String,
    pub thread_id: String,
    pub kind: String,
    pub payload: Box<RawValue>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawThreadPage {
    pub events: Vec<RawThreadEvent>,
    pub before: i64,
    pub turns: Vec<RawThreadEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<RawThreadEvent>,
}

pub struct BootstrapCoreData {
    pub projects: Vec<Project>,
    pub instances: Vec<ProviderInstance>,
    pub threads: Vec<Thread>,
    pub usage: Vec<ProviderUsageSnapshot>,
    pub processes: Vec<TrackedProcess>,
    pub peers: Vec<EnvironmentPeer>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSearchHit {
    pub thread_id: String,
    pub snippet: String,
    pub match_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummaryStats {
    pub total_events: i64,
    pub user_messages: i64,
    pub assistant_messages: i64,
    pub tool_calls: i64,
    pub last_seq: i64,
}

const MAX_SEARCH_INDEX_ENTRIES: usize = 16_384;
const MAX_SEARCH_INDEX_BYTES: usize = 8 * 1024 * 1024;

struct SearchEntry {
    seq: i64,
    thread_id: String,
    lower: String,
}

struct SearchIndex {
    gen: u64,
    data_version: i64,
    total_bytes: usize,
    entries: Vec<SearchEntry>,
}

enum SearchIndexState {
    Empty,
    Ready(SearchIndex),
    Oversized { gen: u64, data_version: i64 },
}

impl SearchIndex {
    fn new(gen: u64, data_version: i64) -> Self {
        Self {
            gen,
            data_version,
            total_bytes: 0,
            entries: Vec::new(),
        }
    }

    /// Returns `false` if inserting this entry would exceed bounded memory limits.
    fn try_push(&mut self, seq: i64, thread_id: String, kind: &str, payload_json: &str) -> bool {
        let text = extract_readable_text(kind, payload_json);
        if text.is_empty() {
            return true;
        }
        let lower = text.to_lowercase();
        let entry_bytes = lower.len() + thread_id.len() + 32;
        if self.entries.len() >= MAX_SEARCH_INDEX_ENTRIES
            || self.total_bytes.saturating_add(entry_bytes) > MAX_SEARCH_INDEX_BYTES
        {
            return false;
        }
        self.total_bytes += entry_bytes;
        self.entries.push(SearchEntry {
            seq,
            thread_id,
            lower,
        });
        true
    }
}

fn is_searchable_kind(kind: &str) -> bool {
    matches!(
        kind,
        "user_message" | "assistant_message" | "tool_call" | "error" | "system_notice"
    )
}

/// How much of a log the token statistics already cover.
pub struct TokenFile {
    pub stamp: String,
    pub offset: u64,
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
    /// Tasks end with the agent's process, so they are kept beside the database.
    pub fn set_background_tasks(&self, thread_id: &str, tasks: Vec<ThreadBackgroundTask>) {
        let mut all = self.background_tasks.write();
        if tasks.is_empty() {
            all.remove(thread_id);
        } else {
            all.insert(thread_id.to_owned(), tasks);
        }
    }

    fn with_live_state(&self, mut thread: Thread) -> Thread {
        if let Some(tasks) = self.background_tasks.read().get(&thread.id) {
            thread.background_tasks = tasks.clone();
        }
        if let Some(tasks) = self.own_tasks.read().get(&thread.id) {
            thread.background_tasks.extend(tasks.iter().cloned());
        }
        thread.asks = self.questions.read().contains_key(&thread.id);
        thread
    }

    /// Whether this changed anything.
    pub fn set_question(&self, thread_id: &str, request_id: &str, open: bool) -> bool {
        let mut all = self.questions.write();
        if open {
            return all.entry(thread_id.to_owned()).or_default().insert(request_id.to_owned());
        }
        let Some(asked) = all.get_mut(thread_id) else { return false };
        let removed = asked.remove(request_id);
        if asked.is_empty() {
            all.remove(thread_id);
        }
        removed
    }

    pub fn add_own_task(&self, thread_id: &str, task: ThreadBackgroundTask) {
        self.own_tasks.write().entry(thread_id.to_owned()).or_default().push(task);
    }

    pub fn remove_own_task(&self, thread_id: &str, task_id: &str) -> bool {
        let mut all = self.own_tasks.write();
        let Some(tasks) = all.get_mut(thread_id) else { return false };
        let before = tasks.len();
        tasks.retain(|task| task.id != task_id);
        let removed = tasks.len() < before;
        if tasks.is_empty() {
            all.remove(thread_id);
        }
        removed
    }

    /// Without what tavcode itself does.
    pub fn agent_tasks(&self, thread_id: &str) -> Vec<ThreadBackgroundTask> {
        self.background_tasks.read().get(thread_id).cloned().unwrap_or_default()
    }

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

    fn invalidate_search_index(&self) {
        self.search_index_gen.fetch_add(1, Ordering::AcqRel);
        *self.search_index.write() = SearchIndexState::Empty;
    }

    fn current_data_version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap_or(0)
    }

    fn build_search_index_locked(&self) {
        let _build_guard = self.search_build_lock.lock();
        let gen_before = self.search_index_gen.load(Ordering::Acquire);
        let conn = self.read_conn();
        let dv = Self::current_data_version(&conn);

        // Re-check under build lock in case another thread just finished building
        {
            let state = self.search_index.read();
            match &*state {
                SearchIndexState::Ready(idx) if idx.gen == gen_before && idx.data_version == dv => {
                    return;
                }
                SearchIndexState::Oversized { gen, data_version }
                    if *gen == gen_before && *data_version == dv =>
                {
                    return;
                }
                _ => {}
            }
        }

        let build_res: rusqlite::Result<Option<SearchIndex>> = (|| {
            let mut idx = SearchIndex::new(gen_before, dv);
            let mut stmt = conn.prepare_cached(
                "SELECT seq, thread_id, kind, payload_json FROM events
                 WHERE kind IN ('user_message', 'assistant_message', 'tool_call', 'error', 'system_notice')
                 ORDER BY seq ASC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let seq: i64 = r.get(0)?;
                let tid: String = r.get(1)?;
                let kind = r.get_ref(2)?.as_str()?;
                let pj = r.get_ref(3)?.as_str()?;
                if !idx.try_push(seq, tid, kind, pj) {
                    return Ok(None);
                }
            }
            Ok(Some(idx))
        })();
        drop(conn);

        // Do NOT commit on SQL error or if any write occurred during the build
        let Ok(maybe_idx) = build_res else {
            return;
        };
        let mut state = self.search_index.write();
        if self.search_index_gen.load(Ordering::Acquire) != gen_before {
            return;
        }
        *state = match maybe_idx {
            Some(idx) => SearchIndexState::Ready(idx),
            None => SearchIndexState::Oversized {
                gen: gen_before,
                data_version: dv,
            },
        };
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

    pub fn list_thread_statuses(&self) -> Vec<(String, ThreadStatus)> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached("SELECT id, status FROM threads") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let st: String = r.get(1)?;
            Ok((id, ThreadStatus::from_str_opt(&st).unwrap_or(ThreadStatus::Idle)))
        })
        .ok()
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn list_interrupted_thread_ids(&self) -> Vec<String> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id FROM threads WHERE status IN ('running', 'needs_approval', 'waiting_subagent')",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], |r| r.get::<_, String>(0))
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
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

    fn ensure_defaults(&self) {
        if self.get_kv::<Option<String>>("environmentId", None).is_none() {
            self.set_kv("environmentId", &format!("env_{}", random_hex(6)));
        }
        if self.get_kv::<Option<String>>("remoteAuthToken", None).is_none() {
            self.set_kv("remoteAuthToken", &random_base64url(24));
        }

        let count: i64 = {
            let conn = self.writer.lock();
            conn.query_row("SELECT COUNT(*) FROM provider_instances", [], |r| r.get(0))
                .unwrap_or(0)
        };
        if count == 0 {
            let _ = self.create_provider_instance_full(
                Some("inst_claude_shared".to_string()),
                "claude",
                Some("Claude"),
                Some("CL"),
                DriverKind::Claude,
                ConfigMode::Shared,
                true,
                true,
                true,
                None,
                None,
                None,
                None,
                None,
                None,
                vec![],
            );
            let _ = self.create_provider_instance_full(
                Some("inst_codex_shared".to_string()),
                "codex",
                Some("Codex"),
                Some("CX"),
                DriverKind::Codex,
                ConfigMode::Shared,
                true,
                true,
                true,
                None,
                None,
                None,
                None,
                None,
                None,
                vec![],
            );
            let _ = self.create_provider_instance_full(
                Some("inst_agy_shared".to_string()),
                "agy",
                Some("Antigravity"),
                Some("AG"),
                DriverKind::Antigravity,
                ConfigMode::Shared,
                true,
                true,
                true,
                None,
                None,
                None,
                None,
                None,
                None,
                vec![],
            );
        }
    }

    // -------------------- KV Settings --------------------

    pub fn get_kv<T: DeserializeOwned>(&self, key: &str, fallback: T) -> T {
        let conn = self.read_conn();
        let raw: Option<String> = conn
            .prepare_cached("SELECT value_json FROM kv_settings WHERE key = ?1")
            .ok()
            .and_then(|mut s| s.query_row(params![key], |r| r.get(0)).optional().ok().flatten());
        match raw {
            Some(s) => serde_json::from_str(&s).unwrap_or(fallback),
            None => fallback,
        }
    }

    pub fn set_kv<T: Serialize>(&self, key: &str, value: &T) {
        let conn = self.writer.lock();
        let json = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
        if let Ok(mut stmt) = conn.prepare_cached(
            "INSERT INTO kv_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        ) {
            let _ = stmt.execute(params![key, json, now_iso()]);
        };
        drop(conn);
        match key {
            "environmentId" => *self.env_id_cache.write() = None,
            "appSettings" | "tunnelToken" | "voiceApiKey" => {
                let mut guard = self.settings_cache.write();
                self.settings_gen.fetch_add(1, Ordering::SeqCst);
                *guard = None;
            }
            _ => {}
        }
    }

    pub fn get_environment_id(&self) -> String {
        if let Some(ref cached) = *self.env_id_cache.read() {
            return cached.clone();
        }
        let val = self.get_kv("environmentId", "env_local".to_string());
        *self.env_id_cache.write() = Some(val.clone());
        val
    }

    pub fn get_remote_auth_token(&self) -> String {
        // Never cache credentials to avoid stale-token races across rotations.
        self.get_kv("remoteAuthToken", String::new())
    }

    pub fn get_tunnel_token(&self) -> String {
        self.get_kv("tunnelToken", String::new())
    }

    pub fn set_tunnel_token(&self, token: &str) {
        self.set_kv("tunnelToken", &token.trim().to_string());
    }

    pub fn get_voice_api_key(&self) -> String {
        self.get_kv("voiceApiKey", String::new())
    }

    pub fn set_voice_api_key(&self, key: &str) {
        self.set_kv("voiceApiKey", &key.trim().to_string());
    }

    pub fn get_custom_runtime_paths(&self) -> HashMap<DriverKind, String> {
        self.get_kv("customRuntimePaths", HashMap::new())
    }

    pub fn set_custom_runtime_path(&self, driver: DriverKind, binary_path: Option<&str>) {
        let mut current = self.get_custom_runtime_paths();
        if let Some(p) = binary_path.map(str::trim).filter(|s| !s.is_empty()) {
            current.insert(driver, p.to_string());
        } else {
            current.remove(&driver);
        }
        self.set_kv("customRuntimePaths", &current);
    }

    pub fn get_app_settings(&self) -> AppSettings {
        if let Some(ref cached) = *self.settings_cache.read() {
            return cached.clone();
        }
        let gen = self.settings_gen.load(Ordering::SeqCst);
        let default_host = hostname::get()
            .ok()
            .and_then(|s| s.into_string().ok())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "tavcode".to_string());

        let saved: Value = self.get_kv("appSettings", json!({}));
        let obj = saved.as_object();
        let get_str = |k: &str, d: &str| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| d.to_string())
        };
        let get_bool = |k: &str, d: bool| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_bool())
                .unwrap_or(d)
        };
        let get_u64 = |k: &str, d: u64| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_u64())
                .unwrap_or(d)
        };

        let mut auto_clean_days = get_u64("autoCleanWorktreeDays", 7);
        let mut auto_clean_merged = get_bool("autoCleanMergedWorktrees", true);
        if obj.and_then(|m| m.get("autoCleanWorktreeDays")).is_none()
            && obj.and_then(|m| m.get("autoCleanMergedWorktrees")).and_then(|v| v.as_bool()) == Some(false)
        {
            auto_clean_days = 0;
        } else if obj.and_then(|m| m.get("autoCleanWorktreeDays")).and_then(|v| v.as_u64()).is_some() {
            auto_clean_merged = auto_clean_days > 0;
        }

        let res = AppSettings {
            environment_name: get_str("environmentName", &default_host),
            appearance: get_str("appearance", "light"),
            active_theme_id: get_str("activeThemeId", "default"),
            auto_start_daemon: get_bool("autoStartDaemon", false),
            close_to_tray: get_bool("closeToTray", true),
            notifications_enabled: get_bool("notificationsEnabled", true),
            only_notify_when_needs_you: get_bool("onlyNotifyWhenNeedsYou", false),
            default_editor: get_str("defaultEditor", "code"),
            auto_compact_idle_minutes: get_u64("autoCompactIdleMinutes", 45),
            auto_compact_min_tokens: get_u64("autoCompactMinTokens", 30_000),
            auto_resume_enabled: get_bool("autoResumeEnabled", true),
            auto_clean_merged_worktrees: auto_clean_merged,
            auto_clean_worktree_days: auto_clean_days,
            agent_idle_shutdown_minutes: get_u64("agentIdleShutdownMinutes", 60),
            compact_completed_turns: get_bool("compactCompletedTurns", true),
            auto_clean_temp_uploads_hours: get_u64("autoCleanTempUploadsHours", 72),
            voice_base_url: get_str("voiceBaseUrl", "https://generativelanguage.googleapis.com/v1beta"),
            voice_model: get_str("voiceModel", "gemini-2.5-flash"),
            voice_thinking_level: get_str("voiceThinkingLevel", "off"),
            voice_prompt: get_str(
                "voicePrompt",
                "請將這段語音精準轉錄為繁體中文（保留原本的英文專有名詞、技術術語、程式碼與路徑）。去除明顯贅字與口吃，直接輸出整理後的純文字，不要加任何說明或引號。",
            ),
            voice_record_mode: match get_str("voiceRecordMode", "unlimited").as_str() {
                "chunked" => "chunked".to_string(),
                "limit" => "limit".to_string(),
                _ => "unlimited".to_string(),
            },
            voice_segment_seconds: get_u64("voiceSegmentSeconds", 60).clamp(5, 600),
            has_voice_api_key: !self.get_voice_api_key().is_empty(),
            tunnel_enabled: get_bool("tunnelEnabled", false),
            tunnel_hostname: get_str("tunnelHostname", ""),
            has_tunnel_token: !self.get_tunnel_token().is_empty(),
            remote_auth_enabled: get_bool("remoteAuthEnabled", true),
            lan_enabled: get_bool("lanEnabled", false),
        };
        let mut guard = self.settings_cache.write();
        if self.settings_gen.load(Ordering::SeqCst) == gen {
            *guard = Some(res.clone());
        }
        res
    }

    pub fn update_app_settings(&self, patch: &Value) -> AppSettings {
        if let Some(obj) = patch.as_object() {
            if let Some(tok) = obj.get("tunnelToken") {
                if let Some(s) = tok.as_str() {
                    self.set_tunnel_token(s);
                } else if tok.is_null() {
                    self.set_tunnel_token("");
                }
            }
            if let Some(vk) = obj.get("voiceApiKey") {
                if let Some(s) = vk.as_str() {
                    self.set_voice_api_key(s);
                } else if vk.is_null() {
                    self.set_voice_api_key("");
                }
            }

            let mut current = match self.get_kv::<Value>("appSettings", json!({})) {
                Value::Object(m) => m,
                _ => serde_json::Map::new(),
            };

            for (k, v) in obj {
                if matches!(
                    k.as_str(),
                    "hasTunnelToken" | "tunnelToken" | "hasVoiceApiKey" | "voiceApiKey"
                ) {
                    continue;
                }
                current.insert(k.clone(), v.clone());
            }

            if let Some(days) = obj.get("autoCleanWorktreeDays").and_then(|v| v.as_u64()) {
                current.insert("autoCleanMergedWorktrees".to_string(), Value::Bool(days > 0));
            } else if let Some(flag) = obj.get("autoCleanMergedWorktrees").and_then(|v| v.as_bool()) {
                let cur_days = current
                    .get("autoCleanWorktreeDays")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(7);
                let next_days = if flag {
                    if cur_days > 0 { cur_days } else { 7 }
                } else {
                    0
                };
                current.insert(
                    "autoCleanWorktreeDays".to_string(),
                    Value::Number(next_days.into()),
                );
            }

            if let Some(mode) = obj.get("voiceRecordMode").and_then(|v| v.as_str()) {
                let normalized = match mode {
                    "chunked" => "chunked",
                    "limit" => "limit",
                    _ => "unlimited",
                };
                current.insert(
                    "voiceRecordMode".to_string(),
                    Value::String(normalized.to_string()),
                );
            }
            if let Some(secs) = obj.get("voiceSegmentSeconds").and_then(|v| v.as_u64()) {
                current.insert(
                    "voiceSegmentSeconds".to_string(),
                    Value::Number(secs.clamp(5, 600).into()),
                );
            }

            self.set_kv("appSettings", &Value::Object(current));
        }
        self.get_app_settings()
    }

    // -------------------- Custom MCP Servers --------------------

    pub fn get_custom_mcp_servers(&self) -> Vec<CustomMcpServerConfig> {
        self.get_kv("customMcpServers", Vec::new())
    }

    pub fn upsert_custom_mcp_server(
        &self,
        mut server: CustomMcpServerConfig,
    ) -> Result<Vec<CustomMcpServerConfig>, String> {
        let name = server.name.trim().to_string();
        if name.is_empty() || name == "tavcode" {
            return Err("Invalid MCP server name".to_string());
        }
        server.name = name.clone();
        if server.enabled.is_none() {
            server.enabled = Some(true);
        }
        let mut list: Vec<_> = self
            .get_custom_mcp_servers()
            .into_iter()
            .filter(|s| s.name != name)
            .collect();
        list.push(server);
        self.set_kv("customMcpServers", &list);
        Ok(list)
    }

    pub fn remove_custom_mcp_server(&self, name: &str) -> Vec<CustomMcpServerConfig> {
        let trimmed = name.trim();
        let list: Vec<_> = self
            .get_custom_mcp_servers()
            .into_iter()
            .filter(|s| s.name != trimmed)
            .collect();
        self.set_kv("customMcpServers", &list);
        list
    }

    // -------------------- Scheduled Tasks --------------------

    pub fn create_scheduled_task(
        &self,
        thread_id: &str,
        prompt: &str,
        run_at: &str,
        cron: Option<&str>,
        max_runs: Option<i64>,
    ) -> ScheduledTaskRecord {
        let id = format!("sch_{}", random_hex(5));
        let created_at = now_iso();
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO scheduled_tasks (id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 1, ?7)",
                params![id, thread_id, prompt, run_at, cron, max_runs, created_at],
            );
        }
        self.get_scheduled_task(&id).unwrap()
    }

    pub fn get_scheduled_task(&self, id: &str) -> Option<ScheduledTaskRecord> {
        let conn = self.read_conn();
        let res = conn.prepare_cached("SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused FROM scheduled_tasks WHERE id = ?1")
            .ok()?
            .query_row(params![id], map_scheduled_task)
            .optional()
            .ok()
            .flatten();
        res
    }

    pub fn list_scheduled_tasks(
        &self,
        thread_id: Option<&str>,
        active_only: bool,
    ) -> Vec<ScheduledTaskRecord> {
        let conn = self.read_conn();
        let (sql, p): (&str, Vec<&str>) = match (thread_id, active_only) {
            (Some(tid), true) => (
                "SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused FROM scheduled_tasks WHERE thread_id = ?1 AND active = 1 ORDER BY run_at ASC",
                vec![tid],
            ),
            (Some(tid), false) => (
                "SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused FROM scheduled_tasks WHERE thread_id = ?1 ORDER BY run_at ASC",
                vec![tid],
            ),
            (None, true) => (
                "SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused FROM scheduled_tasks WHERE active = 1 ORDER BY run_at ASC",
                vec![],
            ),
            (None, false) => (
                "SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused FROM scheduled_tasks ORDER BY run_at ASC",
                vec![],
            ),
        };
        let mut stmt = match conn.prepare_cached(sql) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        if p.is_empty() {
            stmt.query_map([], map_scheduled_task)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        } else {
            stmt.query_map(params![p[0]], map_scheduled_task)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        }
    }

    pub fn list_due_scheduled_tasks(&self, now_iso_str: &str) -> Vec<ScheduledTaskRecord> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at, last_run_at, paused
             FROM scheduled_tasks WHERE active = 1 AND paused = 0 AND run_at <= ?1 ORDER BY run_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map(params![now_iso_str], map_scheduled_task)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn mark_scheduled_task_run(
        &self,
        id: &str,
        next_run_at: Option<&str>,
    ) -> Option<ScheduledTaskRecord> {
        let existing = self.get_scheduled_task(id)?;
        let runs = existing.runs + 1;
        let exhausted = existing.max_runs.map(|m| runs >= m).unwrap_or(false);
        let active = !exhausted && next_run_at.is_some();
        let ts = now_iso();
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "UPDATE scheduled_tasks SET runs = ?1, last_run_at = ?2, run_at = ?3, active = ?4 WHERE id = ?5",
                params![
                    runs,
                    ts,
                    next_run_at.unwrap_or(&existing.run_at),
                    if active { 1 } else { 0 },
                    id
                ],
            );
        }
        self.get_scheduled_task(id)
    }

    /// Changes what a task does and when. Leaves the run count to the scheduler.
    pub fn update_scheduled_task(&self, task: &ScheduledTaskRecord) -> bool {
        let conn = self.writer.lock();
        conn.execute(
            "UPDATE scheduled_tasks SET prompt = ?1, run_at = ?2, cron = ?3, max_runs = ?4, paused = ?5 WHERE id = ?6 AND active = 1",
            params![task.prompt, task.run_at, task.cron, task.max_runs, task.paused, task.id],
        )
        .is_ok_and(|n| n > 0)
    }

    pub fn cancel_scheduled_task(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        conn.execute(
            "UPDATE scheduled_tasks SET active = 0 WHERE id = ?1 AND active = 1",
            params![id],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    // -------------------- Projects --------------------

    pub fn list_projects(&self) -> Vec<Project> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, environment_id, name, monogram, path, created_at, updated_at FROM projects ORDER BY updated_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_project)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_project(&self, id: &str) -> Option<Project> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, environment_id, name, monogram, path, created_at, updated_at FROM projects WHERE id = ?1",
        )
        .ok()?
        .query_row(params![id], map_project)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn find_project_by_path(&self, project_path: &str) -> Option<Project> {
        let norm = normalize_path_key(project_path);
        self.list_projects()
            .into_iter()
            .find(|p| normalize_path_key(&p.path) == norm)
    }

    pub fn ensure_project_for_cwd(&self, environment_id: &str, cwd: &str) -> Project {
        if let Some(existing) = self.find_project_by_path(cwd) {
            return existing;
        }
        let abs = std::fs::canonicalize(cwd)
            .unwrap_or_else(|_| PathBuf::from(cwd));
        let clean_abs = strip_win_verbatim(&abs);
        let name = clean_abs
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("project")
            .to_string();
        self.create_project(environment_id, &name, &clean_abs.to_string_lossy(), None)
    }

    pub fn create_project(
        &self,
        environment_id: &str,
        name: &str,
        path_str: &str,
        monogram: Option<&str>,
    ) -> Project {
        let id = format!("prj_{}", random_hex(5));
        let ts = now_iso();
        let mono = monogram
            .map(|m| m.chars().take(2).collect::<String>().to_ascii_uppercase())
            .unwrap_or_else(|| derive_badge(name));
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO projects (id, environment_id, name, monogram, path, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, environment_id, name, mono, path_str, ts, ts],
            );
        }
        self.get_project(&id).unwrap()
    }

    // -------------------- Provider Instances --------------------

    pub fn list_provider_instances(&self) -> Vec<ProviderInstance> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, name, display_name, badge, driver, enabled, show_in_usage, config_mode,
                    share_host_config, config_dir, account_dir, command, launch_args_json, env_json,
                    default_model, models_json, account_email, plan_label, cli_version, signed_in,
                    created_at, updated_at
             FROM provider_instances ORDER BY created_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_provider_instance)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_provider_instance(&self, id_or_name: &str) -> Option<ProviderInstance> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, name, display_name, badge, driver, enabled, show_in_usage, config_mode,
                    share_host_config, config_dir, account_dir, command, launch_args_json, env_json,
                    default_model, models_json, account_email, plan_label, cli_version, signed_in,
                    created_at, updated_at
             FROM provider_instances WHERE id = ?1 OR lower(name) = lower(?2)",
        )
        .ok()?
        .query_row(params![id_or_name, id_or_name], map_provider_instance)
        .optional()
        .ok()
        .flatten();
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_provider_instance_full(
        &self,
        id: Option<String>,
        raw_name: &str,
        display_name: Option<&str>,
        badge: Option<&str>,
        driver: DriverKind,
        config_mode: ConfigMode,
        share_host_config: bool,
        enabled: bool,
        show_in_usage: bool,
        config_dir: Option<String>,
        account_dir: Option<String>,
        command: Option<String>,
        launch_args: Option<Vec<String>>,
        env: Option<HashMap<String, String>>,
        default_model: Option<String>,
        models: Vec<ProviderModelInfo>,
    ) -> Result<ProviderInstance, String> {
        let name = normalize_instance_name(raw_name);
        if name.is_empty() {
            return Err("Instance name cannot be empty".to_string());
        }
        {
            let conn = self.writer.lock();
            let exists: Option<String> = conn
                .query_row(
                    "SELECT id FROM provider_instances WHERE lower(name) = lower(?1)",
                    params![name],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            if exists.is_some() {
                return Err(format!("Provider instance name \"{name}\" already exists"));
            }

            let id = id.unwrap_or_else(|| format!("inst_{}", random_hex(5)));
            let disp = display_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&name)
                .to_string();
            let bdg: String = badge
                .map(|b| b.to_ascii_uppercase())
                .unwrap_or_else(|| derive_badge(&disp))
                .chars()
                .take(3)
                .collect();
            let def_model = default_model.or_else(|| models.first().map(|m| m.id.clone()));
            let ts = now_iso();
            let launch_args_json = launch_args.map(|v| serde_json::to_string(&v).unwrap_or_default());
            let env_json = env.map(|v| serde_json::to_string(&v).unwrap_or_default());
            let models_json = serde_json::to_string(&models).unwrap_or_else(|_| "[]".to_string());

            conn.execute(
                "INSERT INTO provider_instances (
                    id, name, display_name, badge, driver, enabled, show_in_usage,
                    config_mode, share_host_config, config_dir, account_dir, command,
                    launch_args_json, env_json, default_model, models_json,
                    account_email, plan_label, cli_version, signed_in, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL, NULL, NULL, NULL, ?17, ?18)",
                params![
                    id,
                    name,
                    disp,
                    bdg,
                    driver.as_str(),
                    if enabled { 1 } else { 0 },
                    if show_in_usage { 1 } else { 0 },
                    config_mode.as_str(),
                    if share_host_config { 1 } else { 0 },
                    config_dir,
                    account_dir,
                    command,
                    launch_args_json,
                    env_json,
                    def_model,
                    models_json,
                    ts,
                    ts
                ],
            )
            .map_err(|e| e.to_string())?;
            drop(conn);
            return self
                .get_provider_instance(&id)
                .ok_or_else(|| "Failed to load created instance".to_string());
        }
    }

    pub fn update_provider_instance_json(
        &self,
        id: &str,
        patch: &Value,
    ) -> Result<Option<ProviderInstance>, String> {
        let Some(existing) = self.get_provider_instance(id) else {
            return Ok(None);
        };
        let obj = patch.as_object();
        let mut next_name = existing.name.clone();
        if let Some(raw_n) = obj.and_then(|m| m.get("name")).and_then(|v| v.as_str()) {
            let norm = normalize_instance_name(raw_n);
            if norm.is_empty() {
                return Err("Instance name cannot be empty".to_string());
            }
            let conn = self.writer.lock();
            let conflict: Option<String> = conn
                .query_row(
                    "SELECT id FROM provider_instances WHERE lower(name) = lower(?1) AND id != ?2",
                    params![norm, existing.id],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            if conflict.is_some() {
                return Err(format!("Provider instance name \"{norm}\" already exists"));
            }
            next_name = norm;
        }

        let display_name = obj
            .and_then(|m| m.get("displayName"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or(existing.display_name);
        let badge: String = obj
            .and_then(|m| m.get("badge"))
            .and_then(|v| v.as_str())
            .map(|b| b.to_ascii_uppercase().chars().take(3).collect())
            .unwrap_or(existing.badge);
        let enabled = obj
            .and_then(|m| m.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.enabled);
        let show_in_usage = obj
            .and_then(|m| m.get("showInUsage"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.show_in_usage);
        let config_mode = obj
            .and_then(|m| m.get("configMode"))
            .and_then(|v| v.as_str())
            .map(ConfigMode::from_str_lossy)
            .unwrap_or(existing.config_mode);
        let share_host_config = obj
            .and_then(|m| m.get("shareHostConfig"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.share_host_config.unwrap_or(true));

        let opt_str = |key: &str, cur: Option<String>| -> Option<String> {
            match obj.and_then(|m| m.get(key)) {
                None => cur,
                Some(Value::Null) => None,
                Some(v) => v.as_str().map(String::from),
            }
        };
        let config_dir = opt_str("configDir", existing.config_dir);
        let account_dir = opt_str("accountDir", existing.account_dir);
        let command = opt_str("command", existing.command);
        let default_model = opt_str("defaultModel", existing.default_model);
        let account_email = opt_str("accountEmail", existing.account_email);
        let plan_label = opt_str("planLabel", existing.plan_label);
        let cli_version = opt_str("cliVersion", existing.cli_version);

        let launch_args_json = match obj.and_then(|m| m.get("launchArgs")) {
            None => existing.launch_args.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let env_json = match obj.and_then(|m| m.get("env")) {
            None => existing.env.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let models_json = match obj.and_then(|m| m.get("models")) {
            None => existing.models.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let signed_in: Option<i64> = match obj.and_then(|m| m.get("signedIn")) {
            None => existing.signed_in.map(|b| if b { 1 } else { 0 }),
            Some(Value::Null) => None,
            Some(v) => v.as_bool().map(|b| if b { 1 } else { 0 }),
        };

        let ts = now_iso();
        {
            let conn = self.writer.lock();
            conn.execute(
                "UPDATE provider_instances SET
                    name = ?1, display_name = ?2, badge = ?3, enabled = ?4, show_in_usage = ?5,
                    config_mode = ?6, share_host_config = ?7, config_dir = ?8, account_dir = ?9,
                    command = ?10, launch_args_json = ?11, env_json = ?12, default_model = ?13,
                    models_json = ?14, account_email = ?15, plan_label = ?16, cli_version = ?17,
                    signed_in = ?18, updated_at = ?19
                 WHERE id = ?20",
                params![
                    next_name,
                    display_name,
                    badge,
                    if enabled { 1 } else { 0 },
                    if show_in_usage { 1 } else { 0 },
                    config_mode.as_str(),
                    if share_host_config { 1 } else { 0 },
                    config_dir,
                    account_dir,
                    command,
                    launch_args_json,
                    env_json,
                    default_model,
                    models_json,
                    account_email,
                    plan_label,
                    cli_version,
                    signed_in,
                    ts,
                    existing.id
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(self.get_provider_instance(&existing.id))
    }

    pub fn delete_provider_instance(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        let changed = conn
            .execute("DELETE FROM provider_instances WHERE id = ?1", params![id])
            .unwrap_or(0);
        if changed > 0 {
            let _ = conn.execute(
                "DELETE FROM usage_snapshots WHERE provider_instance_id = ?1",
                params![id],
            );
            true
        } else {
            false
        }
    }

    // -------------------- Threads --------------------

    pub fn create_thread(&self, input: CreateThreadRecordInput) -> Thread {
        let id = if let Some(explicit) = input.id {
            explicit
        } else {
            let conn = self.writer.lock();
            let mut chosen = None;
            for _ in 0..10 {
                let candidate = make_short_thread_id();
                let exists: Option<i64> = conn
                    .query_row("SELECT 1 FROM threads WHERE id = ?1", params![candidate], |r| r.get(0))
                    .optional()
                    .unwrap_or(None);
                if exists.is_none() {
                    chosen = Some(candidate);
                    break;
                }
            }
            chosen.unwrap_or_else(|| format!("thr_{}", random_hex(6)))
        };

        let ts = now_iso();
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO threads (
                    id, environment_id, environment_name, project_id, project_name, project_monogram,
                    parent_thread_id, title, cwd, worktree_path, branch, base_commit,
                    provider_instance_id, provider_instance_name, provider_driver, provider_badge,
                    model, thinking_level, runtime_mode, acp_session_id, status,
                    unread, diff_added, diff_removed, active_subagents, total_subagents,
                    context_used, context_max, created_at, updated_at, last_message_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21,
                    0, 0, 0, 0, 0, -1, 0, ?22, ?23, ?24
                 )",
                params![
                    id,
                    input.environment_id,
                    input.environment_name,
                    input.project_id,
                    input.project_name,
                    input.project_monogram,
                    input.parent_thread_id,
                    input.title,
                    input.cwd,
                    input.worktree_path,
                    input.branch,
                    input.base_commit,
                    input.provider_instance_id,
                    input.provider_instance_name,
                    input.provider_driver.as_str(),
                    input.provider_badge,
                    input.model,
                    input.thinking_level.as_str(),
                    input.runtime_mode.as_str(),
                    input.acp_session_id,
                    input.status.unwrap_or(ThreadStatus::Idle).as_str(),
                    ts,
                    ts,
                    ts
                ],
            );
        }

        if let Some(ref parent_id) = input.parent_thread_id {
            self.recompute_subagent_counts(parent_id);
        }

        self.get_thread(&id).unwrap()
    }

    pub fn thread_exists(&self, id: &str) -> bool {
        let conn = self.read_conn();
        let res = conn
            .prepare_cached("SELECT 1 FROM threads WHERE id = ?1")
            .ok()
            .and_then(|mut s| s.query_row(params![id], |r| r.get::<_, i64>(0)).optional().ok().flatten())
            .is_some();
        res
    }

    pub fn get_thread(&self, id: &str) -> Option<Thread> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(&format!("SELECT {THREAD_COLS} FROM threads WHERE id = ?1"))
            .ok()?
            .query_row(params![id], map_thread)
            .optional()
            .ok()
            .flatten()
            .map(|thread| self.with_live_state(thread));
        res
    }

    pub fn list_threads(&self, filter: &ThreadListFilter) -> Vec<Thread> {
        let mut clauses: Vec<String> = Vec::new();
        let mut values: Vec<String> = Vec::new();
        if let Some(ref pid) = filter.project_id {
            values.push(pid.clone());
            clauses.push(format!("project_id = ?{}", values.len()));
        }
        if let Some(ref eid) = filter.environment_id {
            values.push(eid.clone());
            clauses.push(format!("environment_id = ?{}", values.len()));
        }
        if let Some(st) = filter.status {
            values.push(st.as_str().to_string());
            clauses.push(format!("status = ?{}", values.len()));
        }
        if let Some(ref parent) = filter.parent_thread_id {
            match parent {
                None => clauses.push("parent_thread_id IS NULL".to_string()),
                Some(pid) => {
                    values.push(pid.clone());
                    clauses.push(format!("parent_thread_id = ?{}", values.len()));
                }
            }
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let limit_sql = filter
            .limit
            .map(|l| format!("LIMIT {}", l.clamp(1, 500)))
            .unwrap_or_default();
        let sql = format!(
            "SELECT {THREAD_COLS} FROM threads {where_sql} ORDER BY last_message_at DESC, updated_at DESC {limit_sql}"
        );
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(&sql) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let param_refs: Vec<&dyn rusqlite::ToSql> =
            values.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        stmt.query_map(param_refs.as_slice(), map_thread)
            .ok()
            .map(|it| it.filter_map(Result::ok).map(|thread| self.with_live_state(thread)).collect())
            .unwrap_or_default()
    }

    pub fn list_auto_resume_threads(&self) -> Vec<Thread> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(&format!(
            "SELECT {THREAD_COLS} FROM threads WHERE auto_resume_json IS NOT NULL"
        )) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_thread)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn list_child_threads(&self, parent_thread_id: &str) -> Vec<Thread> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(&format!(
            "SELECT {THREAD_COLS} FROM threads WHERE parent_thread_id = ?1 ORDER BY created_at ASC"
        )) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map(params![parent_thread_id], map_thread)
            .ok()
            .map(|it| it.filter_map(Result::ok).map(|thread| self.with_live_state(thread)).collect())
            .unwrap_or_default()
    }

    // Only replace the default or the original prompt preview, never a custom name.
    pub fn apply_agent_title(&self, id: &str, title: &str) -> rusqlite::Result<Option<Thread>> {
        let changed = self.writer.lock().execute(
            "UPDATE threads SET title = ?2, updated_at = ?3
             WHERE id = ?1 AND title != ?2 AND (title = '新對話' OR title = (
                 SELECT substr(trim(json_extract(payload_json, '$.content'), char(9,10,13,32)), 1, 48)
                 FROM events WHERE thread_id = ?1 AND kind = 'user_message' ORDER BY seq LIMIT 1
             ))",
            params![id, title, now_iso()],
        )?;
        Ok(if changed > 0 { self.get_thread(id) } else { None })
    }

    /// Corrects the line counts without marking the thread as updated.
    pub fn set_diff_counts(&self, id: &str, added: i64, removed: i64) -> Option<Thread> {
        self.writer
            .lock()
            .execute(
                "UPDATE threads SET diff_added = ?2, diff_removed = ?3 WHERE id = ?1",
                params![id, added, removed],
            )
            .ok()?;
        self.get_thread(id)
    }

    pub fn update_thread(&self, id: &str, patch: ThreadPatch) -> Option<Thread> {
        let existing = self.get_thread(id)?;
        let ts = now_iso();
        let status_changed = patch.status.is_some();
        let news = status_changed || patch.unread == Some(true) || patch.auto_resume.is_some();
        let dismissed = patch.dismissed.unwrap_or(existing.dismissed && !news);

        let auto_resume_json = match patch.auto_resume {
            None => existing
                .auto_resume
                .as_ref()
                .and_then(|a| serde_json::to_string(a).ok()),
            Some(None) => None,
            Some(Some(ref a)) => serde_json::to_string(a).ok(),
        };

        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "UPDATE threads SET
                    title = COALESCE(?1, title), branch = ?2, base_commit = ?3, worktree_path = ?4,
                    provider_instance_id = ?5, provider_instance_name = ?6,
                    provider_driver = ?7, provider_badge = ?8,
                    model = ?9, thinking_level = ?10, runtime_mode = ?11,
                    acp_session_id = ?12, status = ?13, settled = ?14, unread = ?15,
                    auto_resume_json = ?16, diff_added = ?17, diff_removed = ?18,
                    active_subagents = ?19, total_subagents = ?20,
                    context_used = ?21, context_max = ?22, updated_at = ?23, last_message_at = ?24,
                    dismissed = ?25
                 WHERE id = ?26",
                params![
                    patch.title,
                    patch.branch.unwrap_or(existing.branch),
                    patch.base_commit.unwrap_or(existing.base_commit),
                    patch.worktree_path.unwrap_or(existing.worktree_path),
                    patch.provider_instance_id.unwrap_or(existing.provider_instance_id),
                    patch.provider_instance_name.unwrap_or(existing.provider_instance_name),
                    patch.provider_driver.unwrap_or(existing.provider_driver).as_str(),
                    patch.provider_badge.unwrap_or(existing.provider_badge),
                    patch.model.unwrap_or(existing.model),
                    patch.thinking_level.unwrap_or(existing.thinking_level).as_str(),
                    patch.runtime_mode.unwrap_or(existing.runtime_mode).as_str(),
                    patch.acp_session_id.unwrap_or(existing.acp_session_id),
                    patch.status.unwrap_or(existing.status).as_str(),
                    if patch.settled.unwrap_or(existing.settled) { 1 } else { 0 },
                    if patch.unread.unwrap_or(existing.unread) { 1 } else { 0 },
                    auto_resume_json,
                    patch.diff_added.unwrap_or(existing.diff_added),
                    patch.diff_removed.unwrap_or(existing.diff_removed),
                    patch.active_subagents.unwrap_or(existing.active_subagents),
                    patch.total_subagents.unwrap_or(existing.total_subagents),
                    patch.context_used.unwrap_or(existing.context_used),
                    patch.context_max.unwrap_or(existing.context_max),
                    ts,
                    patch.last_message_at.unwrap_or(existing.last_message_at),
                    dismissed,
                    id
                ],
            );
        }

        if let (Some(ref parent_id), true) = (&existing.parent_thread_id, status_changed) {
            self.recompute_subagent_counts(parent_id);
        }

        self.get_thread(id)
    }

    pub fn recompute_subagent_counts(&self, parent_thread_id: &str) -> Option<Thread> {
        let (total, active): (i64, i64) = {
            let conn = self.read_conn();
            conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status IN ('running', 'waiting_subagent', 'needs_approval') THEN 1 ELSE 0 END), 0)
                 FROM threads WHERE parent_thread_id = ?1",
                params![parent_thread_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0, 0))
        };
        self.update_thread(
            parent_thread_id,
            ThreadPatch {
                total_subagents: Some(total),
                active_subagents: Some(active),
                ..Default::default()
            },
        )
    }

    pub fn set_bot(&self, id: &str, enabled: bool) -> rusqlite::Result<Option<Thread>> {
        {
            let mut conn = self.writer.lock();
            let tx = conn.transaction()?;
            if tx.execute(
                "UPDATE threads SET updated_at = ?1 WHERE id = ?2 AND parent_thread_id IS NULL",
                params![now_iso(), id],
            )? == 0 {
                return Ok(None);
            }
            if enabled {
                tx.execute("INSERT OR IGNORE INTO bot_threads(thread_id) VALUES (?1)", [id])?;
            } else {
                tx.execute("DELETE FROM bot_threads WHERE thread_id = ?1", [id])?;
            }
            tx.commit()?;
        }
        Ok(self.get_thread(id))
    }

    pub fn delete_thread(&self, id: &str) -> bool {
        let Some(existing) = self.get_thread(id) else {
            return false;
        };
        let deleted = {
            let conn = self.writer.lock();
            conn.execute("DELETE FROM threads WHERE id = ?1", params![id])
                .map(|n| n > 0)
                .unwrap_or(false)
        };
        if deleted {
            self.invalidate_search_index();
        }
        if let Some(ref parent_id) = existing.parent_thread_id {
            self.recompute_subagent_counts(parent_id);
        }
        deleted
    }

    // -------------------- Events --------------------

    pub fn append_event(
        &self,
        thread_id: &str,
        kind: &str,
        payload: Value,
        explicit_id: Option<String>,
    ) -> ThreadEvent {
        let id = explicit_id.unwrap_or_else(|| format!("evt_{}", random_hex(6)));
        let created_at = now_iso();
        let payload_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        let seq = {
            let conn = self.writer.lock();
            let mut stmt = conn
                .prepare_cached(
                    "INSERT INTO events (id, thread_id, kind, payload_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .unwrap();
            let _ = stmt.execute(params![id, thread_id, kind, payload_json, created_at]);
            let seq = conn.last_insert_rowid();
            if kind == "user_message" || kind == "assistant_message" {
                if let Ok(mut u) = conn.prepare_cached(
                    "UPDATE threads SET last_message_at = ?1, updated_at = ?2 WHERE id = ?3",
                ) {
                    let _ = u.execute(params![created_at, created_at, thread_id]);
                }
            }
            seq
        };
        if is_searchable_kind(kind) {
            let new_gen = self.search_index_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let mut state = self.search_index.write();
            match &mut *state {
                SearchIndexState::Ready(idx) => {
                    if idx.try_push(seq, thread_id.to_string(), kind, &payload_json) {
                        idx.gen = new_gen;
                    } else {
                        let dv = idx.data_version;
                        *state = SearchIndexState::Oversized {
                            gen: new_gen,
                            data_version: dv,
                        };
                    }
                }
                SearchIndexState::Oversized { gen, .. } => {
                    *gen = new_gen;
                }
                SearchIndexState::Empty => {}
            }
        }
        ThreadEvent {
            seq,
            id,
            thread_id: thread_id.to_string(),
            kind: kind.to_string(),
            payload,
            created_at,
        }
    }

    pub fn update_event_payload(&self, event_id: &str, payload: &Value) -> bool {
        let updated = {
            let conn = self.writer.lock();
            let json = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
            conn.execute(
                "UPDATE events SET payload_json = ?1 WHERE id = ?2",
                params![json, event_id],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
        };
        if updated {
            self.invalidate_search_index();
        }
        updated
    }

    pub fn get_total_event_count(&self) -> i64 {
        let conn = self.read_conn();
        conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn get_db_file_sizes(&self) -> (u64, u64) {
        let db_bytes = std::fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
        let wal_path = PathBuf::from(format!("{}-wal", self.db_path.display()));
        let wal_bytes = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
        (db_bytes, wal_bytes)
    }

    pub fn get_freelist_bytes(&self) -> u64 {
        let conn = self.read_conn();
        get_database_freelist_bytes(&conn)
    }

    pub fn get_latest_event_seq(&self, thread_id: &str) -> i64 {
        let conn = self.read_conn();
        conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM events WHERE thread_id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .unwrap_or(0)
    }

    /// A text field of the latest event of a kind that has one.
    pub fn last_event_text(&self, thread_id: &str, kind: &str, field: &str) -> Option<String> {
        self.read_conn()
            .query_row(
                "SELECT json_extract(payload_json, ?3) AS text FROM events
                 WHERE thread_id = ?1 AND kind = ?2 AND text IS NOT NULL ORDER BY seq DESC LIMIT 1",
                params![thread_id, kind, format!("$.{field}")],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn compact_thread_turn(
        &self,
        thread_id: &str,
        from_seq: i64,
        compact_tools: bool,
    ) -> CompactionCounts {
        let counts = {
            let conn = self.writer.lock();
            compact_thread_events_in_db(&conn, thread_id, from_seq, None, compact_tools)
        };
        if counts.events_removed > 0 || counts.events_compacted > 0 {
            self.invalidate_search_index();
        }
        counts
    }

    pub fn compact_all(
        &self,
        exclude_thread_ids: &HashSet<String>,
        vacuum: bool,
        compact_tools: bool,
    ) -> DatabaseCompactionReport {
        let report = {
            let conn = self.writer.lock();
            compact_full_database(&conn, &self.db_path, exclude_thread_ids, vacuum, compact_tools)
        };
        self.invalidate_search_index();
        self.set_kv("lastCompactedAt", &now_iso());
        self.set_kv("dbCompactionVersion", &DB_COMPACTION_TARGET_VERSION);
        report
    }

    pub fn run_version_migration_if_needed(&self) -> (bool, Option<DatabaseCompactionReport>) {
        let current = self.get_kv::<Option<String>>("dbCompactionVersion", None);
        if compare_semver(current.as_deref(), DB_COMPACTION_TARGET_VERSION) >= 0 {
            return (false, None);
        }
        if self.get_total_event_count() == 0 {
            self.set_kv("dbCompactionVersion", &DB_COMPACTION_TARGET_VERSION);
            return (false, None);
        }
        let report = self.compact_all(&HashSet::new(), true, true);
        (true, Some(report))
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

    pub fn get_thread_page(&self, thread_id: &str, before: i64) -> ThreadPage {
        let initial = before == i64::MAX;
        let size: usize = if initial { 4 } else { 8 };
        let conn = self.read_conn();

        let index_events: Vec<ThreadEvent> = {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, thread_id, kind,
                        CASE WHEN kind='user_message' THEN json_object(
                          'content', substr(json_extract(payload_json,'$.content'),1,90),
                          'pending', json_extract(payload_json,'$.pending'))
                        ELSE payload_json END AS payload_json,
                        created_at
                     FROM events WHERE thread_id=?1 AND seq<?2 AND (
                        (kind='user_message' AND coalesce(json_extract(payload_json,'$.source'),'') != 'subagent')
                        OR (kind='status_change' AND (json_extract(payload_json,'$.messageId') IS NOT NULL
                          OR json_extract(payload_json,'$.status')='commands'))
                        OR kind IN ('form_request','form_resolved','approval_request','approval_resolved','secret_request','secret_resolved')
                     ) ORDER BY seq",
                )
                .unwrap();
            stmt.query_map(params![thread_id, before], map_event)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };

        let mut turns: Vec<ThreadEvent> = Vec::new();
        let mut pending: HashSet<String> = HashSet::new();
        let mut boundaries: Vec<i64> = Vec::new();
        let mut commands: Option<ThreadEvent> = None;

        for ev in index_events {
            match ev.kind.as_str() {
                "user_message" => {
                    if pending.is_empty() {
                        boundaries.push(ev.seq);
                    }
                    let is_pending = ev
                        .payload
                        .get("pending")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if is_pending {
                        pending.insert(ev.id.clone());
                    }
                    turns.push(ev);
                }
                "status_change" => {
                    let status = ev.payload.get("status").and_then(|v| v.as_str());
                    if status == Some("commands") {
                        commands = Some(ev.clone());
                    }
                    // A message that was sent still waits to be read.
                    if let Some(mid) = ev.payload.get("messageId").and_then(|v| v.as_str()).filter(|_| status != Some("sent")) {
                        pending.remove(mid);
                        if status == Some("withdrawn") {
                            if let Some(pos) = turns.iter().position(|t| t.id == mid) {
                                turns.remove(pos);
                            }
                        }
                    }
                }
                k if k.ends_with("_request") => {
                    if let Some(rid) = ev.payload.get("requestId").and_then(|v| v.as_str()) {
                        pending.insert(rid.to_string());
                    }
                }
                _ => {
                    if let Some(rid) = ev.payload.get("requestId").and_then(|v| v.as_str()) {
                        pending.remove(rid);
                    }
                }
            }
        }

        let cutoff = if turns.len() >= size {
            turns[turns.len() - size].seq
        } else {
            0
        };
        let start = if turns.len() > size {
            boundaries
                .into_iter()
                .rev()
                .find(|&seq| seq <= cutoff)
                .unwrap_or(0)
        } else {
            0
        };

        let mut events: Vec<ThreadEvent> = {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, thread_id, kind, payload_json, created_at
                     FROM events WHERE thread_id=?1 AND seq>=?2 AND seq<?3 ORDER BY seq",
                )
                .unwrap();
            stmt.query_map(params![thread_id, start, before], map_event)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };
        normalize_history_events(&mut events);

        ThreadPage {
            events,
            before: start,
            turns: if initial {
                turns.into_iter().filter(|t| t.seq < start).collect()
            } else {
                vec![]
            },
            commands: if initial {
                commands.filter(|c| c.seq < start)
            } else {
                None
            },
        }
    }

    pub fn get_thread_page_json(
        &self,
        thread_id: &str,
        before: i64,
        live_events: &[ThreadEvent],
    ) -> Option<Vec<u8>> {
        let initial = before == i64::MAX;
        let size: usize = if initial { 4 } else { 8 };
        let conn = self.read_conn();

        let exists = conn
            .prepare_cached("SELECT 1 FROM threads WHERE id = ?1 LIMIT 1")
            .ok()?
            .exists(params![thread_id])
            .unwrap_or(false);
        if !exists {
            return None;
        }

        // Uses idx_events_thread_kind_seq to skip assistant_message / tool_call / tool_update completely
        struct CompactTurn {
            seq: i64,
            id: String,
            created_at: String,
            content_prefix: String,
            pending: Option<Value>,
        }
        struct RawCommand {
            seq: i64,
            id: String,
            payload_json: String,
            created_at: String,
        }

        let mut turns: Vec<CompactTurn> = Vec::new();
        let mut pending: HashSet<String> = HashSet::new();
        let mut boundaries: Vec<i64> = Vec::new();
        let mut commands: Option<RawCommand> = None;

        {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, kind, payload_json, created_at
                     FROM events
                     WHERE thread_id = ?1 AND seq < ?2
                       AND kind IN ('user_message','status_change','form_request','form_resolved','approval_request','approval_resolved','secret_request','secret_resolved')
                     ORDER BY seq",
                )
                .unwrap();
            if let Ok(mut rows) = stmt.query(params![thread_id, before]) {
                while let Ok(Some(r)) = rows.next() {
                    let Ok(seq) = r.get::<_, i64>(0) else { continue };
                    let Some(id_ref) = r.get_ref(1).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(kind) = r.get_ref(2).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(payload_json) = r.get_ref(3).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(created_at) = r.get_ref(4).ok().and_then(|v| v.as_str().ok()) else { continue };

                    match kind {
                        "user_message" => {
                            let Ok(v) = serde_json::from_str::<Value>(payload_json) else {
                                continue;
                            };
                            if v.get("source").and_then(|x| x.as_str()) == Some("subagent") {
                                continue;
                            }
                            if pending.is_empty() {
                                boundaries.push(seq);
                            }
                            let pend_val = v.get("pending").cloned();
                            if matches!(pend_val, Some(Value::Bool(true)))
                                || pend_val.as_ref().and_then(|x| x.as_i64()) == Some(1)
                            {
                                pending.insert(id_ref.to_string());
                            }
                            let content_prefix: String = v
                                .get("content")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .chars()
                                .take(90)
                                .collect();
                            turns.push(CompactTurn {
                                seq,
                                id: id_ref.to_string(),
                                created_at: created_at.to_string(),
                                content_prefix,
                                pending: pend_val,
                            });
                        }
                        "status_change" => {
                            if let Ok(v) = serde_json::from_str::<Value>(payload_json) {
                                let status = v.get("status").and_then(|x| x.as_str());
                                if status == Some("commands") {
                                    commands = Some(RawCommand {
                                        seq,
                                        id: id_ref.to_string(),
                                        payload_json: payload_json.to_string(),
                                        created_at: created_at.to_string(),
                                    });
                                    continue;
                                }
                                if let Some(mid) = v.get("messageId").and_then(|x| x.as_str()).filter(|_| status != Some("sent")) {
                                    pending.remove(mid);
                                    if status == Some("withdrawn") {
                                        if let Some(pos) = turns.iter().position(|t| t.id == mid) {
                                            turns.remove(pos);
                                        }
                                    }
                                }
                            }
                        }
                        k if k.ends_with("_request") => {
                            if let Ok(v) = serde_json::from_str::<Value>(payload_json) {
                                if let Some(rid) = v.get("requestId").and_then(|x| x.as_str()) {
                                    pending.insert(rid.to_string());
                                }
                            }
                        }
                        _ => {
                            if let Ok(v) = serde_json::from_str::<Value>(payload_json) {
                                if let Some(rid) = v.get("requestId").and_then(|x| x.as_str()) {
                                    pending.remove(rid);
                                }
                            }
                        }
                    }
                }
            };
        }

        let cutoff = if turns.len() >= size {
            turns[turns.len() - size].seq
        } else {
            0
        };
        let start = if turns.len() > size {
            boundaries
                .into_iter()
                .rev()
                .find(|&seq| seq <= cutoff)
                .unwrap_or(0)
        } else {
            0
        };

        let mut buf = Vec::with_capacity(16 * 1024);
        buf.extend_from_slice(b"{\"events\":[");
        let mut first_ev = true;
        {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, thread_id, kind, payload_json, created_at
                     FROM events WHERE thread_id=?1 AND seq>=?2 AND seq<?3 ORDER BY seq",
                )
                .unwrap();
            if let Ok(mut rows) = stmt.query(params![thread_id, start, before]) {
                while let Ok(Some(r)) = rows.next() {
                    let Ok(seq) = r.get::<_, i64>(0) else { continue };
                    let Some(id) = r.get_ref(1).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(tid) = r.get_ref(2).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(kind) = r.get_ref(3).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(pj) = r.get_ref(4).ok().and_then(|v| v.as_str().ok()) else { continue };
                    let Some(ca) = r.get_ref(5).ok().and_then(|v| v.as_str().ok()) else { continue };
                    if !first_ev {
                        buf.push(b',');
                    }
                    first_ev = false;
                    write_raw_event_json(&mut buf, seq, id, tid, kind, pj, ca);
                }
            };
        }
        if initial {
            for ev in live_events {
                if !first_ev {
                    buf.push(b',');
                }
                first_ev = false;
                let pj = serde_json::to_string(&ev.payload).unwrap_or_else(|_| "{}".to_string());
                write_raw_event_json(
                    &mut buf,
                    ev.seq,
                    &ev.id,
                    &ev.thread_id,
                    &ev.kind,
                    &pj,
                    &ev.created_at,
                );
            }
        }

        buf.extend_from_slice(b"],\"before\":");
        let _ = std::io::Write::write_fmt(&mut buf, format_args!("{start}"));
        buf.extend_from_slice(b",\"turns\":[");
        if initial {
            let mut first_t = true;
            for t in turns.into_iter().filter(|t| t.seq < start) {
                if !first_t {
                    buf.push(b',');
                }
                first_t = false;
                buf.extend_from_slice(b"{\"seq\":");
                let _ = std::io::Write::write_fmt(&mut buf, format_args!("{}", t.seq));
                buf.extend_from_slice(b",\"id\":");
                write_json_str(&mut buf, &t.id);
                buf.extend_from_slice(b",\"threadId\":");
                write_json_str(&mut buf, thread_id);
                buf.extend_from_slice(b",\"kind\":\"user_message\",\"payload\":{\"content\":");
                write_json_str(&mut buf, &t.content_prefix);
                buf.extend_from_slice(b",\"pending\":");
                match t.pending {
                    Some(v) => {
                        let _ = serde_json::to_writer(&mut buf, &v);
                    }
                    None => buf.extend_from_slice(b"null"),
                }
                buf.extend_from_slice(b"},\"createdAt\":");
                write_json_str(&mut buf, &t.created_at);
                buf.push(b'}');
            }
        }
        buf.push(b']');
        if initial {
            if let Some(cmd) = commands.filter(|c| c.seq < start) {
                buf.extend_from_slice(b",\"commands\":");
                write_raw_event_json(
                    &mut buf,
                    cmd.seq,
                    &cmd.id,
                    thread_id,
                    "status_change",
                    &cmd.payload_json,
                    &cmd.created_at,
                );
            }
        }
        buf.push(b'}');
        Some(buf)
    }

    pub fn get_thread_events_json(
        &self,
        thread_id: &str,
        after_seq: i64,
        limit: usize,
        offset: usize,
    ) -> Option<Vec<u8>> {
        let safe_limit = limit.clamp(1, 2000) as i64;
        let conn = self.read_conn();
        let exists = conn
            .prepare_cached("SELECT 1 FROM threads WHERE id = ?1 LIMIT 1")
            .ok()?
            .exists(params![thread_id])
            .unwrap_or(false);
        if !exists {
            return None;
        }
        let mut stmt = conn
            .prepare_cached(
                "SELECT seq, id, thread_id, kind, payload_json, created_at
                 FROM events WHERE thread_id = ?1 AND seq > ?2
                 ORDER BY seq ASC LIMIT ?3 OFFSET ?4",
            )
            .ok()?;
        let mut buf = Vec::with_capacity((limit.min(512)) * 256);
        buf.push(b'[');
        let mut first = true;
        if let Ok(mut rows) = stmt.query(params![thread_id, after_seq, safe_limit, offset as i64]) {
            while let Ok(Some(r)) = rows.next() {
                let Ok(seq) = r.get::<_, i64>(0) else { continue };
                let Some(id) = r.get_ref(1).ok().and_then(|v| v.as_str().ok()) else { continue };
                let Some(tid) = r.get_ref(2).ok().and_then(|v| v.as_str().ok()) else { continue };
                let Some(kind) = r.get_ref(3).ok().and_then(|v| v.as_str().ok()) else { continue };
                let Some(pj) = r.get_ref(4).ok().and_then(|v| v.as_str().ok()) else { continue };
                let Some(ca) = r.get_ref(5).ok().and_then(|v| v.as_str().ok()) else { continue };
                if !first {
                    buf.push(b',');
                }
                first = false;
                write_raw_event_json(&mut buf, seq, id, tid, kind, pj, ca);
            }
        }
        buf.push(b']');
        Some(buf)
    }

    pub fn get_thread_page_raw(&self, thread_id: &str, before: i64) -> RawThreadPage {
        let initial = before == i64::MAX;
        let size: usize = if initial { 4 } else { 8 };
        let conn = self.read_conn();

        let index_rows: Vec<(i64, String, String, String, String, String)> = {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, thread_id, kind,
                        CASE WHEN kind='user_message' THEN json_object(
                          'content', substr(json_extract(payload_json,'$.content'),1,90),
                          'pending', json_extract(payload_json,'$.pending'))
                        ELSE payload_json END AS payload_json,
                        created_at
                     FROM events WHERE thread_id=?1 AND seq<?2 AND (
                        (kind='user_message' AND coalesce(json_extract(payload_json,'$.source'),'') != 'subagent')
                        OR (kind='status_change' AND (json_extract(payload_json,'$.messageId') IS NOT NULL
                          OR json_extract(payload_json,'$.status')='commands'))
                        OR kind IN ('form_request','form_resolved','approval_request','approval_resolved','secret_request','secret_resolved')
                     ) ORDER BY seq",
                )
                .unwrap();
            stmt.query_map(params![thread_id, before], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
        };

        let mut turns: Vec<RawThreadEvent> = Vec::new();
        let mut pending: HashSet<String> = HashSet::new();
        let mut boundaries: Vec<i64> = Vec::new();
        let mut commands: Option<RawThreadEvent> = None;

        for (seq, id, tid, kind, payload_json, created_at) in index_rows {
            match kind.as_str() {
                "user_message" => {
                    if pending.is_empty() {
                        boundaries.push(seq);
                    }
                    if payload_json.contains("\"pending\":true") || payload_json.contains("\"pending\":1") {
                        pending.insert(id.clone());
                    }
                    turns.push(make_raw_event(seq, id, tid, kind, payload_json, created_at));
                }
                "status_change" => {
                    if let Ok(v) = serde_json::from_str::<Value>(&payload_json) {
                        let status = v.get("status").and_then(|x| x.as_str());
                        if status == Some("commands") {
                            commands = Some(make_raw_event(seq, id, tid, kind, payload_json, created_at));
                            continue;
                        }
                        if let Some(mid) = v.get("messageId").and_then(|x| x.as_str()) {
                            pending.remove(mid);
                            if status == Some("withdrawn") {
                                if let Some(pos) = turns.iter().position(|t| t.id == mid) {
                                    turns.remove(pos);
                                }
                            }
                        }
                    }
                }
                k if k.ends_with("_request") => {
                    if let Ok(v) = serde_json::from_str::<Value>(&payload_json) {
                        if let Some(rid) = v.get("requestId").and_then(|x| x.as_str()) {
                            pending.insert(rid.to_string());
                        }
                    }
                }
                _ => {
                    if let Ok(v) = serde_json::from_str::<Value>(&payload_json) {
                        if let Some(rid) = v.get("requestId").and_then(|x| x.as_str()) {
                            pending.remove(rid);
                        }
                    }
                }
            }
        }

        let cutoff = if turns.len() >= size {
            turns[turns.len() - size].seq
        } else {
            0
        };
        let start = if turns.len() > size {
            boundaries
                .into_iter()
                .rev()
                .find(|&seq| seq <= cutoff)
                .unwrap_or(0)
        } else {
            0
        };

        let events: Vec<RawThreadEvent> = {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT seq, id, thread_id, kind, payload_json, created_at
                     FROM events WHERE thread_id=?1 AND seq>=?2 AND seq<?3 ORDER BY seq",
                )
                .unwrap();
            stmt.query_map(params![thread_id, start, before], map_raw_event)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };

        RawThreadPage {
            events,
            before: start,
            turns: if initial {
                turns.into_iter().filter(|t| t.seq < start).collect()
            } else {
                vec![]
            },
            commands: if initial {
                commands.filter(|c| c.seq < start)
            } else {
                None
            },
        }
    }

    pub fn get_thread_events_raw(
        &self,
        thread_id: &str,
        after_seq: i64,
        limit: usize,
        offset: usize,
    ) -> Vec<RawThreadEvent> {
        let safe_limit = limit.clamp(1, 2000) as i64;
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 AND seq > ?2
             ORDER BY seq ASC LIMIT ?3 OFFSET ?4",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map(params![thread_id, after_seq, safe_limit, offset as i64], map_raw_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_thread_events(
        &self,
        thread_id: &str,
        after_seq: i64,
        limit: usize,
        offset: usize,
    ) -> Vec<ThreadEvent> {
        let safe_limit = limit.clamp(1, 2000) as i64;
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 AND seq > ?2
             ORDER BY seq ASC LIMIT ?3 OFFSET ?4",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let mut events: Vec<ThreadEvent> = stmt
            .query_map(params![thread_id, after_seq, safe_limit, offset as i64], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default();
        normalize_history_events(&mut events);
        events
    }

    pub fn get_recent_thread_events(&self, thread_id: &str, limit: usize) -> Vec<ThreadEvent> {
        let safe_limit = limit.clamp(1, 500) as i64;
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 ORDER BY seq DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let mut events: Vec<ThreadEvent> = stmt
            .query_map(params![thread_id, safe_limit], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default();
        events.reverse();
        events
    }

    pub fn get_filtered_thread_events(
        &self,
        thread_id: &str,
        after_seq: i64,
        limit: usize,
        offset: usize,
        include_tools: bool,
        include_thinking: bool,
        include_commands: bool,
    ) -> Vec<ThreadEvent> {
        let safe_limit = limit.clamp(1, 500) as i64;
        let mut clauses = vec![
            "thread_id = ?1",
            "seq > ?2",
            "kind != 'assistant_delta'",
        ];
        if !include_tools {
            clauses.push("kind NOT IN ('tool_call', 'tool_update', 'plan')");
        }
        if !include_thinking {
            clauses.push("kind != 'thinking_delta'");
        }
        if !include_commands {
            clauses.push(
                "NOT (kind = 'status_change' AND json_extract(payload_json, '$.status') = 'commands')",
            );
        }
        let sql = format!(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE {} ORDER BY seq ASC LIMIT ?3 OFFSET ?4",
            clauses.join(" AND ")
        );
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(&sql) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map(params![thread_id, after_seq, safe_limit, offset as i64], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_recent_filtered_thread_events(
        &self,
        thread_id: &str,
        limit: usize,
        include_tools: bool,
        include_thinking: bool,
        include_commands: bool,
    ) -> Vec<ThreadEvent> {
        let safe_limit = limit.clamp(1, 200) as i64;
        let mut clauses = vec!["thread_id = ?1", "kind != 'assistant_delta'"];
        if !include_tools {
            clauses.push("kind NOT IN ('tool_call', 'tool_update', 'plan')");
        }
        if !include_thinking {
            clauses.push("kind != 'thinking_delta'");
        }
        if !include_commands {
            clauses.push(
                "NOT (kind = 'status_change' AND json_extract(payload_json, '$.status') = 'commands')",
            );
        }
        let sql = format!(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE {} ORDER BY seq DESC LIMIT ?2",
            clauses.join(" AND ")
        );
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(&sql) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let mut events: Vec<ThreadEvent> = stmt
            .query_map(params![thread_id, safe_limit], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default();
        events.reverse();
        events
    }

    pub fn get_latest_thread_event_by_kinds(
        &self,
        thread_id: &str,
        kinds: &[&str],
    ) -> Option<ThreadEvent> {
        if kinds.is_empty() {
            return None;
        }
        let placeholders: Vec<String> = (0..kinds.len()).map(|i| format!("?{}", i + 2)).collect();
        let sql = format!(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 AND kind IN ({})
             ORDER BY seq DESC LIMIT 1",
            placeholders.join(",")
        );
        let conn = self.read_conn();
        let mut stmt = conn.prepare_cached(&sql).ok()?;
        let mut bind_vals: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(1 + kinds.len());
        bind_vals.push(&thread_id);
        for k in kinds {
            bind_vals.push(k);
        }
        stmt.query_row(rusqlite::params_from_iter(bind_vals), map_event)
            .optional()
            .ok()
            .flatten()
    }

    pub fn get_message_file_event(&self, thread_id: &str, event_id: &str) -> Option<ThreadEvent> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 AND id = ?2
               AND kind IN ('assistant_message','user_message','tool_call','tool_update','files_sent')",
        )
        .ok()?
        .query_row(params![thread_id, event_id], map_event)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn search_thread_events(
        &self,
        thread_id: &str,
        query: &str,
        limit: usize,
    ) -> Vec<ThreadEvent> {
        let q = query.trim();
        if q.is_empty() {
            return vec![];
        }
        let safe_limit = limit.clamp(1, 100) as i64;
        let escaped = q.replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE thread_id = ?1 AND payload_json LIKE ?2 ESCAPE '\\'
             ORDER BY seq DESC LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let mut events: Vec<ThreadEvent> = stmt
            .query_map(params![thread_id, pattern, safe_limit], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default();
        events.reverse();
        events
    }

    fn search_threads_sql_fallback(&self, q: &str, lower_q: &str, limit: usize) -> Vec<ThreadSearchHit> {
        let safe_limit = limit.clamp(1, 200);
        let escaped = q.replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{escaped}%");

        let rows: Vec<(String, String, String)> = {
            let conn = self.read_conn();
            let mut stmt = match conn.prepare_cached(
                "SELECT thread_id, kind, payload_json FROM events
                 WHERE kind IN ('user_message', 'assistant_message', 'tool_call', 'error', 'system_notice')
                   AND payload_json LIKE ?1 ESCAPE '\\'
                 ORDER BY seq DESC LIMIT 500",
            ) {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            stmt.query_map(params![pattern], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };

        let q_char_len = q.chars().count();
        let mut order: Vec<String> = Vec::new();
        let mut by_thread: HashMap<String, ThreadSearchHit> = HashMap::new();

        for (tid, kind, payload_json) in rows {
            let text = extract_readable_text(&kind, &payload_json);
            if text.is_empty() || !text.to_lowercase().contains(lower_q) {
                continue;
            }
            if let Some(hit) = by_thread.get_mut(&tid) {
                hit.match_count += 1;
            } else if by_thread.len() < safe_limit {
                let snippet = make_snippet(&text, lower_q, q_char_len);
                order.push(tid.clone());
                by_thread.insert(
                    tid.clone(),
                    ThreadSearchHit {
                        thread_id: tid,
                        snippet,
                        match_count: 1,
                    },
                );
            }
        }

        order
            .into_iter()
            .filter_map(|id| by_thread.remove(&id))
            .collect()
    }

    pub fn search_threads_by_content(&self, query: &str, limit: usize) -> Vec<ThreadSearchHit> {
        let q = query.trim();
        if q.is_empty() {
            return vec![];
        }
        let lower_q = q.to_lowercase();
        let q_char_len = q.chars().count();
        let safe_limit = limit.clamp(1, 200);

        let cur_gen = self.search_index_gen.load(Ordering::Acquire);
        let needs_build = {
            let state = self.search_index.read();
            match &*state {
                SearchIndexState::Ready(idx) => idx.gen != cur_gen,
                SearchIndexState::Oversized { gen, .. } => *gen != cur_gen,
                SearchIndexState::Empty => true,
            }
        };
        if needs_build {
            self.build_search_index_locked();
        }

        let candidates: Option<Vec<(String, i64, usize)>> = {
            let state = self.search_index.read();
            let cur_gen_now = self.search_index_gen.load(Ordering::Acquire);
            match &*state {
                SearchIndexState::Ready(idx) if idx.gen == cur_gen_now => {
                    let mut order: Vec<String> = Vec::new();
                    let mut by_thread: HashMap<String, (i64, usize)> = HashMap::new();
                    let mut matched_rows = 0usize;

                    for entry in idx.entries.iter().rev() {
                        if !entry.lower.contains(&lower_q) {
                            continue;
                        }
                        matched_rows += 1;
                        if let Some(hit) = by_thread.get_mut(&entry.thread_id) {
                            hit.1 += 1;
                        } else if by_thread.len() < safe_limit {
                            order.push(entry.thread_id.clone());
                            by_thread.insert(entry.thread_id.clone(), (entry.seq, 1));
                        }
                        if matched_rows >= 500 {
                            break;
                        }
                    }

                    Some(
                        order
                            .into_iter()
                            .filter_map(|id| by_thread.remove(&id).map(|(seq, cnt)| (id, seq, cnt)))
                            .collect(),
                    )
                }
                _ => None,
            }
        };

        let Some(matched) = candidates else {
            return self.search_threads_sql_fallback(q, &lower_q, safe_limit);
        };
        if matched.is_empty() {
            return vec![];
        }

        // Fetch original-case readable text only for the <= safe_limit winning rows
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare_cached("SELECT kind, payload_json FROM events WHERE seq = ?1")
        else {
            return self.search_threads_sql_fallback(q, &lower_q, safe_limit);
        };
        let mut hits = Vec::with_capacity(matched.len());
        for (tid, seq, count) in matched {
            let snippet = stmt
                .query_row(params![seq], |r| {
                    let kind: String = r.get(0)?;
                    let pj: String = r.get(1)?;
                    Ok(extract_readable_text(&kind, &pj))
                })
                .ok()
                .map(|text| make_snippet(&text, &lower_q, q_char_len))
                .unwrap_or_default();
            hits.push(ThreadSearchHit {
                thread_id: tid,
                snippet,
                match_count: count,
            });
        }
        hits
    }

    pub fn get_events_since(&self, after_seq: i64) -> Vec<ThreadEvent> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT seq, id, thread_id, kind, payload_json, created_at
             FROM events WHERE seq > ?1 ORDER BY seq ASC LIMIT 2000",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map(params![after_seq], map_event)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_thread_summary_stats(&self, thread_id: &str) -> ThreadSummaryStats {
        let conn = self.read_conn();
        conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN kind = 'user_message' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 'assistant_message' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 'tool_call' THEN 1 ELSE 0 END), 0),
                    COALESCE(MAX(seq), 0)
             FROM events WHERE thread_id = ?1",
            params![thread_id],
            |r| {
                Ok(ThreadSummaryStats {
                    total_events: r.get(0)?,
                    user_messages: r.get(1)?,
                    assistant_messages: r.get(2)?,
                    tool_calls: r.get(3)?,
                    last_seq: r.get(4)?,
                })
            },
        )
        .unwrap_or(ThreadSummaryStats {
            total_events: 0,
            user_messages: 0,
            assistant_messages: 0,
            tool_calls: 0,
            last_seq: 0,
        })
    }

    // -------------------- Usage Snapshots --------------------

    pub fn list_usage_snapshots(&self) -> Vec<ProviderUsageSnapshot> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT provider_instance_id, environment_id, environment_name, provider_instance_name,
                    driver, display_name, badge, available, reason, message, windows_json, checked_at
             FROM usage_snapshots ORDER BY display_name ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_usage_snapshot)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn upsert_usage_snapshot(&self, s: &ProviderUsageSnapshot) {
        let conn = self.writer.lock();
        let windows_json = serde_json::to_string(&s.windows).unwrap_or_else(|_| "[]".to_string());
        let _ = conn.execute(
            "INSERT INTO usage_snapshots (
                provider_instance_id, environment_id, environment_name, provider_instance_name,
                driver, display_name, badge, available, reason, message, windows_json, checked_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(provider_instance_id) DO UPDATE SET
                environment_id = excluded.environment_id,
                environment_name = excluded.environment_name,
                provider_instance_name = excluded.provider_instance_name,
                driver = excluded.driver,
                display_name = excluded.display_name,
                badge = excluded.badge,
                available = excluded.available,
                reason = excluded.reason,
                message = excluded.message,
                windows_json = excluded.windows_json,
                checked_at = excluded.checked_at",
            params![
                s.provider_instance_id,
                s.environment_id,
                s.environment_name,
                s.provider_instance_name,
                s.driver.as_str(),
                s.display_name,
                s.badge,
                if s.available { 1 } else { 0 },
                s.reason,
                s.message,
                windows_json,
                s.checked_at
            ],
        );
    }

    // -------------------- Token statistics --------------------

    pub fn save_token_source(&self, id: &str, driver: DriverKind, label: &str) {
        let _ = self.writer.lock().execute(
            "INSERT INTO token_sources (id, driver, label) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label WHERE label <> excluded.label",
            params![id, driver.as_str(), label],
        );
    }

    pub fn token_files(&self, source: &str) -> HashMap<String, TokenFile> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare("SELECT path, stamp, offset FROM token_files WHERE source = ?1") else {
            return HashMap::new();
        };
        stmt.query_map([source], |r| {
            Ok((r.get(0)?, TokenFile { stamp: r.get(1)?, offset: r.get::<_, i64>(2)? as u64 }))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Saves one log's responses together with how far it was read.
    pub fn save_token_records(&self, source: &TokenSource, path: &str, file: &TokenFile, records: &[TokenRecord]) {
        let mut conn = self.writer.lock();
        let mut save = || -> rusqlite::Result<()> {
            let tx = conn.transaction()?;
            {
                // A response repeats while it streams, each time with fuller counts. Uncached
                // input is the exception: a copy without cache counts reports the whole prompt.
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO token_usage (driver, key, source, at, model, input, output, cache_read, cache_write, cache_write_1h)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(driver, key) DO UPDATE SET
                        input = CASE
                            WHEN token_usage.cache_read + token_usage.cache_write > 0
                                AND excluded.cache_read + excluded.cache_write = 0 THEN token_usage.input
                            WHEN token_usage.cache_read + token_usage.cache_write = 0
                                AND excluded.cache_read + excluded.cache_write > 0 THEN excluded.input
                            ELSE max(token_usage.input, excluded.input) END,
                        output = max(token_usage.output, excluded.output),
                        cache_read = max(token_usage.cache_read, excluded.cache_read),
                        cache_write = max(token_usage.cache_write, excluded.cache_write),
                        cache_write_1h = max(token_usage.cache_write_1h, excluded.cache_write_1h)",
                )?;
                for r in records {
                    stmt.execute(params![
                        source.driver.as_str(), r.key, source.id, r.at, r.model,
                        r.input, r.output, r.cache_read, r.cache_write, r.cache_write_1h
                    ])?;
                }
            }
            tx.execute(
                "INSERT INTO token_files (source, path, stamp, offset) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(source, path) DO UPDATE SET stamp = excluded.stamp, offset = excluded.offset",
                params![source.id, path, file.stamp, file.offset as i64],
            )?;
            tx.commit()
        };
        if let Err(e) = save() {
            eprintln!("[tavcode-daemon] could not save token usage from {path}: {e}");
        }
    }

    pub fn token_usage_report(
        &self,
        days: u32,
        cost: impl Fn(&TokenRecord) -> Option<f64>,
    ) -> TokenUsageReport {
        let today = chrono::Local::now().date_naive();
        let since = today - chrono::Days::new(u64::from(days.saturating_sub(1)));
        let start = since.and_time(chrono::NaiveTime::MIN).and_local_timezone(chrono::Local).earliest();
        let conn = self.read_conn();
        // A price can depend on the length of one prompt, so responses are added up here.
        let read = || -> rusqlite::Result<Vec<TokenUsageRow>> {
            let mut stmt = conn.prepare(
                "SELECT date(u.at / 1000, 'unixepoch', 'localtime') AS day, u.driver, u.source,
                        coalesce(s.label, ''), u.model, u.input, u.output, u.cache_read,
                        u.cache_write, u.cache_write_1h
                 FROM token_usage u LEFT JOIN token_sources s ON s.id = u.source
                 WHERE u.at >= ?1 ORDER BY day, u.driver, u.source, u.model",
            )?;
            let mut found = stmt.query([start.map_or(0, |t| t.timestamp_millis())])?;
            let mut rows: Vec<TokenUsageRow> = Vec::new();
            while let Some(r) = found.next()? {
                let record = TokenRecord {
                    key: String::new(),
                    at: 0,
                    model: r.get(4)?,
                    input: r.get(5)?,
                    output: r.get(6)?,
                    cache_read: r.get(7)?,
                    cache_write: r.get(8)?,
                    cache_write_1h: r.get(9)?,
                };
                let cost = cost(&record);
                let day: String = r.get(0)?;
                let driver =
                    DriverKind::from_str_opt(&r.get::<_, String>(1)?).unwrap_or(DriverKind::Claude);
                let source: String = r.get(2)?;
                if let Some(row) = rows.last_mut().filter(|row| {
                    row.day == day
                        && row.driver == driver
                        && row.source == source
                        && row.model == record.model
                }) {
                    row.input += record.input;
                    row.output += record.output;
                    row.cache_read += record.cache_read;
                    row.cache_write += record.cache_write;
                    row.cost = row.cost.zip(cost).map(|(a, b)| a + b);
                } else {
                    rows.push(TokenUsageRow {
                        day,
                        driver,
                        source,
                        account: r.get(3)?,
                        model: record.model,
                        input: record.input,
                        output: record.output,
                        cache_read: record.cache_read,
                        cache_write: record.cache_write,
                        cost,
                    });
                }
            }
            Ok(rows)
        };
        let rows = read().unwrap_or_else(|e| {
            eprintln!("[tavcode-daemon] could not read token usage: {e}");
            Vec::new()
        });
        drop(conn);
        TokenUsageReport {
            environment_id: self.get_environment_id(),
            environment_name: self.get_app_settings().environment_name,
            today: today.to_string(),
            rows,
        }
    }

    // -------------------- Tracked Processes --------------------

    pub fn list_tracked_processes(&self) -> Vec<TrackedProcess> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, environment_id, environment_name, pid, creation_time, thread_id, thread_title,
                    label, command_line, cwd, ports_json, memory_mb, started_at, status
             FROM tracked_processes ORDER BY started_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_tracked_process)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_tracked_process(&self, id: &str) -> Option<TrackedProcess> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, environment_id, environment_name, pid, creation_time, thread_id, thread_title,
                    label, command_line, cwd, ports_json, memory_mb, started_at, status
             FROM tracked_processes WHERE id = ?1",
        )
        .ok()?
        .query_row(params![id], map_tracked_process)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn upsert_tracked_process(&self, proc: &TrackedProcess) {
        let conn = self.writer.lock();
        let ports_json = serde_json::to_string(&proc.ports).unwrap_or_else(|_| "[]".to_string());
        let _ = conn.execute(
            "INSERT INTO tracked_processes (
                id, environment_id, environment_name, pid, creation_time, thread_id, thread_title,
                label, command_line, cwd, ports_json, memory_mb, started_at, status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                thread_id = excluded.thread_id,
                thread_title = excluded.thread_title,
                label = excluded.label,
                command_line = excluded.command_line,
                cwd = excluded.cwd,
                ports_json = excluded.ports_json,
                memory_mb = excluded.memory_mb,
                status = excluded.status",
            params![
                proc.id,
                proc.environment_id,
                proc.environment_name,
                proc.pid as i64,
                proc.creation_time,
                proc.thread_id,
                proc.thread_title,
                proc.label,
                proc.command_line,
                proc.cwd,
                ports_json,
                proc.memory_mb,
                proc.started_at,
                proc.status
            ],
        );
    }

    pub fn delete_tracked_process(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        conn.execute("DELETE FROM tracked_processes WHERE id = ?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    // -------------------- Peers --------------------

    pub fn list_peers(&self) -> Vec<StoredPeer> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
             FROM peers ORDER BY created_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_peer)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_peer(&self, id: &str) -> Option<StoredPeer> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
             FROM peers WHERE id = ?1",
        )
        .ok()?
        .query_row(params![id], map_peer)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn upsert_peer(&self, peer: &StoredPeer) -> StoredPeer {
        let ts = now_iso();
        let existing = self.get_peer(&peer.peer.id);
        let urls_json = serde_json::to_string(&peer.peer.urls).unwrap_or_else(|_| "[]".to_string());
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO peers (
                    id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    urls_json = excluded.urls_json,
                    active_url = excluded.active_url,
                    status = excluded.status,
                    version = excluded.version,
                    last_seen_at = excluded.last_seen_at,
                    tunnel_hostname = excluded.tunnel_hostname,
                    tunnel_running = excluded.tunnel_running,
                    token = COALESCE(excluded.token, peers.token),
                    updated_at = excluded.updated_at",
                params![
                    peer.peer.id,
                    peer.peer.name,
                    if peer.peer.is_local { 1 } else { 0 },
                    urls_json,
                    peer.peer.active_url,
                    peer.peer.status,
                    peer.peer.version,
                    peer.peer.last_seen_at,
                    peer.peer.tunnel_hostname,
                    if peer.peer.tunnel_running { 1 } else { 0 },
                    peer.token,
                    existing.map(|e| e.created_at).unwrap_or_else(|| ts.clone()),
                    ts
                ],
            );
        }
        self.get_peer(&peer.peer.id).unwrap()
    }

    pub fn delete_peer(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        conn.execute("DELETE FROM peers WHERE id = ?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }
}

const THREAD_COLS: &str = "id, environment_id, environment_name, project_id, project_name, project_monogram,
    parent_thread_id, title, cwd, worktree_path, branch, base_commit,
    provider_instance_id, provider_instance_name, provider_driver, provider_badge,
    model, thinking_level, runtime_mode, acp_session_id, status, settled, unread,
    auto_resume_json, diff_added, diff_removed, active_subagents, total_subagents,
    context_used, context_max, created_at, updated_at, last_message_at,
    EXISTS(SELECT 1 FROM bot_threads WHERE thread_id = threads.id), dismissed";

fn write_json_str(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    if bytes
        .iter()
        .all(|&b| b >= 0x20 && b != b'"' && b != b'\\')
    {
        buf.push(b'"');
        buf.extend_from_slice(bytes);
        buf.push(b'"');
    } else {
        let _ = serde_json::to_writer(buf, s);
    }
}

fn write_raw_event_json(
    buf: &mut Vec<u8>,
    seq: i64,
    id: &str,
    thread_id: &str,
    kind: &str,
    payload_json: &str,
    created_at: &str,
) {
    buf.extend_from_slice(b"{\"seq\":");
    let _ = std::io::Write::write_fmt(buf, format_args!("{seq}"));
    buf.extend_from_slice(b",\"id\":");
    write_json_str(buf, id);
    buf.extend_from_slice(b",\"threadId\":");
    write_json_str(buf, thread_id);
    buf.extend_from_slice(b",\"kind\":");
    write_json_str(buf, kind);
    buf.extend_from_slice(b",\"payload\":");
    let trimmed = payload_json.trim();
    if trimmed.is_empty() {
        buf.extend_from_slice(b"{}");
    } else {
        buf.extend_from_slice(trimmed.as_bytes());
    }
    buf.extend_from_slice(b",\"createdAt\":");
    write_json_str(buf, created_at);
    buf.push(b'}');
}

fn make_raw_event(
    seq: i64,
    id: String,
    thread_id: String,
    kind: String,
    payload_json: String,
    created_at: String,
) -> RawThreadEvent {
    let payload = RawValue::from_string(payload_json)
        .unwrap_or_else(|_| RawValue::from_string("{}".to_string()).unwrap());
    RawThreadEvent {
        seq,
        id,
        thread_id,
        kind,
        payload,
        created_at,
    }
}

fn map_raw_event(r: &Row) -> rusqlite::Result<RawThreadEvent> {
    Ok(make_raw_event(
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
    ))
}

fn configure_connection(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA cache_size = -16000;
         PRAGMA temp_store = MEMORY;
         PRAGMA busy_timeout = 5000;
         PRAGMA mmap_size = 67108864;",
    )
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY,
            environment_id TEXT NOT NULL,
            name TEXT NOT NULL,
            monogram TEXT NOT NULL,
            path TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS provider_instances (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL,
            badge TEXT NOT NULL,
            driver TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            show_in_usage INTEGER NOT NULL DEFAULT 1,
            config_mode TEXT NOT NULL,
            share_host_config INTEGER NOT NULL DEFAULT 1,
            config_dir TEXT,
            account_dir TEXT,
            command TEXT,
            launch_args_json TEXT,
            env_json TEXT,
            default_model TEXT,
            models_json TEXT,
            account_email TEXT,
            plan_label TEXT,
            cli_version TEXT,
            signed_in INTEGER,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS threads (
            id TEXT PRIMARY KEY,
            environment_id TEXT NOT NULL,
            environment_name TEXT NOT NULL,
            project_id TEXT,
            project_name TEXT,
            project_monogram TEXT,
            parent_thread_id TEXT,
            title TEXT NOT NULL,
            cwd TEXT NOT NULL,
            worktree_path TEXT,
            branch TEXT,
            base_commit TEXT,
            provider_instance_id TEXT NOT NULL,
            provider_instance_name TEXT NOT NULL,
            provider_driver TEXT NOT NULL,
            provider_badge TEXT NOT NULL,
            model TEXT NOT NULL,
            thinking_level TEXT NOT NULL,
            runtime_mode TEXT NOT NULL,
            acp_session_id TEXT,
            status TEXT NOT NULL DEFAULT 'idle',
            settled INTEGER NOT NULL DEFAULT 0,
            dismissed INTEGER NOT NULL DEFAULT 0,
            unread INTEGER NOT NULL DEFAULT 0,
            auto_resume_json TEXT,
            diff_added INTEGER NOT NULL DEFAULT 0,
            diff_removed INTEGER NOT NULL DEFAULT 0,
            active_subagents INTEGER NOT NULL DEFAULT 0,
            total_subagents INTEGER NOT NULL DEFAULT 0,
            context_used INTEGER NOT NULL DEFAULT -1,
            context_max INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            last_message_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS bot_threads (
            thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_threads_parent ON threads(parent_thread_id);
        CREATE INDEX IF NOT EXISTS idx_threads_project ON threads(project_id);
        CREATE INDEX IF NOT EXISTS idx_threads_status ON threads(status);
        CREATE INDEX IF NOT EXISTS idx_threads_updated ON threads(updated_at DESC);

        CREATE TABLE IF NOT EXISTS events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            thread_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_events_thread_seq ON events(thread_id, seq);
        CREATE INDEX IF NOT EXISTS idx_events_thread_kind ON events(thread_id, kind);
        CREATE INDEX IF NOT EXISTS idx_events_thread_kind_seq ON events(thread_id, kind, seq);

        CREATE TABLE IF NOT EXISTS usage_snapshots (
            provider_instance_id TEXT PRIMARY KEY,
            environment_id TEXT NOT NULL,
            environment_name TEXT NOT NULL,
            provider_instance_name TEXT NOT NULL,
            driver TEXT NOT NULL,
            display_name TEXT NOT NULL,
            badge TEXT NOT NULL,
            available INTEGER NOT NULL,
            reason TEXT,
            message TEXT,
            windows_json TEXT NOT NULL,
            checked_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS token_sources (
            id TEXT PRIMARY KEY,
            driver TEXT NOT NULL,
            label TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS token_files (
            source TEXT NOT NULL,
            path TEXT NOT NULL,
            stamp TEXT NOT NULL,
            offset INTEGER NOT NULL,
            PRIMARY KEY (source, path)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS token_usage (
            driver TEXT NOT NULL,
            key TEXT NOT NULL,
            source TEXT NOT NULL,
            at INTEGER NOT NULL,
            model TEXT NOT NULL,
            input INTEGER NOT NULL,
            output INTEGER NOT NULL,
            cache_read INTEGER NOT NULL,
            cache_write INTEGER NOT NULL,
            cache_write_1h INTEGER NOT NULL,
            PRIMARY KEY (driver, key)
        ) WITHOUT ROWID;

        CREATE INDEX IF NOT EXISTS idx_token_usage_at ON token_usage(at);

        CREATE TABLE IF NOT EXISTS tracked_processes (
            id TEXT PRIMARY KEY,
            environment_id TEXT NOT NULL,
            environment_name TEXT NOT NULL,
            pid INTEGER NOT NULL,
            creation_time TEXT NOT NULL,
            thread_id TEXT,
            thread_title TEXT,
            label TEXT NOT NULL,
            command_line TEXT NOT NULL,
            cwd TEXT,
            ports_json TEXT NOT NULL,
            memory_mb REAL,
            started_at TEXT NOT NULL,
            status TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS peers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            is_local INTEGER NOT NULL DEFAULT 0,
            urls_json TEXT NOT NULL,
            active_url TEXT,
            status TEXT NOT NULL DEFAULT 'offline',
            version TEXT,
            last_seen_at TEXT,
            tunnel_hostname TEXT,
            tunnel_running INTEGER NOT NULL DEFAULT 0,
            token TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS kv_settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS scheduled_tasks (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            prompt TEXT NOT NULL,
            run_at TEXT NOT NULL,
            cron TEXT,
            max_runs INTEGER,
            runs INTEGER NOT NULL DEFAULT 0,
            active INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL,
            last_run_at TEXT,
            paused INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS agent_sessions (
            thread_id TEXT NOT NULL,
            provider_instance_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            seen_seq INTEGER NOT NULL,
            model TEXT NOT NULL,
            thinking_level TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (thread_id, provider_instance_id),
            FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS waits (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            what_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT,
            FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS remote_parents (
            thread_id TEXT PRIMARY KEY,
            environment_id TEXT NOT NULL,
            parent_thread_id TEXT NOT NULL,
            FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS report_outbox (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            environment_id TEXT NOT NULL,
            parent_thread_id TEXT NOT NULL,
            report_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_scheduled_active_run ON scheduled_tasks(active, run_at);",
    )?;

    // Safe migrations for older DBs
    let _ = conn.execute("ALTER TABLE threads ADD COLUMN settled INTEGER NOT NULL DEFAULT 0;", []);
    if conn.execute("ALTER TABLE threads ADD COLUMN dismissed INTEGER NOT NULL DEFAULT 0;", []).is_ok() {
        // Failures of the past that the user has seen would otherwise all come back as news.
        conn.execute("UPDATE threads SET dismissed = 1 WHERE unread = 0 OR settled = 1", [])?;
    }
    let _ = conn.execute(
        "ALTER TABLE provider_instances ADD COLUMN share_host_config INTEGER NOT NULL DEFAULT 1;",
        [],
    );
    let _ = conn.execute("ALTER TABLE threads ADD COLUMN auto_resume_json TEXT;", []);
    let _ = conn.execute("ALTER TABLE threads ADD COLUMN base_commit TEXT;", []);
    let _ = conn.execute("ALTER TABLE scheduled_tasks ADD COLUMN paused INTEGER NOT NULL DEFAULT 0;", []);
    Ok(())
}

fn map_scheduled_task(r: &Row) -> rusqlite::Result<ScheduledTaskRecord> {
    Ok(ScheduledTaskRecord {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        prompt: r.get(2)?,
        run_at: r.get(3)?,
        cron: r.get(4)?,
        max_runs: r.get(5)?,
        runs: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
        active: r.get::<_, i64>(7)? != 0,
        created_at: r.get(8)?,
        last_run_at: r.get(9)?,
        paused: r.get::<_, i64>(10)? != 0,
    })
}

fn map_project(r: &Row) -> rusqlite::Result<Project> {
    Ok(Project {
        repo_key: None,
        missing: false,
        id: r.get(0)?,
        environment_id: r.get(1)?,
        name: r.get(2)?,
        monogram: r.get(3)?,
        path: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

fn map_provider_instance(r: &Row) -> rusqlite::Result<ProviderInstance> {
    let driver_str: String = r.get(4)?;
    let driver = DriverKind::from_str_opt(&driver_str).unwrap_or(DriverKind::Claude);
    let models_json: Option<String> = r.get(15)?;
    let cached: Vec<ProviderModelInfo> = models_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let legacy_seed = cached.len() > 1
        && cached[0].favorite == Some(true)
        && cached[1..].iter().all(|m| m.favorite.is_none());
    let raw_def: Option<String> = r.get(14)?;
    let default_model = if legacy_seed && raw_def.as_deref() == Some(cached[0].id.as_str()) {
        None
    } else {
        raw_def
    };
    let signed_in_raw: Option<i64> = r.get(19)?;
    let share_raw: Option<i64> = r.get(8)?;
    Ok(ProviderInstance {
        id: r.get(0)?,
        name: r.get(1)?,
        display_name: r.get(2)?,
        badge: r.get(3)?,
        driver,
        enabled: r.get::<_, i64>(5)? != 0,
        show_in_usage: r.get::<_, i64>(6)? != 0,
        config_mode: ConfigMode::from_str_lossy(&r.get::<_, String>(7)?),
        share_host_config: Some(share_raw.map(|v| v != 0).unwrap_or(true)),
        config_dir: r.get(9)?,
        account_dir: r.get(10)?,
        command: r.get(11)?,
        launch_args: r
            .get::<_, Option<String>>(12)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        env: r
            .get::<_, Option<String>>(13)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        default_model,
        models: Some(if legacy_seed { vec![] } else { cached }),
        account_email: r.get(16)?,
        plan_label: r.get(17)?,
        cli_version: r.get(18)?,
        signed_in: signed_in_raw.map(|v| v != 0),
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
    })
}

fn map_thread(r: &Row) -> rusqlite::Result<Thread> {
    let auto_resume_json: Option<String> = r.get(23)?;
    Ok(Thread {
        id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        project_id: r.get(3)?,
        project_name: r.get(4)?,
        project_monogram: r.get(5)?,
        parent_thread_id: r.get(6)?,
        title: r.get(7)?,
        cwd: r.get(8)?,
        worktree_path: r.get(9)?,
        branch: r.get(10)?,
        base_commit: r.get(11)?,
        provider_instance_id: r.get(12)?,
        provider_instance_name: r.get(13)?,
        provider_driver: DriverKind::from_str_opt(&r.get::<_, String>(14)?)
            .unwrap_or(DriverKind::Claude),
        provider_badge: r.get(15)?,
        model: r.get(16)?,
        thinking_level: ThinkingLevel::from_str_opt(&r.get::<_, String>(17)?)
            .unwrap_or(ThinkingLevel::Medium),
        runtime_mode: RuntimeMode::from_str_opt(&r.get::<_, String>(18)?)
            .unwrap_or(RuntimeMode::Auto),
        acp_session_id: r.get(19)?,
        status: ThreadStatus::from_str_opt(&r.get::<_, String>(20)?).unwrap_or(ThreadStatus::Idle),
        settled: r.get::<_, i64>(21)? != 0,
        unread: r.get::<_, i64>(22)? != 0,
        auto_resume: auto_resume_json.and_then(|s| serde_json::from_str(&s).ok()),
        diff_added: r.get::<_, Option<i64>>(24)?.unwrap_or(0),
        diff_removed: r.get::<_, Option<i64>>(25)?.unwrap_or(0),
        active_subagents: r.get::<_, Option<i64>>(26)?.unwrap_or(0),
        total_subagents: r.get::<_, Option<i64>>(27)?.unwrap_or(0),
        context_used: r.get::<_, Option<i64>>(28)?.unwrap_or(-1),
        context_max: r.get::<_, Option<i64>>(29)?.unwrap_or(0),
        background_tasks: Vec::new(),
        created_at: r.get(30)?,
        updated_at: r.get(31)?,
        last_message_at: r.get(32)?,
        bot: r.get(33)?,
        dismissed: r.get(34)?,
        asks: false,
    })
}

fn map_event(r: &Row) -> rusqlite::Result<ThreadEvent> {
    let payload_json: String = r.get(4)?;
    let payload: Value = serde_json::from_str(&payload_json).unwrap_or_else(|_| json!({}));
    Ok(ThreadEvent {
        seq: r.get(0)?,
        id: r.get(1)?,
        thread_id: r.get(2)?,
        kind: r.get(3)?,
        payload,
        created_at: r.get(5)?,
    })
}

fn map_usage_snapshot(r: &Row) -> rusqlite::Result<ProviderUsageSnapshot> {
    let windows_json: String = r.get(10)?;
    Ok(ProviderUsageSnapshot {
        provider_instance_id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        provider_instance_name: r.get(3)?,
        driver: DriverKind::from_str_opt(&r.get::<_, String>(4)?).unwrap_or(DriverKind::Claude),
        display_name: r.get(5)?,
        badge: r.get(6)?,
        available: r.get::<_, i64>(7)? != 0,
        reason: r.get(8)?,
        message: r.get(9)?,
        windows: serde_json::from_str(&windows_json).unwrap_or_default(),
        checked_at: r.get(11)?,
    })
}

fn map_tracked_process(r: &Row) -> rusqlite::Result<TrackedProcess> {
    let ports_json: String = r.get(10)?;
    Ok(TrackedProcess {
        id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        pid: r.get::<_, i64>(3)? as u32,
        creation_time: r.get(4)?,
        thread_id: r.get(5)?,
        thread_title: r.get(6)?,
        label: r.get(7)?,
        command_line: r.get(8)?,
        cwd: r.get(9)?,
        ports: serde_json::from_str(&ports_json).unwrap_or_default(),
        memory_mb: r.get(11)?,
        started_at: r.get(12)?,
        status: r.get(13)?,
    })
}

fn map_peer(r: &Row) -> rusqlite::Result<StoredPeer> {
    let urls_json: String = r.get(3)?;
    Ok(StoredPeer {
        peer: EnvironmentPeer {
            id: r.get(0)?,
            name: r.get(1)?,
            is_local: r.get::<_, i64>(2)? != 0,
            urls: serde_json::from_str(&urls_json).unwrap_or_default(),
            active_url: r.get(4)?,
            status: r.get(5)?,
            version: r.get(6)?,
            last_seen_at: r.get(7)?,
            tunnel_hostname: r.get(8)?,
            tunnel_running: r.get::<_, i64>(9)? != 0,
        },
        token: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

fn normalize_history_events(events: &mut [ThreadEvent]) {
    let len = events.len();
    for i in 1..len.saturating_sub(1) {
        let is_legacy_form = events[i].kind == "form_request"
            && events[i].payload.get("async").and_then(|v| v.as_bool()) == Some(true)
            && events[i].payload.get("replacesChunk").is_none();
        if !is_legacy_form {
            continue;
        }
        let matches = events[i - 1].kind == "assistant_delta"
            && events[i + 1].kind == "assistant_message"
            && events[i - 1].payload.get("text") == events[i + 1].payload.get("content")
            && events[i]
                .payload
                .get("fields")
                .and_then(|f| f.as_array())
                .map(|fields| {
                    let txt = events[i - 1]
                        .payload
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    fields.iter().any(|field| {
                        field
                            .get("title")
                            .and_then(|t| t.as_str())
                            .map(|t| !t.is_empty() && txt.contains(t))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        if matches {
            let before_id = events[i - 1].id.clone();
            if let Some(obj) = events[i].payload.as_object_mut() {
                obj.insert("replacesChunk".to_string(), Value::String(before_id));
            }
            events[i + 1].kind = "status_change".to_string();
            events[i + 1].payload = json!({ "status": "form_displayed" });
        }
    }
}

fn extract_readable_text(kind: &str, payload_json: &str) -> String {
    #[derive(serde::Deserialize)]
    struct ReadableFields<'a> {
        #[serde(borrow)]
        content: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        text: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        message: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        title: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        command: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        output: Option<std::borrow::Cow<'a, str>>,
    }
    let Ok(f) = serde_json::from_str::<ReadableFields<'_>>(payload_json) else {
        return String::new();
    };
    for opt in [&f.content, &f.text, &f.message] {
        if let Some(s) = opt.as_deref() {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    if kind == "tool_call" {
        let mut parts: Vec<&str> = Vec::with_capacity(3);
        for opt in [&f.title, &f.command, &f.output] {
            if let Some(s) = opt.as_deref() {
                if !s.is_empty() {
                    parts.push(s);
                }
            }
        }
        return parts.join(" ");
    }
    String::new()
}

fn make_snippet(text: &str, lower_q: &str, q_chars: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = clean.to_lowercase();
    if let Some(byte_idx) = lower.find(lower_q) {
        let char_idx = lower[..byte_idx].chars().count();
        let total_chars = clean.chars().count();
        let start = char_idx.saturating_sub(28);
        let end = (char_idx + q_chars + 56).min(total_chars);
        let slice: String = clean.chars().skip(start).take(end - start).collect();
        let prefix = if start > 0 { "…" } else { "" };
        let suffix = if end < total_chars { "…" } else { "" };
        format!("{prefix}{slice}{suffix}")
    } else {
        clean.chars().take(96).collect()
    }
}

fn normalize_path_key(p: &str) -> String {
    let pb = PathBuf::from(p);
    let abs = std::fs::canonicalize(&pb).unwrap_or(pb);
    strip_win_verbatim(&abs)
        .to_string_lossy()
        .to_lowercase()
}

fn strip_win_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        p.to_path_buf()
    }
}
