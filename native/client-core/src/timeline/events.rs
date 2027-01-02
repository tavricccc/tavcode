use super::*;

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

pub(super) fn is_status(event: &ThreadEvent, status: &str) -> bool {
    event.kind == "status_change" && text_field(event, "status") == Some(status)
}

pub(super) fn text_field<'a>(event: &'a ThreadEvent, key: &str) -> Option<&'a str> {
    event.payload.get(key).and_then(Value::as_str)
}

pub(super) fn flag(event: &ThreadEvent, key: &str) -> bool {
    event.payload.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn is_command_menu(event: &ThreadEvent) -> bool {
    is_status(event, "commands")
}

/// Marks a message that was sent while the agent worked on an earlier one.
pub(super) const WAITED: &str = "_waited";

/// Merge an incoming streaming or persisted `ThreadEvent` into an existing event list.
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

    if incoming.kind == "queue_changed" {
        if let Some(id) = text_field(&incoming, "id")
            && let Some(item) = waiting.iter_mut().find(|e| e.id == id)
        {
            for key in ["content", "mode"] {
                if let Some(value) = incoming.payload.get(key) {
                    item.payload.insert(key.into(), value.clone());
                }
            }
        }
        if let Some(order) = incoming.payload.get("order").and_then(Value::as_array) {
            waiting.sort_by_key(|e| order.iter().position(|id| id.as_str() == Some(e.id.as_str())));
        }
        events.extend(waiting);
        return;
    }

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

    if is_status(&incoming, "background_task") {
        let task = incoming.payload.get("taskId");
        if let Some(old) = events
            .iter_mut()
            .rev()
            .find(|e| is_status(e, "background_task") && e.payload.get("taskId") == task)
        {
            old.seq = incoming.seq;
            old.payload.extend(incoming.payload);
        } else {
            // It must not split a reply that is still being written.
            let streaming = events
                .last()
                .is_some_and(|e| matches!(e.kind.as_str(), "assistant_delta" | "thinking_delta"));
            events.insert(events.len() - usize::from(streaming), incoming);
        }
    } else if incoming.kind == "form_resolved"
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
        let status = incoming.payload.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(idx) = waiting.iter().position(|w| w.id == target_id) {
            // The agent has the message, but still works on what came before it.
            if status == "sent" {
                waiting[idx].payload.insert("sent".into(), Value::Bool(true));
                events.extend(waiting);
                return;
            }
            let mut item = waiting.remove(idx);
            if status != "withdrawn" {
                item.payload.insert(WAITED.into(), Value::Bool(true));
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
