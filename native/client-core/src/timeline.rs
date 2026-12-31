//! Faithfully mirrors `apps/web/src/lib/mergeEvent.ts`, `timelineBlocks.ts`,
//! `editPaths.ts`, `backgroundTasks.ts`, and `conversationFiles.ts` in native Rust.

use crate::file_ref::{RefKind, find_bare_paths, parse_codespan_file_ref, parse_file_ref};
use crate::markdown::{Block, Span, SpanKind, parse_markdown, parse_user_text};
use crate::protocol::ThreadEvent;
use chrono::{DateTime, Local, Timelike, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub enum WorkItem {
    Event(ThreadEvent),
    Batch(Vec<ThreadEvent>),
}

#[derive(Debug, Clone)]
pub enum TimelineBlock {
    Event {
        event: ThreadEvent,
        is_final: bool,
    },
    Work {
        id: String,
        items: Vec<WorkItem>,
        active: bool,
        /// Only the first work group in a turn has a header, with the time the turn took.
        timing: Option<Turn>,
    },
}

/// How long the agent worked on one message, up to where its answer began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub start: String,
    pub end: String,
    /// The clock is still running: no answer has begun.
    pub live: bool,
}

impl Turn {
    pub fn elapsed_ms(&self, now: DateTime<Utc>) -> u64 {
        let at = |time: &str| DateTime::parse_from_rfc3339(time).ok().map(|at| at.with_timezone(&Utc));
        let end = if self.live { Some(now) } else { at(&self.end) };
        // The clock of the computer that runs the agent may be ahead of this one.
        at(&self.start).zip(end).map_or(0, |(start, end)| (end - start).num_milliseconds().max(0) as u64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    Read,
    Edit,
    Command,
    Search,
    Other,
}

#[derive(Debug, Clone)]
pub struct ToolMeta {
    pub category: ToolCategory,
    pub paths: Vec<String>,
    pub label: String,
    pub cmd: String,
    pub output_text: String,
    pub input_text: String,
    pub has_details: bool,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub struct BackgroundTask {
    pub id: String,
    pub created_at: String,
    pub label: String,
    pub output: String,
    pub raw_status: String,
    pub status: &'static str,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct TurnImage {
    pub thread_id: String,
    pub event_id: Option<String>,
    pub path: String,
    pub name: String,
    pub data_url: Option<String>,
    pub named: bool,
}

/// Extract text content from a thread event payload (`content`, `text`, or `message`).
pub fn event_text(event: &ThreadEvent) -> String {
    event_text_ref(event).to_owned()
}

pub fn event_text_ref(event: &ThreadEvent) -> &str {
    ["content", "text", "message"].into_iter()
        .find_map(|key| event.payload.get(key).and_then(Value::as_str))
        .unwrap_or_default()
}

/// Format an ISO-8601 timestamp as Taiwan clock time, e.g. `下午09:55` or `上午09:05`,
/// matching `Date.prototype.toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit" })`.
pub fn format_clock_time(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let local = dt.with_timezone(&Local);
    let hour24 = local.hour();
    let (period, hour12) = if hour24 < 12 {
        ("上午", if hour24 == 0 { 12 } else { hour24 })
    } else {
        ("下午", if hour24 == 12 { 12 } else { hour24 - 12 })
    };
    format!("{period}{hour12:02}:{:02}", local.minute())
}

/// Format relative time compactly, matching `apps/web/src/lib/format.ts` (`剛剛`, `8m`, `2h`, `3d`, `2mo`).
pub fn format_relative_time_compact(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let diff_sec = Utc::now()
        .signed_duration_since(dt.with_timezone(&Utc))
        .num_seconds()
        .max(0);
    if diff_sec < 60 {
        return "剛剛".to_string();
    }
    let diff_min = diff_sec / 60;
    if diff_min < 60 {
        return format!("{diff_min}m");
    }
    let diff_hr = diff_min / 60;
    if diff_hr < 24 {
        return format!("{diff_hr}h");
    }
    let diff_day = diff_hr / 24;
    if diff_day < 30 {
        return format!("{diff_day}d");
    }
    format!("{}mo", diff_day / 30)
}

/// Format duration in ms compactly, matching `formatElapsed` / `formatDurationCompact` (`<1s`, `42s`, `1m 23s`, `2m`).
/// Port of `formatDuration` in `apps/web/src/lib/format.ts`.
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s}s"),
        _ => format!("{h}h {m}m {s}s"),
    }
}

pub fn format_elapsed_ms(ms: u64) -> String {
    let sec = ms / 1000;
    if sec < 1 {
        return "<1s".to_string();
    }
    if sec < 60 {
        return format!("{sec}s");
    }
    let m = sec / 60;
    let s = sec % 60;
    if s > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{m}m")
    }
}

/// Collapse Markdown/newlines into a clean single-line summary matching `cleanSingleLine`.
pub fn clean_single_line(raw: &str) -> String {
    let mut s = raw.to_string();
    // Strip fenced code blocks
    while let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let end = start + 3 + rel_end + 3;
            s.replace_range(start..end, " [程式碼] ");
        } else {
            break;
        }
    }
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let trimmed = line.trim_start_matches('#').trim_start();
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    let stripped: String = out
        .chars()
        .filter(|c| !matches!(c, '`' | '*' | '_' | '~' | '>'))
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

const GENERIC_TOOL_TITLES: &[&str] = &[
    "terminal",
    "bash",
    "load skill",
    "skill",
    "read",
    "read file",
    "edit",
    "write",
    "search",
    "find",
    "grep",
    "glob",
    "run command",
    "execute",
    "執行工具",
];

fn is_generic_tool_title(title: &str) -> bool {
    GENERIC_TOOL_TITLES.contains(&title.trim().to_ascii_lowercase().as_str())
}

fn is_empty_plain_object(v: &Value) -> bool {
    v.as_object().is_some_and(|m| m.is_empty())
}

/// Replay a full persisted event list through `merge_thread_event` so `tool_update`,
/// `approval_resolved`, `plan`, and pending messages match the web store exactly.
pub fn replay_thread_events(raw: Vec<ThreadEvent>) -> Vec<ThreadEvent> {
    let mut merged = Vec::with_capacity(raw.len());
    for ev in raw {
        merge_thread_event(&mut merged, ev);
    }
    merged
}

/// Pages end at complete turn boundaries. Replay only the older page, leaving
/// pending messages and live streams in the current page untouched.
pub fn prepend_history(current: &mut Vec<ThreadEvent>, older: Vec<ThreadEvent>) {
    let mut prefix = replay_thread_events(older);
    // Initial history may include the latest command announcement outside the page.
    // Prefer that copy, even when its original page is loaded later.
    if current.iter().any(is_command_menu) {
        prefix.retain(|event| !is_command_menu(event));
    }
    prefix.append(current);
    *current = prefix;
}

fn is_command_menu(event: &ThreadEvent) -> bool {
    event.kind == "status_change" && event.payload.get("status").and_then(Value::as_str) == Some("commands")
}

/// Merge an incoming streaming or persisted `ThreadEvent` into an existing event list.
/// Faithfully mirrors `apps/web/src/lib/mergeEvent.ts`.
pub fn merge_thread_event(events: &mut Vec<ThreadEvent>, incoming: ThreadEvent) {
    // HTTP history and WS catch-up can overlap. Only a newer chunk or the
    // authoritative snapshot may update an existing native stream.
    if incoming.payload.get("_streamKey").and_then(Value::as_str) == Some(incoming.id.as_str()) {
        if let Some(old) = events.iter_mut().rev().find(|e| e.id == incoming.id) {
            if old.seq > 0 { return; }
            if incoming.seq > 0 {
                let mut next = incoming;
                next.payload.insert("_streamStartedAt".into(), Value::String(old.created_at.clone()));
                *old = next;
            } else {
                let chunk = |e: &ThreadEvent| e.payload.get("_chunk").and_then(Value::as_u64).unwrap_or(0);
                let snapshot = incoming.payload.get("_snapshot") == Some(&Value::Bool(true));
                if chunk(&incoming) < chunk(old) || (!snapshot && chunk(&incoming) == chunk(old)) {
                    return;
                }
                let mut next = incoming;
                if !snapshot {
                    let text = event_text(old) + &event_text(&next);
                    next.payload.insert("text".into(), Value::String(text));
                }
                *old = next;
            }
            return;
        }
    }
    // Deduplicate identical positive seq (except tool_update/approval_resolved which merge in place)
    if incoming.seq > 0
        && !matches!(
            incoming.kind.as_str(),
            "tool_update" | "approval_resolved" | "status_change" | "plan"
        )
    {
        if let Some(existing) = events
            .iter_mut()
            .rev()
            .take(64)
            .find(|e| e.id == incoming.id || (e.seq > 0 && e.seq == incoming.seq))
        {
            *existing = incoming;
            return;
        }
    }

    // Keep waiting (pending) user bubbles below live output until started
    let mut split = events.len();
    while split > 0
        && events[split - 1].kind == "user_message"
        && events[split - 1]
            .payload
            .get("pending")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        split -= 1;
    }
    let mut waiting: Vec<ThreadEvent> = events.drain(split..).collect();

    if incoming.kind == "form_request" {
        let replaces = incoming
            .payload
            .get("replacesChunk")
            .and_then(|v| v.as_str());
        if let (Some(rep), Some(last)) = (replaces, events.last()) {
            if last.kind == "assistant_delta" && last.id == rep {
                events.pop();
            }
        }
    }

    if incoming.kind == "form_resolved"
        && events
            .last()
            .is_some_and(|e| e.kind == "assistant_delta")
    {
        let pos = events.len() - 1;
        events.insert(pos, incoming);
    } else if incoming.kind == "status_change" && incoming.payload.contains_key("messageId") {
        let target_id = incoming
            .payload
            .get("messageId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Some(idx) = waiting.iter().position(|w| w.id == target_id) {
            let mut item = waiting.remove(idx);
            let status = incoming
                .payload
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if status != "withdrawn" {
                item.created_at = incoming.created_at.clone();
                item.payload.insert("pending".into(), Value::Bool(false));
                item.payload
                    .insert("cancelled".into(), Value::Bool(status == "cancelled"));
                events.push(item);
            }
        }
    } else if incoming.kind == "user_message"
        && incoming
            .payload
            .get("pending")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        waiting.push(incoming);
    } else if incoming.kind == "assistant_delta" || incoming.kind == "thinking_delta" {
        let delta_text = incoming
            .payload
            .get("text")
            .or_else(|| incoming.payload.get("delta"))
            .or_else(|| incoming.payload.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let stream_key = incoming.payload.get("_streamKey");
        let can_merge = events.last().is_some_and(|last| {
            last.kind == incoming.kind && last.payload.get("_streamKey") == stream_key
        });
        if can_merge {
            if let Some(last) = events.last_mut() {
                let replace_live = incoming.kind == "thinking_delta"
                    && incoming.seq > 0
                    && last.seq == 0
                    && incoming.id == last.id;
                if incoming.seq > 0 {
                    last.seq = incoming.seq;
                }
                let next_text = if replace_live {
                    delta_text
                } else {
                    let prev = last
                        .payload
                        .get("text")
                        .or_else(|| last.payload.get("content"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    format!("{prev}{delta_text}")
                };
                // Electron history can store deltas under content, which event_text prefers.
                if let Some(content) = last.payload.get_mut("content").filter(|v| v.is_string()) {
                    *content = Value::String(next_text.clone());
                }
                last.payload.insert("text".into(), Value::String(next_text));
            }
        } else {
            let mut ev = incoming;
            ev.payload.insert("text".into(), Value::String(delta_text));
            events.push(ev);
        }
    } else if incoming.kind == "plan" {
        // Every ACP plan replaces the previous plan in the current turn
        let mut idx = events.len();
        let mut found = None;
        while idx > 0 {
            idx -= 1;
            if events[idx].kind == "user_message" {
                break;
            }
            if events[idx].kind == "plan" {
                found = Some(idx);
                break;
            }
        }
        if let Some(i) = found {
            let prev_id = events[i].id.clone();
            let mut next = incoming;
            next.id = prev_id;
            events[i] = next;
        } else {
            events.push(incoming);
        }
    } else if incoming.kind == "tool_update" || incoming.kind == "tool_call" {
        let call_id = incoming
            .payload
            .get("toolCallId")
            .or_else(|| incoming.payload.get("callId"))
            .or_else(|| incoming.payload.get("id"))
            .cloned();
        let mut match_idx: Option<usize> = None;
        if incoming.kind == "tool_update" {
            for i in (0..events.len()).rev() {
                if events[i].kind != "tool_call" && events[i].kind != "tool_update" {
                    continue;
                }
                let target = events[i]
                    .payload
                    .get("toolCallId")
                    .or_else(|| events[i].payload.get("callId"))
                    .or_else(|| events[i].payload.get("id"));
                if (call_id.is_some() && target == call_id.as_ref())
                    || (call_id.is_none() && events[i].id == incoming.id)
                {
                    match_idx = Some(i);
                    break;
                }
            }
        }
        let mut base = match match_idx {
            Some(i) => events[i].clone(),
            None => incoming.clone(),
        };
        for (key, value) in &incoming.payload {
            if value.is_null() {
                base.payload.entry(key.clone()).or_insert(Value::Null);
                continue;
            }
            if key == "rawInput"
                && is_empty_plain_object(value)
                && base
                    .payload
                    .get("rawInput")
                    .and_then(|v| v.as_object())
                    .is_some_and(|m| !m.is_empty())
            {
                continue;
            }
            if (key == "content" || key == "locations")
                && value.as_array().is_some_and(|a| a.is_empty())
                && base
                    .payload
                    .get(key)
                    .and_then(|v| v.as_array())
                    .is_some_and(|a| !a.is_empty())
            {
                continue;
            }
            if key == "title" {
                if let Some(next_title) = value.as_str() {
                    let next_trim = next_title.trim();
                    let prev_trim = base
                        .payload
                        .get("title")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim())
                        .unwrap_or("");
                    if next_trim.is_empty() {
                        continue;
                    }
                    if !prev_trim.is_empty()
                        && !is_generic_tool_title(prev_trim)
                        && is_generic_tool_title(next_trim)
                    {
                        continue;
                    }
                }
            }
            base.payload.insert(key.clone(), value.clone());
        }
        if match_idx.is_some() {
            // The service only serves an image through the event that names it.
            let paths = tool_image_paths(&incoming.payload);
            if !paths.is_empty() {
                let sources = base.payload.entry(IMAGE_EVENTS.into()).or_insert_with(|| Value::Object(Default::default()));
                if let Some(sources) = sources.as_object_mut() {
                    sources.extend(paths.into_iter().map(|path| (path, Value::String(incoming.id.clone()))));
                }
            }
        }
        if let Some(meta) = incoming.payload.get("_meta").and_then(|v| v.as_object()) {
            if let Some(delta) = meta
                .get("terminal_output_delta")
                .and_then(|v| v.get("data"))
                .and_then(|v| v.as_str())
            {
                let prev = base
                    .payload
                    .get("terminalOutput")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                base.payload.insert(
                    "terminalOutput".into(),
                    Value::String(format!("{prev}{delta}")),
                );
            } else if let Some(full) = meta
                .get("terminal_output")
                .and_then(|v| v.get("data"))
                .and_then(|v| v.as_str())
            {
                if !full.is_empty() {
                    base.payload
                        .insert("terminalOutput".into(), Value::String(full.to_string()));
                }
            }
        }
        if let Some(i) = match_idx {
            events[i] = base;
        } else {
            events.push(base);
        }
    } else if incoming.kind == "approval_resolved" {
        let req_id = incoming.payload.get("requestId");
        if let Some(req) = events
            .iter_mut()
            .find(|e| e.kind == "approval_request" && e.payload.get("requestId") == req_id)
        {
            req.payload.insert("resolved".into(), Value::Bool(true));
            if let Some(dec) = incoming.payload.get("decision") {
                req.payload.insert("decision".into(), dec.clone());
            }
        }
    } else {
        let is_stopped = incoming.kind == "status_change"
            && incoming.payload.get("status").and_then(|v| v.as_str()) == Some("stopped");
        if incoming.kind == "error" || is_stopped {
            for item in events.iter_mut().rev() {
                if item.kind == "user_message"
                    && !item
                        .payload
                        .get("cancelled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                {
                    break;
                }
                if item.kind == "approval_request"
                    && !item
                        .payload
                        .get("resolved")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                {
                    item.payload.insert("resolved".into(), Value::Bool(true));
                    item.payload
                        .insert("decision".into(), Value::String("deny".into()));
                } else if item.kind == "secret_request" {
                    item.payload.insert("interrupted".into(), Value::Bool(true));
                }
            }
            for mut item in waiting.drain(..) {
                item.payload.insert("pending".into(), Value::Bool(false));
                item.payload.insert("cancelled".into(), Value::Bool(true));
                events.push(item);
            }
        }
        if incoming.kind == "assistant_message"
            && !incoming.payload.contains_key("_streamKey")
            && events
                .last()
                .is_some_and(|e| e.kind == "assistant_delta")
        {
            let prev = events.pop().unwrap();
            let mut next = incoming;
            next.payload
                .insert("_streamStartedAt".into(), Value::String(prev.created_at));
            next.payload
                .insert("_streamId".into(), Value::String(prev.id));
            events.push(next);
        } else {
            events.push(incoming);
        }
    }

    events.extend(waiting);
}

// Match each run separately. A follow-up on the same child can be running
// while an earlier completion is still visible in history.
fn subagent_pairs(events: &[ThreadEvent]) -> HashMap<usize, usize> {
    let mut pending = HashMap::new();
    let mut pairs = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        let kind = event.kind.as_str();
        if !matches!(kind, "subagent_spawned" | "subagent_completed") {
            continue;
        }
        let Some(child) = event.payload.get("childThreadId").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        if kind == "subagent_spawned" {
            pending.insert(child, index);
        } else if let Some(start) = pending.remove(child) {
            pairs.insert(index, start);
            pairs.insert(start, index);
        }
    }
    pairs
}

fn subagent_result(start: &ThreadEvent, end: &ThreadEvent) -> ThreadEvent {
    let mut result = end.clone();
    for key in ["title", "providerDriver", "providerBadge", "model"] {
        if let Some(value) = start.payload.get(key) {
            result.payload.entry(key.into()).or_insert_with(|| value.clone());
        }
    }
    if !result.payload.contains_key("durationMs")
        && let (Ok(from), Ok(to)) = (
            DateTime::parse_from_rfc3339(&start.created_at),
            DateTime::parse_from_rfc3339(&end.created_at),
        )
    {
        result.payload.insert("durationMs".into(), Value::from((to - from).num_milliseconds().max(0)));
    }
    result
}

/// Gives the first work group of a turn its time.
fn finish_turn(blocks: &mut [TimelineBlock], first_group: Option<usize>, turn: Option<Turn>) {
    if let Some(TimelineBlock::Work { timing, .. }) = first_group.and_then(|at| blocks.get_mut(at)) {
        *timing = turn;
    }
}

pub fn build_timeline_blocks(events: &[ThreadEvent], running: bool) -> Vec<TimelineBlock> {
    let mut blocks: Vec<TimelineBlock> = Vec::with_capacity(events.len().min(64));
    let mut report_idx: Option<usize> = None;
    let mut group_idx: Option<usize> = None;
    let mut turn: Option<Turn> = None;
    let mut answering = false;
    let mut first_batch = true;
    let mut active_turn_work_idx: Option<usize> = None;

    let pairs = subagent_pairs(events);
    for (index, event) in events.iter().enumerate() {
        let kind = event.kind.as_str();
        if kind == "form_resolved" {
            continue;
        }

        let is_pending = event
            .payload
            .get("pending")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_cancelled = event
            .payload
            .get("cancelled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if kind == "user_message" && (is_pending || is_cancelled) {
            group_idx = None;
            blocks.push(TimelineBlock::Event {
                event: event.clone(),
                is_final: false,
            });
            continue;
        }

        if turn.is_none() || kind == "user_message" {
            finish_turn(&mut blocks, active_turn_work_idx, turn.take());
            if let Some(idx) = report_idx.take() {
                if let Some(TimelineBlock::Event { is_final, .. }) = blocks.get_mut(idx) {
                    *is_final = true;
                }
            }
            turn = Some(Turn { start: event.created_at.clone(), end: event.created_at.clone(), live: false });
            answering = false;
            group_idx = None;
            first_batch = true;
            active_turn_work_idx = None;
            if kind == "user_message"
                && event
                    .payload
                    .get("source")
                    .and_then(|v| v.as_str())
                    == Some("subagent")
            {
                continue;
            }
        }

        let is_work = matches!(
            kind,
            "thinking_delta"
                | "plan"
                | "form_request"
                | "tool_call"
                | "tool_update"
                | "subagent_spawned"
        );
        let status_stopped =
            event.payload.get("status").and_then(|v| v.as_str()) == Some("stopped");

        if is_work || kind == "error" || status_stopped {
            report_idx = None;
        }
        // Agents also write progress messages. Further work resumes the clock.
        if is_work {
            answering = false;
        }
        // A completed run has one standalone result, even with work expanded.
        if kind == "subagent_spawned" && pairs.contains_key(&index) {
            continue;
        }

        let is_text = matches!(kind, "assistant_delta" | "assistant_message");
        if let Some(turn) = turn.as_mut().filter(|_| !answering) {
            let began = event.payload.get("_streamStartedAt").and_then(Value::as_str).filter(|_| is_text);
            turn.end = began.unwrap_or(&event.created_at).to_string();
            answering = is_text;
        }
        if kind == "status_change" && !status_stopped {
            continue;
        }

        if is_work {
            if let Some(g_idx) = group_idx {
                let trailing: Vec<TimelineBlock> = blocks.drain((g_idx + 1)..).collect();
                if let Some(TimelineBlock::Work { items, .. }) = blocks.get_mut(g_idx) {
                    for prog in trailing {
                        if let TimelineBlock::Event { event: pe, .. } = prog {
                            items.push(WorkItem::Event(pe));
                        }
                    }
                    if kind == "subagent_spawned" {
                        items.push(WorkItem::Event(event.clone()));
                    } else if let Some(WorkItem::Batch(batch)) = items.last_mut() {
                        batch.push(event.clone());
                    } else {
                        items.push(WorkItem::Batch(vec![event.clone()]));
                    }
                }
            } else {
                let mut prefix: Vec<WorkItem> = Vec::new();
                while let Some(TimelineBlock::Event { event: last_ev, .. }) = blocks.last() {
                    if !matches!(
                        last_ev.kind.as_str(),
                        "assistant_delta" | "assistant_message"
                    ) {
                        break;
                    }
                    if let Some(TimelineBlock::Event { event: popped, .. }) = blocks.pop() {
                        prefix.insert(0, WorkItem::Event(popped));
                    }
                }
                prefix.push(if kind == "subagent_spawned" {
                    WorkItem::Event(event.clone())
                } else {
                    WorkItem::Batch(vec![event.clone()])
                });
                let new_idx = blocks.len();
                group_idx = Some(new_idx);
                if first_batch {
                    active_turn_work_idx = Some(new_idx);
                }
                blocks.push(TimelineBlock::Work {
                    id: event.id.clone(),
                    items: prefix,
                    active: false,
                    timing: None,
                });
                first_batch = false;
            }
        } else {
            if !is_text {
                group_idx = None;
            }
            let new_idx = blocks.len();
            if is_text {
                // Older native replies omitted stopReason. Further work or an
                // interruption still clears this candidate before the turn ends.
                let reason = event.payload.get("stopReason").and_then(Value::as_str);
                report_idx = (kind == "assistant_message" && matches!(reason, None | Some("end_turn")))
                    .then_some(new_idx);
            }
            let event = match pairs.get(&index) {
                Some(&start) => subagent_result(&events[start], event),
                None => event.clone(),
            };
            blocks.push(TimelineBlock::Event { event, is_final: false });
        }
    }

    if !running {
        if let Some(idx) = report_idx {
            if let Some(TimelineBlock::Event { is_final, .. }) = blocks.get_mut(idx) {
                *is_final = true;
            }
        }
    }

    if let Some(turn) = &mut turn {
        turn.live = running && !answering;
    }
    finish_turn(&mut blocks, active_turn_work_idx, turn);

    if let Some(first) = active_turn_work_idx.filter(|_| running) {
        for block in &mut blocks[first..] {
            if let TimelineBlock::Work { active, .. } = block {
                *active = true;
            }
        }
    }

    blocks
}

/// Port of `apps/web/src/lib/editPaths.ts`.
pub fn edit_paths(payload: &HashMap<String, Value>) -> Vec<String> {
    fn add_str(paths: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
        let s = raw.trim();
        if !s.is_empty() && seen.insert(s.to_string()) {
            paths.push(s.to_string());
        }
    }
    fn add_val(paths: &mut Vec<String>, seen: &mut HashSet<String>, val: Option<&Value>) {
        if let Some(s) = val.and_then(|v| v.as_str()) {
            add_str(paths, seen, s);
        }
    }

    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    // 1. Standard ACP ToolCallContent::Diff
    if let Some(content) = payload.get("content").and_then(|v| v.as_array()) {
        for item in content {
            if item.get("type").and_then(|v| v.as_str()) == Some("diff") {
                add_val(&mut paths, &mut seen, item.get("path"));
            }
        }
    }

    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_mutating_kind = matches!(kind.as_str(), "edit" | "delete" | "move");

    // 2. Standard ACP ToolCallLocation[] for mutating ToolCallKind
    if paths.is_empty() && is_mutating_kind {
        if let Some(locs) = payload.get("locations").and_then(|v| v.as_array()) {
            for loc in locs {
                add_val(&mut paths, &mut seen, loc.get("path"));
            }
        }
    }

    // 3. Fallback
    if paths.is_empty() && (kind.is_empty() || kind == "other" || is_mutating_kind) {
        let input = payload.get("rawInput");
        let patch = input
            .and_then(|v| v.as_str())
            .or_else(|| input.and_then(|v| v.get("patch")).and_then(|v| v.as_str()))
            .or_else(|| input.and_then(|v| v.get("input")).and_then(|v| v.as_str()))
            .or_else(|| payload.get("patch").and_then(|v| v.as_str()));
        if let Some(patch_str) = patch {
            for line in patch_str.lines() {
                for prefix in [
                    "*** Update File: ",
                    "*** Add File: ",
                    "*** Delete File: ",
                ] {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        add_str(&mut paths, &mut seen, rest);
                    }
                }
            }
        }

        let combined_name = [
            payload.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            payload.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            payload
                .get("toolName")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        ]
        .join(" ")
        .to_ascii_lowercase();
        let is_mutating = is_mutating_kind
            || [
                "edit",
                "write",
                "patch",
                "create_file",
                "replace",
                "update_file",
            ]
            .iter()
            .any(|k| combined_name.contains(k));
        if paths.is_empty() && is_mutating {
            if let Some(locs) = payload.get("locations").and_then(|v| v.as_array()) {
                for loc in locs {
                    add_val(&mut paths, &mut seen, loc.get("path"));
                }
            }
            if paths.is_empty() {
                if let Some(changes) = input
                    .and_then(|v| v.get("changes"))
                    .and_then(|v| v.as_object())
                {
                    for key in changes.keys() {
                        add_str(&mut paths, &mut seen, key);
                    }
                }
            }
            if paths.is_empty() {
                add_val(
                    &mut paths,
                    &mut seen,
                    input
                        .and_then(|v| {
                            v.get("Path")
                                .or_else(|| v.get("path"))
                                .or_else(|| v.get("file_path"))
                                .or_else(|| v.get("filePath"))
                        })
                        .or_else(|| payload.get("path")),
                );
            }
        }
    }

    paths
}

fn shorten_path(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    if let Some(idx) = norm.to_ascii_lowercase().find("/projects/") {
        return norm[idx + 10..].to_string();
    }
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 3 {
        return parts[parts.len() - 3..].join("/");
    }
    norm
}

fn unwrap_console_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(nl) = rest.find('\n') {
            let lang = rest[..nl].trim();
            if matches!(
                lang,
                "" | "console" | "sh" | "bash" | "shell" | "text" | "output"
            ) {
                let body = &rest[nl + 1..];
                if let Some(inner) = body.strip_suffix("```") {
                    return inner.trim_end_matches(['\r', '\n']).to_string();
                }
            }
        }
    }
    raw.to_string()
}

fn format_tool_call_content(content: &[Value]) -> String {
    let mut parts = Vec::new();
    for item in content {
        let Some(obj) = item.as_object() else {
            continue;
        };
        match obj.get("type").and_then(|v| v.as_str()) {
            Some("content") => {
                if let Some(block) = obj.get("content").and_then(|v| v.as_object()) {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        parts.push(unwrap_console_fence(t));
                    } else if block.get("type").and_then(|v| v.as_str()) == Some("resource_link") {
                        if let Some(u) = block
                            .get("name")
                            .or_else(|| block.get("uri"))
                            .and_then(|v| v.as_str())
                        {
                            parts.push(u.to_string());
                        }
                    } else if block.get("type").and_then(|v| v.as_str()) == Some("resource") {
                        if let Some(res) = block.get("resource").and_then(|v| v.as_object()) {
                            if let Some(t) = res
                                .get("text")
                                .or_else(|| res.get("uri"))
                                .and_then(|v| v.as_str())
                            {
                                parts.push(t.to_string());
                            }
                        }
                    }
                }
            }
            Some("text") => {
                if let Some(t) = obj.get("text").and_then(|v| v.as_str()) {
                    parts.push(unwrap_console_fence(t));
                }
            }
            Some("diff") => {
                if let Some(path) = obj.get("path").and_then(|v| v.as_str()) {
                    let header = format!("--- {path}");
                    let new_text = obj.get("newText").and_then(|v| v.as_str()).unwrap_or("");
                    if new_text.is_empty() {
                        parts.push(header);
                    } else {
                        parts.push(format!("{header}\n{new_text}"));
                    }
                }
            }
            Some("terminal") => {
                if let Some(tid) = obj.get("terminalId").and_then(|v| v.as_str()) {
                    parts.push(format!("[terminal {tid}]"));
                }
            }
            _ => {}
        }
    }
    parts.join("\n").trim().to_string()
}

/// Port of `extractToolMeta` in `apps/web/src/components/TimelineView.tsx`.
pub fn extract_tool_meta(payload: &HashMap<String, Value>, details: bool) -> ToolMeta {
    let raw_name = payload
        .get("title")
        .or_else(|| payload.get("name"))
        .or_else(|| payload.get("toolName"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("執行工具")
        .to_string();
    let acp_kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let fallback_kind = payload
        .get("toolName")
        .or_else(|| payload.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(&raw_name)
        .to_ascii_lowercase();
    let input = payload.get("rawInput").and_then(|v| v.as_object());
    let cmd = input
        .and_then(|m| m.get("CommandLine").or_else(|| m.get("command")))
        .or_else(|| payload.get("command"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let first_location = payload
        .get("locations")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find_map(|l| l.get("path").and_then(|v| v.as_str()))
        });
    let file_path = first_location
        .or_else(|| {
            input.and_then(|m| {
                m.get("Path")
                    .or_else(|| m.get("path"))
                    .or_else(|| m.get("file_path"))
                    .and_then(|v| v.as_str())
            })
        })
        .unwrap_or("");

    let paths = edit_paths(payload);
    let category = match acp_kind.as_str() {
        "edit" | "delete" | "move" => ToolCategory::Edit,
        "execute" => ToolCategory::Command,
        "read" => ToolCategory::Read,
        "search" => ToolCategory::Search,
        _ if !paths.is_empty() => ToolCategory::Edit,
        "" | "other" => {
            if !cmd.is_empty()
                || ["run_command", "bash", "shell", "terminal", "exec", "command"]
                    .iter()
                    .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Command
            } else if [
                "edit",
                "write",
                "patch",
                "create_file",
                "replace",
                "update_file",
            ]
            .iter()
            .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Edit
            } else if ["read", "view", "open", "cat"]
                .iter()
                .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Read
            } else if ["search", "grep", "find", "glob", "list"]
                .iter()
                .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Search
            } else {
                ToolCategory::Other
            }
        }
        _ => ToolCategory::Other,
    };

    let label = if category == ToolCategory::Command && !cmd.is_empty() {
        cmd.split_whitespace().collect::<Vec<_>>().join(" ")
    } else if category == ToolCategory::Read && !file_path.is_empty() {
        format!("讀取 {}", shorten_path(file_path))
    } else if category == ToolCategory::Edit && !file_path.is_empty() {
        shorten_path(file_path)
    } else if let Some(skill) = input
        .and_then(|m| m.get("skill"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| {
            !s.is_empty()
                && !raw_name
                    .to_ascii_lowercase()
                    .contains(&s.to_ascii_lowercase())
        })
    {
        format!("{raw_name}: {skill}")
    } else {
        raw_name
    };

    let acp_content = payload
        .get("content")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty());
    let raw_output = payload
        .get("terminalOutput")
        .filter(|v| !v.is_null() && v.as_str() != Some(""))
        .or_else(|| acp_content.map(|_| payload.get("content").unwrap()))
        .or_else(|| payload.get("rawOutput").filter(|v| !v.is_null()))
        .or_else(|| payload.get("result").filter(|v| !v.is_null()))
        .or_else(|| payload.get("output").filter(|v| !v.is_null()));
    let has_input = input.is_some_and(|m| !m.is_empty());
    let has_details = !cmd.is_empty() || raw_output.is_some() || has_input;

    let mut output_text = String::new();
    if details {
        if let Some(ro) = raw_output {
            if let Some(s) = ro.as_str() {
                output_text = unwrap_console_fence(s);
            } else if let Some(arr) = ro.as_array() {
                let formatted = format_tool_call_content(arr);
                output_text = if formatted.is_empty() {
                    serde_json::to_string_pretty(ro).unwrap_or_default()
                } else {
                    formatted
                };
            } else {
                output_text = serde_json::to_string_pretty(ro).unwrap_or_default();
            }
        }
    }
    let input_text = if details && cmd.is_empty() && has_input {
        serde_json::to_string_pretty(payload.get("rawInput").unwrap()).unwrap_or_default()
    } else {
        String::new()
    };

    ToolMeta {
        category,
        paths,
        label,
        cmd,
        output_text,
        input_text,
        has_details,
        failed: payload.get("status").and_then(|v| v.as_str()) == Some("failed"),
    }
}

/// Port of `summarizeWorkGroup` in `apps/web/src/components/TimelineView.tsx`.
pub fn summarize_work_group(events: &[ThreadEvent]) -> String {
    let mut edited_files = HashSet::new();
    let mut command_count = 0usize;
    let mut other_count = 0usize;
    let mut asked = false;
    for e in events {
        if e.kind == "thinking_delta" || e.kind == "plan" {
            continue;
        }
        if e.kind == "form_request" {
            asked = true;
            continue;
        }
        let meta = extract_tool_meta(&e.payload, false);
        match meta.category {
            ToolCategory::Edit => {
                if meta.paths.is_empty() {
                    edited_files.insert(meta.label);
                } else {
                    for p in meta.paths {
                        edited_files.insert(p);
                    }
                }
            }
            ToolCategory::Command => command_count += 1,
            _ => other_count += 1,
        }
    }
    let mut parts = Vec::new();
    if asked {
        parts.push("已詢問問題".to_string());
    }
    if !edited_files.is_empty() {
        parts.push(format!("變更 {} 個檔案", edited_files.len()));
    }
    if command_count > 0 {
        parts.push(format!("執行 {command_count} 個指令"));
    }
    if other_count > 0 {
        let prefix = if parts.is_empty() { "完成" } else { "並完成" };
        parts.push(format!("{prefix} {other_count} 項操作"));
    }
    if parts.is_empty() {
        if events.iter().any(|e| e.kind == "plan") {
            "工作計畫".to_string()
        } else {
            "思考與分析".to_string()
        }
    } else {
        parts.join("、")
    }
}

/// Port of `apps/web/src/lib/backgroundTasks.ts`.
pub fn background_tasks(events: &[ThreadEvent]) -> Vec<BackgroundTask> {
    let mut tasks = Vec::new();
    // AGY can resume speaking before its command returns. Only infer live
    // work in the latest turn, since merged updates lose their original order.
    let mut current_turn = true;
    let mut spoke_after = false;
    for ev in events.iter().rev() {
        if ev.kind == "user_message" {
            current_turn = false;
        }
        if current_turn && !spoke_after && matches!(ev.kind.as_str(), "assistant_delta" | "assistant_message") {
            spoke_after = !event_text_ref(ev).trim().is_empty();
        }
        if ev.kind != "tool_call" && ev.kind != "tool_update" {
            continue;
        }
        let input = ev.payload.get("rawInput").and_then(|v| v.as_object());
        let is_bg = input
            .and_then(|m| m.get("run_in_background"))
            .and_then(|v| v.as_bool())
            == Some(true)
            || input
                .and_then(|m| m.get("background"))
                .and_then(|v| v.as_bool())
                == Some(true)
            || ev.payload.get("background").and_then(|v| v.as_bool()) == Some(true)
            || ev.payload.get("kind").and_then(|v| v.as_str()) == Some("background_task");
        let live_agy = current_turn && spoke_after
            && ev.payload.get("kind").and_then(Value::as_str) == Some("execute")
            && input.is_some_and(|m| m.contains_key("WaitMsBeforeAsync") && m.contains_key("CommandLine"))
            && matches!(ev.payload.get("status").and_then(Value::as_str), Some("in_progress" | "running"));
        if !is_bg && !live_agy {
            continue;
        }
        let raw_status = ev
            .payload
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("in_progress")
            .to_ascii_lowercase();
        let label = input
            .and_then(|m| m.get("CommandLine").or_else(|| m.get("command")))
            .or_else(|| ev.payload.get("command"))
            .or_else(|| ev.payload.get("title"))
            .or_else(|| ev.payload.get("name"))
            .or_else(|| ev.payload.get("toolName"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("背景作業")
            .to_string();
        let raw_out = ev
            .payload
            .get("terminalOutput")
            .or_else(|| ev.payload.get("rawOutput"))
            .or_else(|| ev.payload.get("output"));
        let output = match raw_out {
            Some(Value::String(s)) => s.clone(),
            Some(v) if !v.is_null() => serde_json::to_string_pretty(v).unwrap_or_default(),
            _ => String::new(),
        };
        let status = match raw_status.as_str() {
            "completed" => "已完成",
            "failed" => "失敗",
            "cancelled" | "canceled" => "已取消",
            "stopped" => "已停止",
            "pending" => "等待中",
            _ => "執行中",
        };
        let active = matches!(raw_status.as_str(), "pending" | "running" | "in_progress");
        tasks.push(BackgroundTask {
            id: ev.id.clone(),
            created_at: ev.created_at.clone(),
            label,
            output,
            raw_status,
            status,
            active,
        });
    }
    tasks
}

fn collect_span_image_refs(spans: &[Span], out: &mut Vec<String>) {
    for span in spans {
        if let SpanKind::File(file) = &span.kind {
            if file.kind == RefKind::Image {
                out.push(file.path.clone());
            }
        }
    }
}

fn collect_block_image_refs(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Tight(s) | Block::Paragraph(s) | Block::Heading(_, s) => {
                collect_span_image_refs(s, out);
            }
            Block::Quote(inner) => collect_block_image_refs(inner, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_block_image_refs(item, out);
                }
            }
            Block::Table { head, rows } => {
                for c in head {
                    collect_span_image_refs(c, out);
                }
                for r in rows {
                    for c in r {
                        collect_span_image_refs(c, out);
                    }
                }
            }
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// Merged tool payload key: image path to the id of the event that named it.
const IMAGE_EVENTS: &str = "_imageEvents";

/// Images a tool call names. Port of `toolImagePaths` in `packages/shared/src/messageFiles.ts`.
fn tool_image_paths(payload: &HashMap<String, Value>) -> Vec<String> {
    fn inspect(key: &str, value: &Value, depth: usize, out: &mut Vec<String>) {
        match value {
            Value::String(raw) => {
                let key = key.to_ascii_lowercase().replace('_', "");
                if !matches!(key.as_str(), "path" | "filepath" | "imagepath" | "outputpath" | "uri") {
                    return;
                }
                if let Some(file) = parse_file_ref(raw, "").filter(|f| f.kind == RefKind::Image) {
                    if !out.contains(&file.path) {
                        out.push(file.path);
                    }
                }
            }
            Value::Object(map) if depth <= 5 => map.iter().for_each(|(k, v)| inspect(k, v, depth + 1, out)),
            Value::Array(items) if depth <= 5 => items.iter().for_each(|v| inspect("", v, depth + 1, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    // A fixed order keeps the gallery from reshuffling between updates.
    let mut keys: Vec<_> = payload.keys().filter(|key| *key != IMAGE_EVENTS).collect();
    keys.sort();
    for key in keys {
        inspect(key, &payload[key], 1, &mut out);
    }
    out
}

/// Pictures embedded in a tool result, as data URLs with their name if they have one.
fn embedded_images(value: &Value, depth: usize, out: &mut Vec<(String, Option<String>)>) {
    if depth > 6 {
        return;
    }
    match value {
        Value::Object(item) => {
            let text = |key: &str| item.get(key).and_then(|v| v.as_str());
            let mime = text("mimeType").or_else(|| text("media_type")).unwrap_or("");
            let url = match (text("dataUrl"), text("data")) {
                (Some(url), _) => Some(url.to_string()),
                (None, Some(data)) if mime.starts_with("image/") => Some(format!("data:{mime};base64,{data}")),
                _ => None,
            };
            if let Some(url) = url.filter(|url| url.starts_with("data:image/")) {
                if out.iter().all(|(seen, _)| *seen != url) {
                    out.push((url, text("name").map(String::from)));
                }
                return;
            }
            item.values().for_each(|child| embedded_images(child, depth + 1, out));
        }
        Value::Array(items) => items.iter().for_each(|child| embedded_images(child, depth + 1, out)),
        _ => {}
    }
}

fn tool_images(event: &ThreadEvent) -> Vec<TurnImage> {
    let paths = tool_image_paths(&event.payload);
    let mut embedded = Vec::new();
    for key in ["content", "rawOutput"] {
        if let Some(value) = event.payload.get(key) {
            embedded_images(value, 0, &mut embedded);
        }
    }
    let sources = event.payload.get(IMAGE_EVENTS);
    (0..paths.len().max(embedded.len()))
        .map(|i| {
            let (data_url, given) = embedded.get(i).cloned().map_or((None, None), |(url, name)| (Some(url), name));
            let named = i < paths.len();
            let path = paths.get(i).cloned().or(given).unwrap_or_else(|| {
                let kind = data_url.as_deref().and_then(|url| url["data:image/".len()..].split([';', '+', ',']).next());
                format!("image-{}.{}", i + 1, kind.unwrap_or("png"))
            });
            let source = sources.and_then(|s| s.get(&path)).and_then(|v| v.as_str()).unwrap_or(&event.id);
            TurnImage {
                thread_id: event.thread_id.clone(),
                event_id: Some(source.to_string()),
                name: image_name_of(&path),
                path,
                data_url,
                named,
            }
        })
        .collect()
}

fn image_name_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("image")
        .to_string()
}

/// Extract per-turn image galleries matching `apps/web/src/lib/conversationFiles.ts` (`turnImages`).
/// Key is the next user message's `event.id` (or `""` for the final turn).
pub fn turn_images(events: &[ThreadEvent]) -> HashMap<String, Vec<TurnImage>> {
    let mut groups: HashMap<String, Vec<TurnImage>> = HashMap::new();
    let mut current_order: Vec<String> = Vec::new();
    let mut current_map: HashMap<String, TurnImage> = HashMap::new();

    let flush = |before: String,
                 order: &mut Vec<String>,
                 map: &mut HashMap<String, TurnImage>,
                 groups: &mut HashMap<String, Vec<TurnImage>>| {
        if !order.is_empty() {
            let list: Vec<TurnImage> = order
                .drain(..)
                .filter_map(|k| map.remove(&k))
                .collect();
            if !list.is_empty() {
                groups.insert(before, list);
            }
        }
        map.clear();
    };

    let add_img = |img: TurnImage,
                   order: &mut Vec<String>,
                   map: &mut HashMap<String, TurnImage>| {
        let key = if img.data_url.is_some() && !img.named {
            img.data_url.clone().unwrap()
        } else {
            let mut p = img.path.replace('\\', "/");
            while let Some(rest) = p.strip_prefix("./") {
                p = rest.to_string();
            }
            p
        };
        if let Some(existing) = map.get(&key) {
            if existing.data_url.is_none() && img.data_url.is_some() {
                map.insert(key, img);
            }
        } else {
            order.push(key.clone());
            map.insert(key, img);
        }
    };

    for ev in events {
        if ev.kind == "user_message"
            && ev.payload.get("source").and_then(|v| v.as_str()) != Some("subagent")
        {
            flush(ev.id.clone(), &mut current_order, &mut current_map, &mut groups);
            // User-uploaded attachments render directly inside the user bubble.
            continue;
        }

        if ev.kind == "tool_call" || ev.kind == "tool_update" {
            for image in tool_images(ev) {
                add_img(image, &mut current_order, &mut current_map);
            }
        }

        if ev.kind == "assistant_message" {
            // Attachments
            if let Some(atts) = ev.payload.get("attachments").and_then(|v| v.as_array()) {
                for (i, att) in atts.iter().enumerate() {
                    let mime = att
                        .get("mimeType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if !mime.starts_with("image/") {
                        continue;
                    }
                    let data_url = att
                        .get("dataUrl")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.starts_with("data:image/"))
                        .map(|s| s.to_string());
                    let path = att
                        .get("path")
                        .or_else(|| att.get("name"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("image-{}.png", i + 1));
                    let name = att
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| image_name_of(&path));
                    add_img(
                        TurnImage {
                            thread_id: ev.thread_id.clone(),
                            event_id: Some(ev.id.clone()),
                            path,
                            name,
                            data_url,
                            named: false,
                        },
                        &mut current_order,
                        &mut current_map,
                    );
                }
            }
            // Image file refs in text
            let text = event_text(ev);
            if !text.is_empty() {
                let mut refs = Vec::new();
                if ev.kind == "assistant_message" {
                    let blocks = parse_markdown(&text);
                    collect_block_image_refs(&blocks, &mut refs);
                } else {
                    let blocks = parse_user_text(&text);
                    collect_block_image_refs(&blocks, &mut refs);
                    for (_, f) in find_bare_paths(&text) {
                        if f.kind == RefKind::Image {
                            refs.push(f.path);
                        }
                    }
                }
                for path in refs {
                    if let Some(parsed) = parse_file_ref(&path, "").or_else(|| parse_codespan_file_ref(&path)) {
                        if parsed.kind == RefKind::Image {
                            add_img(
                                TurnImage {
                                    thread_id: ev.thread_id.clone(),
                                    event_id: Some(ev.id.clone()),
                                    name: parsed.name,
                                    path: parsed.path,
                                    data_url: None,
                                    named: true,
                                },
                                &mut current_order,
                                &mut current_map,
                            );
                        }
                    }
                }
            }
        }
    }

    flush(String::new(), &mut current_order, &mut current_map, &mut groups);
    groups
}

/// Remove invisible chip padding/joiner characters inserted by `RichParagraph`.
pub fn strip_chip_padding(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{00A0}' | '\u{2009}' | '\u{2060}'))
        .collect()
}

/// Case-insensitive, non-overlapping substring search over a `RichParagraph` raw string.
/// Skips invisible chip padding (`\u{00A0}`, `\u{2009}`, `\u{2060}`) and maps matches back
/// to exact UTF-8 byte ranges in `raw`.
pub fn find_text_matches(raw: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let trimmed = query.trim();
    if trimmed.is_empty() || raw.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = trimmed.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle.is_empty() {
        return Vec::new();
    }

    // Build lowered char stream with each lowered char pointing to its source byte range in `raw`.
    let mut hay: Vec<(char, usize, usize)> = Vec::with_capacity(raw.len());
    for (byte_idx, ch) in raw.char_indices() {
        if matches!(ch, '\u{00A0}' | '\u{2009}' | '\u{2060}') {
            continue;
        }
        let end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            hay.push((lc, byte_idx, end));
        }
    }

    let n_len = needle.len();
    if hay.len() < n_len {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i + n_len <= hay.len() {
        let mut matched = true;
        for j in 0..n_len {
            if hay[i + j].0 != needle[j] {
                matched = false;
                break;
            }
        }
        if matched {
            let start = hay[i].1;
            let end = hay[i + n_len - 1].2;
            if start < end {
                out.push(start..end);
            }
            i += n_len;
        } else {
            i += 1;
        }
    }
    out
}

/// Join non-empty selected slices across paragraphs, bubbles, code blocks, and table cells.
/// Each item is `(raw_slice, separator_before_this_node)`.
pub fn join_selected_segments<'a>(segments: &[(&'a str, &'a str)]) -> String {
    let mut out = String::new();
    let mut first = true;
    for &(raw_slice, sep) in segments {
        let clean = strip_chip_padding(raw_slice);
        if clean.is_empty() {
            continue;
        }
        if !first {
            out.push_str(sep);
        }
        out.push_str(&clean);
        first = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(id: &str, kind: &str, payload: Value) -> ThreadEvent {
        ThreadEvent {
            seq: 0,
            id: id.into(),
            thread_id: "thr_test".into(),
            kind: kind.into(),
            payload: payload
                .as_object()
                .cloned()
                .map(|m| m.into_iter().collect())
                .unwrap_or_default(),
            created_at: "2026-12-29T13:55:00Z".into(),
        }
    }

    #[test]
    fn tools_stay_open_through_progress_and_final_stream() {
        let events = [
            ev("a", "tool_call", json!({"status":"completed"})),
            ev("b", "assistant_message", json!({})),
            ev("c", "tool_call", json!({})),
            ev("d", "assistant_delta", json!({})),
        ];
        for running in [true, false] {
            let blocks = build_timeline_blocks(&events, running);
            assert!(matches!(&blocks[0], TimelineBlock::Work { active, .. } if *active == running));
        }
    }

    #[test]
    fn the_clock_stops_when_the_answer_begins() {
        let at = |id: &str, kind: &str, second: u32| {
            let mut event = ev(id, kind, json!({}));
            event.created_at = format!("2026-12-29T13:55:{second:02}Z");
            event
        };
        let now = "2026-12-29T13:55:50Z".parse().unwrap();
        let time = |events: &[ThreadEvent], running| {
            let blocks = build_timeline_blocks(events, running);
            let turn = blocks.iter().find_map(|block| match block {
                TimelineBlock::Work { timing, .. } => timing.clone(),
                _ => None,
            });
            turn.map(|turn| (turn.live, turn.elapsed_ms(now) / 1000)).unwrap()
        };
        let mut events = vec![at("q", "user_message", 0), at("t", "tool_call", 5)];
        assert_eq!(time(&events, true), (true, 50));
        events.push(at("a", "assistant_delta", 38));
        assert_eq!(time(&events, true), (false, 38));
        // The saved answer is dated by its end.
        let mut saved = at("a", "assistant_message", 45);
        saved.payload.insert("_streamStartedAt".into(), json!("2026-12-29T13:55:38Z"));
        assert_eq!(time(&[events[0].clone(), events[1].clone(), saved], false), (false, 38));
        events.push(at("t2", "tool_call", 40));
        assert_eq!(time(&events, true), (true, 50));
        events.push(at("q2", "user_message", 48));
        assert_eq!(time(&events, true), (false, 40));
    }

    #[test]
    fn subagent_runs_keep_one_result_and_do_not_hide_followups() {
        let start = ev("s", "subagent_spawned", json!({"childThreadId":"c", "title":"check"}));
        let mut done = ev("d", "subagent_completed", json!({"childThreadId":"c", "outcome":"error"}));
        done.created_at = "2026-12-29T13:55:02Z".into();
        let blocks = build_timeline_blocks(&[
            ev("t", "tool_call", json!({})), start.clone(), done.clone(),
            ev("s2", "subagent_spawned", json!({"childThreadId":"c"})),
        ], true);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(&blocks[0], TimelineBlock::Work {items, ..} if items.len() == 1));
        let TimelineBlock::Event {event, ..} = &blocks[1] else { panic!("missing result") };
        assert_eq!(event.id, "d");
        assert_eq!(event.payload["title"], "check");
        assert_eq!(event.payload["outcome"], "error");
        assert_eq!(event.payload["durationMs"], 2000);
        assert!(matches!(&blocks[2], TimelineBlock::Work {items, ..}
            if matches!(&items[..], [WorkItem::Event(e)] if e.id == "s2")));
        assert_eq!(build_timeline_blocks(&[start, done.clone()], false).len(), 1);
        assert_eq!(build_timeline_blocks(&[done], false).len(), 1);
    }

    #[test]
    fn only_finished_legacy_answers_get_actions() {
        let reply = ev("a", "assistant_message", json!({"content":"old reply"}));
        let has_actions = |events: &[ThreadEvent], running| {
            build_timeline_blocks(events, running).iter().any(|block| {
                matches!(block, TimelineBlock::Event { is_final: true, .. })
            })
        };
        assert!(has_actions(std::slice::from_ref(&reply), false));
        assert!(!has_actions(std::slice::from_ref(&reply), true));
        assert!(has_actions(&[reply.clone(), ev("q", "user_message", json!({}))], true));
        for next in [
            ev("tool", "tool_call", json!({})),
            ev("err", "error", json!({})),
            ev("stop", "status_change", json!({"status":"stopped"})),
            ev("stream", "assistant_delta", json!({"text":"partial"})),
            ev("cancel", "assistant_message", json!({"stopReason":"cancelled"})),
        ] {
            assert!(!has_actions(&[reply.clone(), next], false));
        }
    }

    #[test]
    fn overlapping_stream_and_queued_delivery() {
        let chunk = ev("a", "assistant_delta", json!({"_streamKey":"a","_chunk":1,"text":"好"}));
        let snapshot = ev("a", "assistant_delta", json!({"_streamKey":"a","_chunk":2,"_snapshot":true,"text":"好好"}));
        let mut final_row = ev("a", "assistant_message", json!({"_streamKey":"a","content":"好好"}));
        final_row.seq = 3;
        let rows = replay_thread_events(vec![
            chunk.clone(), chunk, ev("q","user_message",json!({"pending":true})),
            snapshot.clone(), ev("t","tool_call",json!({})), final_row, snapshot,
            ev("d","status_change",json!({"messageId":"q","status":"delivered"})),
        ]);
        assert_eq!(rows.len(), 3);
        assert_eq!(event_text(&rows[0]), "好好");
        assert_eq!(rows[2].payload["pending"], false);
    }

    #[test]
    fn tool_images_join_the_turn_gallery() {
        let mut events = Vec::new();
        for event in [
            ev("t1", "tool_call", json!({ "toolCallId": "a", "title": "Read" })),
            ev("t2", "tool_update", json!({ "toolCallId": "a", "locations": [{ "path": "C:\\shots\\a.png" }] })),
            ev("t3", "tool_call", json!({ "toolCallId": "b", "content": [{ "type": "content", "content": { "type": "image", "mimeType": "image/png", "data": "AAAA" } }] })),
        ] {
            merge_thread_event(&mut events, event);
        }
        let groups = turn_images(&events);
        let images = &groups[""];
        assert_eq!(images.len(), 2);
        assert_eq!((images[0].path.as_str(), images[0].event_id.as_deref()), ("C:/shots/a.png", Some("t2")));
        assert_eq!(images[1].data_url.as_deref(), Some("data:image/png;base64,AAAA"));
    }

    #[test]
    fn merges_tool_update_and_approval_resolved() {
        let raw = vec![
            ev("e1", "tool_call", json!({ "toolCallId": "r2", "title": "Bash", "kind": "execute", "status": "in_progress", "rawInput": { "command": "npm run build" } })),
            ev("e2", "tool_update", json!({ "toolCallId": "r2", "status": "failed", "rawOutput": "TS2304" })),
            ev("e3", "approval_request", json!({ "requestId": "ap1", "title": "Run", "command": "rm -rf dist" })),
            ev("e4", "approval_resolved", json!({ "requestId": "ap1", "decision": "approve" })),
        ];
        let merged = replay_thread_events(raw);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].payload.get("status").and_then(|v| v.as_str()), Some("failed"));
        assert_eq!(merged[0].payload.get("rawOutput").and_then(|v| v.as_str()), Some("TS2304"));
        assert_eq!(merged[1].payload.get("resolved").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(merged[1].payload.get("decision").and_then(|v| v.as_str()), Some("approve"));
    }

    #[test]
    fn agy_command_is_background_only_while_running_after_a_reply() {
        let mut events = vec![ev("c", "tool_call", json!({
            "kind": "execute", "status": "in_progress",
            "rawInput": { "CommandLine": "test", "WaitMsBeforeAsync": 500 }
        }))];
        assert!(background_tasks(&events).is_empty());
        events.push(ev("a", "assistant_message", json!({"content": "started"})));
        assert_eq!(background_tasks(&events)[0].label, "test");
        events[0].payload.insert("status".into(), json!("completed"));
        assert!(background_tasks(&events).is_empty());
    }

    #[test]
    fn extracts_background_tasks_with_raw_and_localized_status() {
        let events = vec![
            ev("e1", "tool_call", json!({ "toolCallId": "r4", "kind": "execute", "status": "in_progress", "rawInput": { "command": "npm run dev", "run_in_background": true }, "rawOutput": "ready" })),
            ev("e2", "tool_call", json!({ "toolCallId": "r5", "kind": "execute", "status": "failed", "rawInput": { "command": "npm run e2e", "run_in_background": true }, "rawOutput": "1 failed" })),
        ];
        let tasks = background_tasks(&events);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].raw_status, "failed");
        assert_eq!(tasks[0].status, "失敗");
        assert!(!tasks[0].active);
        assert_eq!(tasks[1].raw_status, "in_progress");
        assert_eq!(tasks[1].status, "執行中");
        assert!(tasks[1].active);
    }

    #[test]
    fn finds_case_insensitive_matches_skipping_chip_padding() {
        let raw = "檔案 \u{00A0}\u{2060}TS\u{2060}\u{00A0}\u{2009}theme.ts 與 THEME.TS";
        let hits = find_text_matches(raw, "theme.ts");
        assert_eq!(hits.len(), 2);
        assert_eq!(&raw[hits[0].clone()], "theme.ts");
        assert_eq!(&raw[hits[1].clone()], "THEME.TS");

        let cjk = "這是一段測試文字，測試再一次";
        let cjk_hits = find_text_matches(cjk, "測試");
        assert_eq!(cjk_hits.len(), 2);
        assert_eq!(&cjk[cjk_hits[0].clone()], "測試");
        assert_eq!(&cjk[cjk_hits[1].clone()], "測試");
    }

    #[test]
    fn prepending_history_keeps_a_single_menu_and_live_queue() {
        let menu = ev("menu", "status_change", json!({"status":"commands"}));
        let mut current = vec![menu.clone(), ev("live","assistant_delta",json!({"text":"now"})),
            ev("waiting","user_message", json!({"pending":true}))];
        prepend_history(&mut current, vec![ev("old","user_message",json!({})), menu,
            ev("a","assistant_message",json!({"content":"earlier"}))]);
        assert_eq!(current.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["old","a","menu","live","waiting"]);
        assert_eq!(current.last().unwrap().payload["pending"], true);
    }

    #[test]
    fn joins_cross_block_selection_cleanly() {
        let joined = join_selected_segments(&[
            ("第一段 \u{00A0}\u{2060}code\u{2060}\u{00A0}", "\n\n"),
            ("欄位一", "\n\n"),
            ("欄位二", "\t"),
            ("下一行", "\n"),
        ]);
        assert_eq!(joined, "第一段 code\n\n欄位一\t欄位二\n下一行");
    }
}
