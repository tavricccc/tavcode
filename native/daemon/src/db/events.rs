use super::*;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummaryStats {
    pub total_events: i64,
    pub user_messages: i64,
    pub assistant_messages: i64,
    pub tool_calls: i64,
    pub last_seq: i64,
}

impl DaemonStore {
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

    pub fn get_thread_page_json(
        &self,
        thread_id: &str,
        before: i64,
        // Makes the page long enough to have this event.
        reach: Option<i64>,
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
        let cutoff = reach.map_or(cutoff, |seq| cutoff.min(seq));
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
}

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
