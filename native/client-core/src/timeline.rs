//! What a conversation shows: merged events, groups of work, edited files, images and background tasks.

mod events;
mod text;
mod tools;
mod tasks;
mod images;
#[cfg(test)]
mod tests;

pub use events::*;
pub use text::*;
pub use tools::*;
pub use tasks::*;
pub use images::*;

use crate::file_ref::{RefKind, find_bare_paths, parse_codespan_file_ref, parse_file_ref};
use crate::markdown::{Block, Span, SpanKind, parse_markdown, parse_user_text};
use crate::protocol::{ThreadBackgroundTask, ThreadEvent};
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
        /// The first work group of the turn. All groups of a turn open and close with it.
        turn_id: String,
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

fn is_work(kind: &str) -> bool {
    matches!(
        kind,
        "thinking_delta" | "plan" | "form_request" | "tool_call" | "tool_update" | "subagent_spawned"
    )
}

fn is_text(event: &ThreadEvent) -> bool {
    matches!(event.kind.as_str(), "assistant_delta" | "assistant_message")
}

/// Agents report that they summarize the conversation as if it were a tool.
fn is_compaction(event: &ThreadEvent) -> bool {
    matches!(event.kind.as_str(), "tool_call" | "tool_update")
        && (text_field(event, "title") == Some("Compact conversation")
            || event.payload.get("_meta").is_some_and(|meta| {
                meta.pointer("/jetbrains/air/contextCompaction").is_some_and(|v| !v.is_null())
            }))
}

/// Not yet read by the agent, or never sent to it.
fn is_unread_message(event: &ThreadEvent) -> bool {
    event.kind == "user_message" && (flag(event, "pending") || flag(event, "cancelled"))
}

/// Read by the agent in the middle of its work, and thus part of that work.
fn is_steer(event: &ThreadEvent) -> bool {
    event.kind == "user_message" && text_field(event, "mode") == Some("steer") && flag(event, WAITED)
}

/// Length of a text, where a Chinese character says about as much as two letters.
fn text_weight(event: &ThreadEvent) -> usize {
    event_text_ref(event).trim().chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// One uninterrupted piece of work, and the positions of its events.
struct TurnSpan {
    members: Vec<usize>,
    /// The agent said that it had finished. Whatever it does next, it began by itself.
    closed: bool,
}

fn split_turns(events: &[ThreadEvent]) -> Vec<TurnSpan> {
    let mut turns: Vec<TurnSpan> = Vec::new();
    // An interruption ends the turn as well, but its last output can still arrive.
    let mut interrupted = false;
    for (index, event) in events.iter().enumerate() {
        let closed = turns.last().is_some_and(|turn| turn.closed);
        let starts = if event.kind == "user_message" {
            !is_unread_message(event) && !(is_steer(event) && !closed && !interrupted)
        } else {
            is_status(event, "turn_started")
                || closed
                    && !is_compaction(event)
                    && (is_work(&event.kind) || is_text(event) && !event_text_ref(event).trim().is_empty())
        };
        if starts || turns.is_empty() {
            turns.push(TurnSpan { members: Vec::new(), closed: false });
            interrupted = false;
        }
        let Some(turn) = turns.last_mut() else { continue };
        turn.members.push(index);
        turn.closed |= is_status(event, "turn_ended")
            || event.kind == "assistant_message" && text_field(event, "stopReason") == Some("end_turn");
        interrupted |= event.kind == "error" || is_status(event, "stopped");
    }
    turns
}

/// Answers that stay on screen although the agent worked on after them.
/// `texts` and `work` are positions in `members`.
fn retained_answers(
    events: &[ThreadEvent],
    members: &[usize],
    texts: &[usize],
    work: &[usize],
    finished: bool,
) -> HashSet<usize> {
    const ANSWER: usize = 120;
    const LONG_ANSWER: usize = 400;
    const SIGN_OFF: usize = 260;

    let mut kept = HashSet::new();
    for (at, &text) in texts.iter().enumerate() {
        let event = &events[members[text]];
        if event.kind != "assistant_message" {
            continue;
        }
        match text_field(event, "phase") {
            Some("final_answer") => {
                kept.insert(text);
                continue;
            }
            Some("commentary") => continue,
            _ => {}
        }
        // What the user had read when they sent the next message.
        let before_steer = members[text + 1..]
            .iter()
            .map(|&i| &events[i])
            .find(|e| is_work(&e.kind) || is_text(e) || e.kind == "user_message")
            .is_some_and(is_steer);
        if before_steer && text_weight(event) >= ANSWER {
            kept.insert(text);
        }
        // A full answer, one last tool, and then only a short closing line.
        if finished && at + 2 == texts.len() {
            let last = texts[at + 1];
            let tools = work
                .iter()
                .filter(|&&w| w > text && events[members[w]].kind != "thinking_delta")
                .count();
            let (answer, closing) = (text_weight(event), text_weight(&events[members[last]]));
            if tools <= 1 && work.iter().all(|&w| w < last)
                && answer >= LONG_ANSWER && closing <= SIGN_OFF && answer * 2 >= closing * 3
            {
                kept.insert(text);
            }
        }
    }
    kept
}

/// How long the turn worked, and whether an answer has begun since its last work.
fn turn_clock(events: &[ThreadEvent], members: &[usize]) -> Option<(Turn, bool)> {
    let mut clock: Option<Turn> = None;
    let mut answering = false;
    for event in members.iter().map(|&i| &events[i]) {
        let counts = !is_unread_message(event)
            && !(is_compaction(event) && (answering || clock.is_none()))
            && (event.kind != "status_change" || is_status(event, "stopped") || is_status(event, "turn_started"))
            && event.kind != "form_resolved";
        if !counts {
            continue;
        }
        let turn = clock.get_or_insert_with(|| Turn {
            start: event.created_at.clone(),
            end: event.created_at.clone(),
            live: false,
        });
        // Agents also write progress messages. Further work resumes the clock.
        if is_work(&event.kind) || event.kind == "user_message" {
            answering = false;
        }
        if !answering {
            let began = text_field(event, "_streamStartedAt").filter(|_| is_text(event));
            turn.end = began.unwrap_or(&event.created_at).to_string();
            answering = is_text(event);
        }
    }
    clock.map(|turn| (turn, answering))
}

/// Groups events the way they are read: every turn folds its work under one row,
/// while its messages, answers and cards stay in place.
pub fn build_timeline_blocks(events: &[ThreadEvent], running: bool) -> Vec<TimelineBlock> {
    let mut blocks = Vec::with_capacity(events.len().min(64));
    let pairs = subagent_pairs(events);
    let turns = split_turns(events);
    for (at, turn) in turns.iter().enumerate() {
        let working = running && at + 1 == turns.len() && !turn.closed;
        push_turn(&mut blocks, events, &turn.members, &pairs, working);
    }
    blocks
}

fn push_turn(
    blocks: &mut Vec<TimelineBlock>,
    events: &[ThreadEvent],
    members: &[usize],
    pairs: &HashMap<usize, usize>,
    working: bool,
) {
    let positions = |wanted: &dyn Fn(usize, &ThreadEvent) -> bool| -> Vec<usize> {
        (0..members.len()).filter(|&at| wanted(members[at], &events[members[at]])).collect()
    };
    // A completed subagent run has one standalone result, even with work expanded.
    let has_result = |index: usize, event: &ThreadEvent| {
        event.kind == "subagent_spawned" && pairs.contains_key(&index)
    };
    let work = positions(&|i, e| is_work(&e.kind) && !is_compaction(e) && !has_result(i, e));
    let texts = positions(&|_, e| is_text(e));
    let last_work = work.last().copied();
    let kept = retained_answers(events, members, &texts, &work, !working);

    // Older native replies omitted stopReason. Further work or an interruption
    // still means that the last text is not the answer.
    let answer = texts.last().copied().filter(|&text| {
        let event = &events[members[text]];
        !working
            && event.kind == "assistant_message"
            && matches!(text_field(event, "stopReason"), None | Some("end_turn"))
            && !members[text + 1..].iter().map(|&i| &events[i]).any(|e| {
                is_work(&e.kind) && !is_compaction(e) || e.kind == "error" || is_status(e, "stopped")
            })
    });

    let clock = turn_clock(events, members).map(|(mut turn, answering)| {
        turn.live = working && !answering;
        turn
    });
    let mut turn_id: Option<String> = None;
    let mut group: Option<usize> = None;
    for (at, &index) in members.iter().enumerate() {
        let event = &events[index];
        let hidden = has_result(index, event)
            || event.kind == "form_resolved"
            || event.kind == "status_change" && !is_status(event, "stopped") && !is_status(event, "turn_started")
            || event.kind == "user_message" && text_field(event, "source") == Some("subagent") && !is_unread_message(event);
        if hidden {
            continue;
        }
        let folded = work.binary_search(&at).is_ok()
            || is_text(event) && last_work.is_some_and(|last| at < last) && !kept.contains(&at);
        if folded {
            let slot = *group.get_or_insert_with(|| {
                let first = turn_id.is_none();
                blocks.push(TimelineBlock::Work {
                    id: event.id.clone(),
                    turn_id: turn_id.get_or_insert_with(|| event.id.clone()).clone(),
                    items: Vec::new(),
                    active: working,
                    timing: clock.clone().filter(|_| first),
                });
                blocks.len() - 1
            });
            if let TimelineBlock::Work { items, .. } = &mut blocks[slot] {
                if is_text(event) || event.kind == "subagent_spawned" {
                    items.push(WorkItem::Event(event.clone()));
                } else if let Some(WorkItem::Batch(batch)) = items.last_mut() {
                    batch.push(event.clone());
                } else {
                    items.push(WorkItem::Batch(vec![event.clone()]));
                }
            }
            continue;
        }
        group = None;
        let event = if let Some(notice) = compaction_notice(event) {
            notice
        } else {
            match pairs.get(&index) {
                Some(&start) => subagent_result(&events[start], event),
                None => event.clone(),
            }
        };
        blocks.push(TimelineBlock::Event { event, is_final: answer == Some(at) || kept.contains(&at) });
    }
}

/// What to show while an agent summarizes the conversation, and once it has.
pub fn compaction_notice(event: &ThreadEvent) -> Option<ThreadEvent> {
    if !is_compaction(event) {
        return None;
    }
    let fact = |key: &str| event.payload.get("_meta")?.pointer("/jetbrains/air/contextCompaction")?.get(key).cloned();
    let (before, after) = (fact("preTokens"), fact("postTokens"));
    let status = text_field(event, "status");
    // The sizes come last, and saved history can lack the status that came before them.
    let running = before.is_none() && matches!(status, Some("pending" | "in_progress" | "running"));
    let mut notice = event.clone();
    notice.kind = "context_compacted".into();
    notice.payload = HashMap::from([
        ("running".to_string(), Value::Bool(running)),
        ("failed".to_string(), Value::Bool(status == Some("failed"))),
    ]);
    notice.payload.extend(before.map(|size| ("beforeTokens".to_string(), size)));
    notice.payload.extend(after.map(|size| ("afterTokens".to_string(), size)));
    Some(notice)
}

/// Why the agent began to work without a message from the user.
pub fn turn_cause_label(payload: &HashMap<String, Value>) -> String {
    let field = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let base = match (field("cause"), field("state")) {
        ("goal", _) => "繼續處理目標",
        ("task", "failed") => "背景工作失敗",
        ("task", "stopped") => "背景工作已停止",
        ("task", "running") => "背景工作有新進度",
        ("task", _) => "背景工作完成",
        _ => "自動繼續",
    };
    match field("detail") {
        "" => base.to_string(),
        detail => format!("{base} · {}", clean_single_line(detail)),
    }
}

