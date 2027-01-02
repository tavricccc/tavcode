use super::*;

impl DaemonStore {
    pub(super) fn ensure_defaults(&self) {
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
}

pub(super) fn configure_connection(conn: &Connection) -> rusqlite::Result<()> {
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

pub(super) fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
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
