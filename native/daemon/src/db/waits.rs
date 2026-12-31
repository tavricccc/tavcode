//! What conversations wait for. Kept in the database, so that a restart loses none of it.
use super::{now_iso, random_hex, DaemonStore};
use crate::types::{RuntimeMode, ThinkingLevel};
use rusqlite::{params, Row};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitFor {
    /// Another conversation to finish.
    Thread {
        thread_id: String,
        /// The waiting agent knows that the user has to answer a question there.
        #[serde(default)]
        told_about_question: bool,
    },
    /// Every GitHub Actions run of a commit.
    Ci { dir: String, commit: String },
    /// The conversation's own end, to start a new one with another agent.
    OwnEnd(Box<Successor>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Successor {
    pub instance_id: String,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub runtime_mode: RuntimeMode,
    pub title: Option<String>,
    pub message: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wait {
    pub id: String,
    pub thread_id: String,
    pub what: WaitFor,
    pub created_at: String,
    pub expires_at: Option<String>,
}

fn map_wait(r: &Row) -> rusqlite::Result<Wait> {
    let what: String = r.get(2)?;
    Ok(Wait {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        what: serde_json::from_str(&what)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e)))?,
        created_at: r.get(3)?,
        expires_at: r.get(4)?,
    })
}

impl DaemonStore {
    pub fn add_wait(&self, thread_id: &str, what: WaitFor, expires_at: Option<String>) -> Result<Wait, String> {
        let wait = Wait {
            id: format!("wait_{}", random_hex(5)),
            thread_id: thread_id.to_owned(),
            what,
            created_at: now_iso(),
            expires_at,
        };
        let what = serde_json::to_string(&wait.what).map_err(|e| e.to_string())?;
        self.writer
            .lock()
            .execute(
                "INSERT INTO waits (id, thread_id, what_json, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![wait.id, wait.thread_id, what, wait.created_at, wait.expires_at],
            )
            .map_err(|e| format!("Failed to save the wait: {e}"))?;
        Ok(wait)
    }

    /// Oldest first.
    pub fn list_waits(&self) -> Vec<Wait> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn
            .prepare_cached("SELECT id, thread_id, what_json, created_at, expires_at FROM waits ORDER BY created_at, id")
        else {
            return vec![];
        };
        let rows = stmt.query_map([], map_wait);
        rows.map(|it| it.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    pub fn update_wait(&self, wait: &Wait) {
        if let Ok(what) = serde_json::to_string(&wait.what) {
            let _ = self.writer.lock().execute("UPDATE waits SET what_json = ?1 WHERE id = ?2", params![what, wait.id]);
        }
    }

    /// False when it was over already, so that nothing happens twice.
    pub fn remove_wait(&self, id: &str) -> bool {
        self.writer.lock().execute("DELETE FROM waits WHERE id = ?1", params![id]).is_ok_and(|n| n > 0)
    }
}
