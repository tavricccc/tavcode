use super::*;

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

impl DaemonStore {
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
}
