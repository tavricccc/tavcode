use super::*;

impl DaemonStore {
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
}
