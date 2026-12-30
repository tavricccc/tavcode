//! Threads started from another device, and the reports still owed to it.
use super::{now_iso, DaemonStore};
use crate::subagent_report::{PendingReport, ReportTarget, SubagentReport};
use rusqlite::{params, OptionalExtension};

impl DaemonStore {
    pub fn set_report_target(&self, thread_id: &str, target: &ReportTarget) -> Result<(), String> {
        self.writer
            .lock()
            .execute(
                "INSERT OR REPLACE INTO remote_parents (thread_id, environment_id, parent_thread_id) VALUES (?1, ?2, ?3)",
                params![thread_id, target.environment_id, target.thread_id],
            )
            .map(|_| ())
            .map_err(|e| format!("Failed to save where to report: {e}"))
    }

    pub fn get_report_target(&self, thread_id: &str) -> Option<ReportTarget> {
        self.read_conn()
            .query_row(
                "SELECT environment_id, parent_thread_id FROM remote_parents WHERE thread_id = ?1",
                params![thread_id],
                |r| Ok(ReportTarget { environment_id: r.get(0)?, thread_id: r.get(1)? }),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn queue_report(&self, target: &ReportTarget, report: &SubagentReport) -> Result<(), String> {
        let body = serde_json::to_string(report).map_err(|e| e.to_string())?;
        self.writer
            .lock()
            .execute(
                "INSERT INTO report_outbox (environment_id, parent_thread_id, report_json, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![target.environment_id, target.thread_id, body, now_iso()],
            )
            .map(|_| ())
            .map_err(|e| format!("Failed to queue a report: {e}"))
    }

    /// Oldest first, so the runs of one thread arrive in order.
    pub fn list_pending_reports(&self) -> Vec<PendingReport> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT id, environment_id, parent_thread_id, report_json, created_at FROM report_outbox ORDER BY id",
        ) else {
            return vec![];
        };
        let rows = stmt.query_map([], |r| {
            let body: String = r.get(3)?;
            let report = serde_json::from_str(&body)
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e)))?;
            Ok(PendingReport {
                id: r.get(0)?,
                target: ReportTarget { environment_id: r.get(1)?, thread_id: r.get(2)? },
                report,
                created_at: r.get(4)?,
            })
        });
        rows.map(|it| it.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    pub fn remove_pending_report(&self, id: i64) {
        let _ = self.writer.lock().execute("DELETE FROM report_outbox WHERE id = ?1", params![id]);
    }

    /// Whether the thread has an event of this kind with this value in its payload.
    pub fn has_event_with(&self, thread_id: &str, kind: &str, field: &str, value: &str) -> bool {
        self.read_conn()
            .query_row(
                "SELECT 1 FROM events WHERE thread_id = ?1 AND kind = ?2 AND json_extract(payload_json, ?3) = ?4 LIMIT 1",
                params![thread_id, kind, format!("$.{field}"), value],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }
}
