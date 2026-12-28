//! Faithfully mirrors `apps/web/src/lib/timelineBlocks.ts` in native Rust.
//! Groups raw `ThreadEvent`s into structured display blocks (user bubbles,
//! collapsible work disclosures, subagent cards, assistant markdown reports,
//! approval/error/notice cards) with zero unnecessary cloning.

use crate::protocol::ThreadEvent;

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
    },
}

/// Extract text content from a thread event payload (`content` or `text`).
pub fn event_text(event: &ThreadEvent) -> String {
    if let Some(s) = event.payload.get("content").and_then(|v| v.as_str()) {
        return s.to_string();
    }
    if let Some(s) = event.payload.get("text").and_then(|v| v.as_str()) {
        return s.to_string();
    }
    String::new()
}

pub fn build_timeline_blocks(events: &[ThreadEvent], running: bool) -> Vec<TimelineBlock> {
    let mut blocks: Vec<TimelineBlock> = Vec::with_capacity(events.len().min(64));
    let mut report_idx: Option<usize> = None;
    let mut group_idx: Option<usize> = None;
    let mut has_turn = false;
    let mut output_started = false;
    let mut last_work_group_idx: Option<usize> = None;

    for event in events {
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

        if !has_turn || kind == "user_message" {
            if let Some(idx) = report_idx.take() {
                if let Some(TimelineBlock::Event { is_final, .. }) = blocks.get_mut(idx) {
                    *is_final = true;
                }
            }
            has_turn = true;
            group_idx = None;
            output_started = false;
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
        let status_stopped = event.payload.get("status").and_then(|v| v.as_str()) == Some("stopped");

        if is_work || kind == "error" || status_stopped {
            report_idx = None;
        }
        if is_work {
            output_started = false;
        }

        let is_text = matches!(kind, "assistant_delta" | "assistant_message");
        if is_text {
            output_started = true;
        }
        if kind == "status_change" && !status_stopped {
            continue;
        }

        if is_work {
            if let Some(g_idx) = group_idx {
                // Move any trailing progress events into this work group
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
                last_work_group_idx = Some(new_idx);
                blocks.push(TimelineBlock::Work {
                    id: event.id.clone(),
                    items: prefix,
                    active: false,
                });
            }
        } else {
            if !is_text {
                group_idx = None;
            }
            let new_idx = blocks.len();
            if is_text
                && kind == "assistant_message"
                && event
                    .payload
                    .get("stopReason")
                    .and_then(|v| v.as_str())
                    == Some("end_turn")
            {
                report_idx = Some(new_idx);
            } else if is_text {
                report_idx = None;
            }
            blocks.push(TimelineBlock::Event {
                event: event.clone(),
                is_final: false,
            });
        }
    }

    if !running {
        if let Some(idx) = report_idx {
            if let Some(TimelineBlock::Event { is_final, .. }) = blocks.get_mut(idx) {
                *is_final = true;
            }
        }
    }

    if running && !output_started {
        if let Some(idx) = last_work_group_idx {
            if let Some(TimelineBlock::Work { active, .. }) = blocks.get_mut(idx) {
                *active = true;
            }
        }
    }

    blocks
}

/// Merge an incoming streaming or persisted `ThreadEvent` into an existing event list.
/// Coalesces consecutive `assistant_delta` / `thinking_delta` events for high-frequency streaming
/// so rendering 1000+ deltas stays O(1) per frame!
pub fn merge_thread_event(events: &mut Vec<ThreadEvent>, incoming: ThreadEvent) {
    // Coalesce consecutive streaming deltas with seq == 0
    if incoming.seq == 0 && (incoming.kind == "assistant_delta" || incoming.kind == "thinking_delta") {
        if let Some(last) = events.last_mut() {
            if last.kind == incoming.kind && last.seq == 0 {
                let delta_text = event_text(&incoming);
                if !delta_text.is_empty() {
                    let key = if last.payload.contains_key("content") {
                        "content"
                    } else {
                        "text"
                    };
                    let mut combined = last
                        .payload
                        .get(key)
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    combined.push_str(&delta_text);
                    last.payload
                        .insert(key.to_string(), serde_json::Value::String(combined));
                    return;
                }
            }
        }
    }

    // When a final `assistant_message` arrives, drop ephemeral `assistant_delta` (seq == 0) right before it
    if incoming.kind == "assistant_message" {
        while events
            .last()
            .map(|e| e.kind == "assistant_delta" && e.seq == 0)
            .unwrap_or(false)
        {
            events.pop();
        }
    }

    // Deduplicate by event ID or positive seq
    if let Some(existing) = events
        .iter_mut()
        .rev()
        .take(32)
        .find(|e| e.id == incoming.id || (incoming.seq > 0 && e.seq == incoming.seq))
    {
        *existing = incoming;
        return;
    }

    events.push(incoming);
}
