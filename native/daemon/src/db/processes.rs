use super::*;

impl DaemonStore {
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
}
