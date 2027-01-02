use super::*;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSearchHit {
    pub thread_id: String,
    pub snippet: String,
    pub match_count: usize,
    /// The event the snippet is from: the newest message with a match, or else the newest tool call.
    pub event_id: String,
    pub seq: i64,
}

const MAX_SEARCH_INDEX_ENTRIES: usize = 16_384;
const MAX_SEARCH_INDEX_BYTES: usize = 8 * 1024 * 1024;

struct SearchEntry {
    pub(super) seq: i64,
    pub(super) thread_id: String,
    pub(super) lower: String,
    message: bool,
}

pub(super) struct SearchIndex {
    pub(super) gen: u64,
    pub(super) data_version: i64,
    total_bytes: usize,
    entries: Vec<SearchEntry>,
}

pub(super) enum SearchIndexState {
    Empty,
    Ready(SearchIndex),
    Oversized { gen: u64, data_version: i64 },
}

impl SearchIndex {
    pub(super) fn new(gen: u64, data_version: i64) -> Self {
        Self {
            gen,
            data_version,
            total_bytes: 0,
            entries: Vec::new(),
        }
    }

    /// Returns `false` if inserting this entry would exceed bounded memory limits.
    pub(super) fn try_push(&mut self, seq: i64, thread_id: String, kind: &str, payload_json: &str) -> bool {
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
            message: is_message(kind),
        });
        true
    }
}

/// What was said, which a search looks for more often than what a tool printed.
fn is_message(kind: &str) -> bool {
    matches!(kind, "user_message" | "assistant_message")
}

pub(super) fn is_searchable_kind(kind: &str) -> bool {
    matches!(
        kind,
        "user_message" | "assistant_message" | "tool_call" | "error" | "system_notice"
    )
}

impl DaemonStore {
    pub(super) fn invalidate_search_index(&self) {
        self.search_index_gen.fetch_add(1, Ordering::AcqRel);
        *self.search_index.write() = SearchIndexState::Empty;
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

        let rows: Vec<(String, String, String, String, i64)> = {
            let conn = self.read_conn();
            let mut stmt = match conn.prepare_cached(
                "SELECT thread_id, kind, payload_json, id, seq FROM events
                 WHERE kind IN ('user_message', 'assistant_message', 'tool_call', 'error', 'system_notice')
                   AND payload_json LIKE ?1 ESCAPE '\\'
                 ORDER BY seq DESC LIMIT 500",
            ) {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            stmt.query_map(params![pattern], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };

        let q_char_len = q.chars().count();
        let mut order: Vec<String> = Vec::new();
        // With each hit, whether it is from a message.
        let mut by_thread: HashMap<String, (ThreadSearchHit, bool)> = HashMap::new();

        for (tid, kind, payload_json, event_id, seq) in rows {
            let text = extract_readable_text(&kind, &payload_json);
            if text.is_empty() || !text.to_lowercase().contains(lower_q) {
                continue;
            }
            let message = is_message(&kind);
            if let Some((hit, from_message)) = by_thread.get_mut(&tid) {
                hit.match_count += 1;
                if message && !*from_message {
                    *from_message = true;
                    hit.snippet = make_snippet(&text, lower_q, q_char_len);
                    hit.event_id = event_id;
                    hit.seq = seq;
                }
            } else if by_thread.len() < safe_limit {
                let snippet = make_snippet(&text, lower_q, q_char_len);
                order.push(tid.clone());
                by_thread.insert(
                    tid.clone(),
                    (ThreadSearchHit { thread_id: tid, snippet, match_count: 1, event_id, seq }, message),
                );
            }
        }

        order
            .into_iter()
            .filter_map(|id| by_thread.remove(&id).map(|(hit, _)| hit))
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
                    let mut by_thread: HashMap<String, (i64, usize, bool)> = HashMap::new();
                    let mut matched_rows = 0usize;

                    for entry in idx.entries.iter().rev() {
                        if !entry.lower.contains(&lower_q) {
                            continue;
                        }
                        matched_rows += 1;
                        if let Some(hit) = by_thread.get_mut(&entry.thread_id) {
                            hit.1 += 1;
                            if entry.message && !hit.2 {
                                (hit.0, hit.2) = (entry.seq, true);
                            }
                        } else if by_thread.len() < safe_limit {
                            order.push(entry.thread_id.clone());
                            by_thread.insert(entry.thread_id.clone(), (entry.seq, 1, entry.message));
                        }
                        if matched_rows >= 500 {
                            break;
                        }
                    }

                    Some(
                        order
                            .into_iter()
                            .filter_map(|id| by_thread.remove(&id).map(|(seq, cnt, _)| (id, seq, cnt)))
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
        let Ok(mut stmt) = conn.prepare_cached("SELECT kind, payload_json, id FROM events WHERE seq = ?1")
        else {
            return self.search_threads_sql_fallback(q, &lower_q, safe_limit);
        };
        let mut hits = Vec::with_capacity(matched.len());
        for (tid, seq, count) in matched {
            let (snippet, event_id) = stmt
                .query_row(params![seq], |r| {
                    let kind: String = r.get(0)?;
                    let pj: String = r.get(1)?;
                    Ok((extract_readable_text(&kind, &pj), r.get(2)?))
                })
                .ok()
                .map(|(text, id): (String, String)| (make_snippet(&text, &lower_q, q_char_len), id))
                .unwrap_or_default();
            hits.push(ThreadSearchHit {
                thread_id: tid,
                snippet,
                match_count: count,
                event_id,
                seq,
            });
        }
        hits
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

/// Markdown as it reads on screen, without the marks for headings, tables, emphasis, code and links.
fn without_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim_start().trim_start_matches(['#', '>']).trim_start();
        let line = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
        // The line below the heading of a table, a divider, or the start or end of a code block.
        if line.starts_with("```") || (!line.is_empty() && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '='))) {
            continue;
        }
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            // Only the text of a link is shown, not where it leads.
            let target = rest.strip_prefix("](").and_then(|after| after.find(')').map(|end| &after[end + 1..]));
            if let Some(after) = target {
                rest = after;
                continue;
            }
            let is_link = || rest.find("](").is_some_and(|at| !rest[1..at].contains('['));
            match c {
                '|' => out.push(' '),
                '`' => {}
                '*' if rest.starts_with("**") => rest = &rest[1..],
                '[' if is_link() => {}
                _ => out.push(c),
            }
            rest = &rest[c.len_utf8()..];
        }
        out.push(' ');
    }
    out
}

fn make_snippet(text: &str, lower_q: &str, q_chars: usize) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = one_line(&without_markup(text));
    // The marks themselves may be what is searched for.
    let clean = if plain.to_lowercase().contains(lower_q) { plain } else { one_line(text) };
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

#[cfg(test)]
mod tests {
    use super::make_snippet;

    #[test]
    fn a_snippet_reads_as_on_screen_around_the_match() {
        let snippet = |text: &str, query: &str| make_snippet(text, query, query.chars().count());
        assert_eq!(snippet("## 結論\n\n| 項目 | 搜尋 |\n| --- | --- |\n| a | **快** |", "搜尋"), "結論 項目 搜尋 a 快");
        assert_eq!(snippet("看 [搜尋.rs](file:///a/b.rs) 的 `fn find`", "搜尋"), "看 搜尋.rs 的 fn find");
        // What is only in the marks is still found.
        assert!(snippet("看 [這裡](file:///a/needle.rs)", "needle").contains("needle"));
        assert!(snippet("a[0] and f[1](x)", "a[0]").starts_with("a[0] and"));
    }
}
