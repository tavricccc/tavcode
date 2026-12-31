//! What each account that worked in a conversation still remembers of it.
use super::{now_iso, DaemonStore};
use crate::types::ThinkingLevel;
use rusqlite::params;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The session of one account in one conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    pub instance_id: String,
    pub session_id: String,
    /// The last event that the agent knows about.
    pub seen_seq: i64,
    pub model: String,
    pub thinking_level: ThinkingLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    User,
    Agent,
    /// A message that tavcode wrote, such as the report of a subagent.
    Report,
}

/// One message as the agents know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpokenMessage {
    /// When the agent got it, which is later than when a waiting message was sent.
    pub seq: i64,
    pub id: String,
    pub speaker: Speaker,
    pub text: String,
}

impl DaemonStore {
    pub fn save_agent_session(&self, thread_id: &str, session: &AgentSession) {
        let saved = self.writer.lock().execute(
            "INSERT OR REPLACE INTO agent_sessions
                (thread_id, provider_instance_id, session_id, seen_seq, model, thinking_level, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                thread_id,
                session.instance_id,
                session.session_id,
                session.seen_seq,
                session.model,
                session.thinking_level.as_str(),
                now_iso()
            ],
        );
        if let Err(e) = saved {
            eprintln!("[handoff] failed to save a session: {e}");
        }
    }

    /// The accounts that worked in a conversation, the best informed one first.
    pub fn list_agent_sessions(&self, thread_id: &str) -> Vec<AgentSession> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT provider_instance_id, session_id, seen_seq, model, thinking_level
             FROM agent_sessions WHERE thread_id = ?1 ORDER BY seen_seq DESC, updated_at DESC",
        ) else {
            return vec![];
        };
        let rows = stmt.query_map(params![thread_id], |r| {
            let level: String = r.get(4)?;
            Ok(AgentSession {
                instance_id: r.get(0)?,
                session_id: r.get(1)?,
                seen_seq: r.get(2)?,
                model: r.get(3)?,
                thinking_level: ThinkingLevel::from_str_opt(&level).unwrap_or(ThinkingLevel::Medium),
            })
        });
        rows.map(|it| it.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    pub fn get_agent_session(&self, thread_id: &str, instance_id: &str) -> Option<AgentSession> {
        self.list_agent_sessions(thread_id).into_iter().find(|s| s.instance_id == instance_id)
    }

    /// What was said after an event, in the order the agents got it. Leaves out `waiting`
    /// messages and those that were taken back.
    pub fn spoken_after(&self, thread_id: &str, after_seq: i64, waiting: &HashSet<String>) -> Vec<SpokenMessage> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT seq, id, kind, payload_json FROM events WHERE thread_id = ?1 AND (
                kind IN ('user_message', 'assistant_message')
                OR (kind = 'status_change' AND json_extract(payload_json, '$.messageId') IS NOT NULL)
             ) ORDER BY seq",
        ) else {
            return vec![];
        };
        let rows = stmt.query_map(params![thread_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
        });
        let mut messages = Vec::new();
        let mut moved: HashMap<String, Option<i64>> = HashMap::new();
        for (seq, id, kind, payload) in rows.into_iter().flatten().filter_map(Result::ok) {
            let Ok(payload) = serde_json::from_str::<Value>(&payload) else { continue };
            if kind == "status_change" {
                let place = match payload["status"].as_str() {
                    Some("delivered") => Some(seq),
                    Some("cancelled" | "withdrawn") => None,
                    _ => continue,
                };
                moved.insert(payload["messageId"].as_str().unwrap_or("").to_owned(), place);
                continue;
            }
            let speaker = match (kind.as_str(), payload["source"].as_str()) {
                ("assistant_message", _) => Speaker::Agent,
                (_, Some("subagent")) => Speaker::Report,
                _ => Speaker::User,
            };
            let mut text = payload["content"].as_str().unwrap_or("").trim().to_owned();
            for file in payload["attachments"].as_array().into_iter().flatten() {
                let name = file["path"].as_str().or(file["name"].as_str()).unwrap_or("");
                text.push_str(&format!("\n[attachment: {name}]"));
            }
            if !text.trim().is_empty() && !waiting.contains(&id) {
                messages.push(SpokenMessage { seq, id, speaker, text });
            }
        }
        messages.retain_mut(|m| match moved.get(&m.id) {
            Some(None) => false,
            Some(Some(seq)) => {
                m.seq = *seq;
                true
            }
            None => true,
        });
        messages.retain(|m| m.seq > after_seq);
        messages.sort_by_key(|m| m.seq);
        messages
    }
}
