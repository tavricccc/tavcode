use crate::shared::tool_image_paths;
use rusqlite::{params, Connection};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const DB_COMPACTION_TARGET_VERSION: &str = "0.2.0";

const MAX_COMPACT_TITLE_CHARS: usize = 200;
const MAX_COMPACT_COMMAND_CHARS: usize = 1000;
const MAX_COMPACT_OUTPUT_CHARS: usize = 1500;
const MAX_COMPACT_INPUT_VALUE_CHARS: usize = 240;
const MAX_COMPACT_INPUT_KEYS: usize = 10;

#[derive(Debug, Clone, Default)]
pub struct CompactionCounts {
    pub events_removed: u64,
    pub events_compacted: u64,
    pub images_stripped: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DatabaseCompactionReport {
    pub before_db_bytes: u64,
    pub after_db_bytes: u64,
    pub reclaimed_bytes: i64,
    pub events_removed: u64,
    pub events_compacted: u64,
    pub images_stripped: u64,
}

pub fn compare_semver(a: Option<&str>, b: &str) -> i32 {
    let parse = |raw: Option<&str>| -> (u64, u64, u64) {
        let Some(s) = raw else { return (0, 0, 0) };
        let parts: Vec<u64> = s
            .trim()
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .take(3)
            .filter_map(|p| p.parse().ok())
            .collect();
        (
            *parts.first().unwrap_or(&0),
            *parts.get(1).unwrap_or(&0),
            *parts.get(2).unwrap_or(&0),
        )
    };
    let va = parse(a);
    let vb = parse(Some(b));
    if va < vb {
        -1
    } else if va > vb {
        1
    } else {
        0
    }
}

pub fn get_database_freelist_bytes(conn: &Connection) -> u64 {
    let page_count: u64 = conn
        .query_row("PRAGMA freelist_count;", [], |r| r.get(0))
        .unwrap_or(0);
    let page_size: u64 = conn
        .query_row("PRAGMA page_size;", [], |r| r.get(0))
        .unwrap_or(4096);
    page_count.saturating_mul(page_size)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let truncated: String = s.chars().take(max_chars).collect();
    format!("{truncated}…")
}

fn compact_tool_payload(payload: &Value) -> Value {
    let Some(obj) = payload.as_object() else {
        return payload.clone();
    };
    let mut out = Map::new();
    for k in [
        "toolCallId",
        "callId",
        "id",
        "kind",
        "status",
        "name",
        "toolName",
    ] {
        if let Some(v) = obj.get(k) {
            out.insert(k.to_string(), v.clone());
        }
    }
    if let Some(title) = obj.get("title").and_then(|v| v.as_str()) {
        out.insert(
            "title".to_string(),
            Value::String(truncate_chars(title, MAX_COMPACT_TITLE_CHARS)),
        );
    }
    if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
        out.insert(
            "command".to_string(),
            Value::String(truncate_chars(cmd, MAX_COMPACT_COMMAND_CHARS)),
        );
    }
    if let Some(output) = obj.get("output").and_then(|v| v.as_str()) {
        out.insert(
            "output".to_string(),
            Value::String(truncate_chars(output, MAX_COMPACT_OUTPUT_CHARS)),
        );
    }
    if let Some(input_obj) = obj.get("input").and_then(|v| v.as_object()) {
        let mut compact_in = Map::new();
        for (k, v) in input_obj.iter().take(MAX_COMPACT_INPUT_KEYS) {
            let kl = k.to_ascii_lowercase();
            if matches!(
                kl.as_str(),
                "content"
                    | "new_string"
                    | "old_string"
                    | "patch"
                    | "diff"
                    | "dataurl"
                    | "base64"
                    | "html"
                    | "script"
            ) {
                continue;
            }
            if let Some(s) = v.as_str() {
                compact_in.insert(
                    k.clone(),
                    Value::String(truncate_chars(s, MAX_COMPACT_INPUT_VALUE_CHARS)),
                );
            } else if v.is_number() || v.is_boolean() {
                compact_in.insert(k.clone(), v.clone());
            }
        }
        if !compact_in.is_empty() {
            out.insert("input".to_string(), Value::Object(compact_in));
        }
    }
    let img_paths = tool_image_paths(payload);
    if !img_paths.is_empty() {
        out.insert(
            "imagePaths".to_string(),
            Value::Array(img_paths.into_iter().map(Value::String).collect()),
        );
    }
    out.insert("compacted".to_string(), Value::Bool(true));
    Value::Object(out)
}

pub fn compact_thread_events_in_db(
    conn: &Connection,
    thread_id: &str,
    from_seq: i64,
    before_seq: Option<i64>,
    compact_tools: bool,
) -> CompactionCounts {
    let mut counts = CompactionCounts::default();

    let rows: Vec<(i64, String, String, String)> = {
        let sql = if before_seq.is_some() {
            "SELECT seq, id, kind, payload_json FROM events WHERE thread_id = ?1 AND seq >= ?2 AND seq < ?3 ORDER BY seq ASC"
        } else {
            "SELECT seq, id, kind, payload_json FROM events WHERE thread_id = ?1 AND seq >= ?2 ORDER BY seq ASC"
        };
        let mut stmt = match conn.prepare(sql) {
            Ok(s) => s,
            Err(_) => return counts,
        };
        let map_row = |r: &rusqlite::Row| -> rusqlite::Result<(i64, String, String, String)> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        };
        if let Some(b) = before_seq {
            stmt.query_map(params![thread_id, from_seq, b], map_row)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        } else {
            stmt.query_map(params![thread_id, from_seq], map_row)
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        }
    };

    if rows.is_empty() {
        return counts;
    }

    let mut to_delete: Vec<i64> = Vec::new();
    let mut to_update: Vec<(i64, String)> = Vec::new();

    // 1. Merge consecutive thinking_delta & assistant_delta runs
    let mut i = 0;
    while i < rows.len() {
        let (seq, _, ref kind, ref payload_json) = rows[i];
        if kind == "assistant_delta" || kind == "thinking_delta" {
            let mut j = i + 1;
            let mut merged = String::new();
            let mut first_val: Value =
                serde_json::from_str(payload_json).unwrap_or(Value::Object(Map::new()));
            if let Some(t) = first_val.get("text").and_then(|v| v.as_str()) {
                merged.push_str(t);
            }
            while j < rows.len() && rows[j].2 == *kind {
                if let Ok(v) = serde_json::from_str::<Value>(&rows[j].3) {
                    if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
                        merged.push_str(t);
                    }
                }
                to_delete.push(rows[j].0);
                j += 1;
            }
            if j > i + 1 {
                if let Some(obj) = first_val.as_object_mut() {
                    obj.insert("text".to_string(), Value::String(merged));
                }
                if let Ok(serialized) = serde_json::to_string(&first_val) {
                    to_update.push((seq, serialized));
                    counts.events_compacted += 1;
                }
            }
            i = j;
            continue;
        }

        // 2. Strip inline base64 dataUrl from user_message attachments if path exists
        if kind == "user_message" && payload_json.contains("dataUrl") {
            if let Ok(mut v) = serde_json::from_str::<Value>(payload_json) {
                let mut changed = false;
                if let Some(atts) = v.get_mut("attachments").and_then(|a| a.as_array_mut()) {
                    for att in atts.iter_mut() {
                        if let Some(obj) = att.as_object_mut() {
                            if obj.contains_key("dataUrl") {
                                obj.remove("dataUrl");
                                counts.images_stripped += 1;
                                changed = true;
                            }
                        }
                    }
                }
                if changed {
                    if let Ok(serialized) = serde_json::to_string(&v) {
                        to_update.push((seq, serialized));
                        counts.events_compacted += 1;
                    }
                }
            }
        }

        // 3. Compact bulky tool_call / tool_update payloads
        if compact_tools && (kind == "tool_call" || kind == "tool_update") && payload_json.len() > 4096 {
            if let Ok(v) = serde_json::from_str::<Value>(payload_json) {
                let compacted = compact_tool_payload(&v);
                if let Ok(serialized) = serde_json::to_string(&compacted) {
                    if serialized.len() < payload_json.len() {
                        to_update.push((seq, serialized));
                        counts.events_compacted += 1;
                    }
                }
            }
        }

        i += 1;
    }

    // 4. Deduplicate consecutive tool_update for the same toolCallId (keep latest).
    // A later update can add facts without repeating the status, so the one that has it stays.
    let mut last_tool_update: HashMap<String, (i64, bool)> = HashMap::new();
    for (seq, _, kind, payload_json) in &rows {
        if kind == "tool_update" {
            if let Ok(v) = serde_json::from_str::<Value>(payload_json) {
                if let Some(tcid) = v.get("toolCallId").and_then(|x| x.as_str()) {
                    let has_status = v.get("status").is_some_and(|s| !s.is_null());
                    let previous = last_tool_update.insert(tcid.to_string(), (*seq, has_status));
                    if let Some((prev_seq, _)) = previous.filter(|(_, prev_status)| has_status || !prev_status) {
                        to_delete.push(prev_seq);
                    }
                }
            }
        }
    }

    to_delete.sort_unstable();
    to_delete.dedup();
    let delete_set: HashSet<i64> = to_delete.iter().copied().collect();

    if !to_delete.is_empty() || !to_update.is_empty() {
        let _ = conn.execute_batch("BEGIN IMMEDIATE;");
        if let Ok(mut del_stmt) = conn.prepare_cached("DELETE FROM events WHERE seq = ?1") {
            for seq in &to_delete {
                if del_stmt.execute(params![seq]).is_ok() {
                    counts.events_removed += 1;
                }
            }
        }
        if let Ok(mut upd_stmt) =
            conn.prepare_cached("UPDATE events SET payload_json = ?1 WHERE seq = ?2")
        {
            for (seq, json) in &to_update {
                if !delete_set.contains(seq) {
                    let _ = upd_stmt.execute(params![json, seq]);
                }
            }
        }
        let _ = conn.execute_batch("COMMIT;");
    }

    counts
}

pub fn compact_full_database(
    conn: &Connection,
    db_path: &Path,
    exclude_thread_ids: &HashSet<String>,
    vacuum: bool,
    compact_tools: bool,
) -> DatabaseCompactionReport {
    let file_size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let before_db_bytes = file_size(db_path);

    let thread_ids: Vec<String> = conn
        .prepare("SELECT id FROM threads")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |r| r.get::<_, String>(0))
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();

    let mut total = CompactionCounts::default();
    for tid in thread_ids {
        if exclude_thread_ids.contains(&tid) {
            continue;
        }
        let c = compact_thread_events_in_db(conn, &tid, 0, None, compact_tools);
        total.events_removed += c.events_removed;
        total.events_compacted += c.events_compacted;
        total.images_stripped += c.images_stripped;
    }

    if vacuum {
        let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;");
    }

    let after_db_bytes = file_size(db_path);
    let reclaimed_bytes = before_db_bytes as i64 - after_db_bytes as i64;
    DatabaseCompactionReport {
        before_db_bytes,
        after_db_bytes,
        reclaimed_bytes,
        events_removed: total.events_removed,
        events_compacted: total.events_compacted,
        images_stripped: total.images_stripped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_up_keeps_the_last_status_of_a_tool() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE events (seq INTEGER PRIMARY KEY, id TEXT, thread_id TEXT, kind TEXT, payload_json TEXT);")
            .unwrap();
        for (seq, payload) in [
            (1, r#"{"toolCallId":"c","status":"in_progress"}"#),
            (2, r#"{"toolCallId":"c","status":"completed"}"#),
            (3, r#"{"toolCallId":"c","_meta":{"step":1}}"#),
            (4, r#"{"toolCallId":"c","_meta":{"step":2}}"#),
        ] {
            conn.execute("INSERT INTO events VALUES (?1, ?1, 't', 'tool_update', ?2)", params![seq, payload]).unwrap();
        }
        compact_thread_events_in_db(&conn, "t", 0, None, true);
        let mut stmt = conn.prepare("SELECT seq FROM events ORDER BY seq").unwrap();
        let left: Vec<i64> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, [2, 4]);
    }
}
