//! What a conversation shows, worked out from its events: prompts, the agent's steps, and
//! notices. The same events always give the same rows with the same ids, whether they were read
//! from history or arrived one by one.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::{Value, json};
use tavcode_client_core::protocol::{Thread, ThreadEvent, ThreadStatus};
use tavcode_client_core::timeline::{clean_single_line, compaction_notice, event_text_ref, turn_cause_label};

use super::{media, tools};
use crate::model::{Message, parse_message};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub id: String,
    /// Changes when what the row shows does.
    pub stamp: u64,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    User(usize),
    Step(Step),
    Notice { at: usize, text: String },
    Compaction(usize),
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Step {
    parts: Vec<Part>,
    /// When it ended, in milliseconds.
    closed: Option<i64>,
    error: Option<usize>,
    stopped: bool,
    last: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Part {
    at: usize,
    /// The event that says how it ended, when that is one of its own.
    end: Option<usize>,
    /// When the next part began.
    next: Option<i64>,
}

pub(super) fn is_working(thread: &Thread) -> bool {
    matches!(thread.status, ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent)
}

pub(super) fn millis(iso: &str) -> i64 {
    tavcode_client_core::timeline::parse_ms(iso).unwrap_or(0)
}

fn field<'a>(event: &'a ThreadEvent, key: &str) -> &'a str {
    event.payload.get(key).and_then(Value::as_str).unwrap_or("")
}

fn is_set(event: &ThreadEvent, key: &str) -> bool {
    event.payload.get(key) == Some(&Value::Bool(true))
}

/// A message that waits for the agent. It is not part of the conversation yet.
pub(super) fn is_waiting(event: &ThreadEvent) -> bool {
    event.kind == "user_message" && is_set(event, "pending")
}

#[derive(Clone, Copy, PartialEq)]
enum Piece {
    User,
    Text,
    Reasoning,
    Tool,
    Compaction,
    Error,
    Stopped,
    Notice,
}

fn piece(event: &ThreadEvent) -> Option<Piece> {
    let shown = |piece| (!event_text_ref(event).trim().is_empty()).then_some(piece);
    match event.kind.as_str() {
        "user_message" if is_waiting(event) || field(event, "source") == "subagent" => None,
        "user_message" => Some(Piece::User),
        "assistant_delta" | "assistant_message" => shown(Piece::Text),
        "thinking_delta" => shown(Piece::Reasoning),
        "tool_call" | "tool_update" if compaction_notice(event).is_some() => Some(Piece::Compaction),
        "tool_call" | "tool_update" | "plan" | "form_request" | "subagent_spawned" => Some(Piece::Tool),
        "error" => Some(Piece::Error),
        "system_notice" => shown(Piece::Notice),
        "status_change" => match field(event, "status") {
            "stopped" => Some(Piece::Stopped),
            "turn_started" if !field(event, "cause").is_empty() => Some(Piece::Notice),
            _ => None,
        },
        _ => None,
    }
}

/// The last event of each form and subagent run, by the event that started it.
fn endings(events: &[ThreadEvent]) -> HashMap<usize, usize> {
    let mut open: HashMap<&str, usize> = HashMap::new();
    let mut ends = HashMap::new();
    for (at, event) in events.iter().enumerate() {
        let (starts, key) = match event.kind.as_str() {
            "form_request" => (true, field(event, "requestId")),
            "form_resolved" => (false, field(event, "requestId")),
            "subagent_spawned" => (true, field(event, "childThreadId")),
            "subagent_completed" => (false, field(event, "childThreadId")),
            _ => continue,
        };
        if starts {
            open.insert(key, at);
        } else if let Some(start) = open.remove(key) {
            ends.insert(start, at);
        }
    }
    ends
}

struct Builder<'a> {
    events: &'a [ThreadEvent],
    rows: Vec<Row>,
    step: Option<Step>,
}

impl Builder<'_> {
    fn close(&mut self, at: i64) {
        if let Some(mut step) = self.step.take() {
            step.closed = Some(at);
            self.push_step(step);
        }
    }

    fn push_step(&mut self, step: Step) {
        let Some(first) = step.parts.first().map(|part| part.at).or(step.error) else { return };
        self.push(self.events[first].id.clone(), Kind::Step(step));
    }

    fn push(&mut self, id: String, kind: Kind) {
        let stamp = stamp(&kind, self.events);
        self.rows.push(Row { id, stamp, kind });
    }

    fn add_part(&mut self, at: usize, end: Option<usize>) {
        let created = millis(&self.events[at].created_at);
        let step = self.step.get_or_insert_default();
        if let Some(part) = step.parts.last_mut() {
            part.next = Some(created);
        }
        step.parts.push(Part { at, end, next: None });
    }
}

/// `working`: the agent is still at the last turn.
pub(super) fn rows(events: &[ThreadEvent], working: bool) -> Vec<Row> {
    let ends = endings(events);
    let mut b = Builder { events, rows: Vec::new(), step: None };
    for (at, event) in events.iter().enumerate() {
        let Some(piece) = piece(event) else { continue };
        let created = millis(&event.created_at);
        match piece {
            Piece::User => {
                b.close(created);
                b.push(event.id.clone(), Kind::User(at));
                if is_set(event, "cancelled") {
                    b.push(format!("{}-unsent", event.id), Kind::Notice { at, text: "對話停止了，上一則訊息沒有送出".into() });
                }
            }
            Piece::Notice => {
                b.close(created);
                let text = if event.kind == "status_change" { turn_cause_label(&event.payload) } else { event_text_ref(event).to_owned() };
                b.push(event.id.clone(), Kind::Notice { at, text });
            }
            Piece::Compaction => {
                b.close(created);
                b.push(event.id.clone(), Kind::Compaction(at));
            }
            // The agent thinks and writes again once it has the results of its tools.
            Piece::Text | Piece::Reasoning => {
                let after_tool = b.step.as_ref().and_then(|step| step.parts.last()).is_some_and(|part| self::piece(&events[part.at]) == Some(Piece::Tool));
                if after_tool {
                    b.close(created);
                }
                b.add_part(at, None);
            }
            Piece::Tool => b.add_part(at, ends.get(&at).copied()),
            Piece::Error => {
                b.step.get_or_insert_default().error = Some(at);
                b.close(created);
            }
            Piece::Stopped => {
                if let Some(step) = &mut b.step {
                    step.stopped = true;
                }
                b.close(created);
            }
        }
    }
    if let Some(mut step) = b.step.take() {
        step.last = true;
        if !working {
            let ended = step.parts.iter().map(|part| millis(&events[part.end.unwrap_or(part.at)].created_at)).max();
            step.closed = Some(ended.unwrap_or(0));
        }
        b.push_step(step);
    }
    b.rows
}

/// Long text counts by its length and its ends, so that this stays cheap while a reply streams.
fn hash_value(value: &Value, hasher: &mut DefaultHasher) {
    match value {
        Value::String(s) => {
            s.len().hash(hasher);
            let bytes = s.as_bytes();
            bytes[..bytes.len().min(48)].hash(hasher);
            bytes[bytes.len().saturating_sub(48)..].hash(hasher);
        }
        Value::Array(items) => {
            items.len().hash(hasher);
            items.iter().for_each(|item| hash_value(item, hasher));
        }
        Value::Object(map) => map.iter().for_each(|(key, item)| {
            key.hash(hasher);
            hash_value(item, hasher);
        }),
        other => other.hash(hasher),
    }
}

fn hash_event(event: &ThreadEvent, hasher: &mut DefaultHasher) {
    event.id.hash(hasher);
    let mut keys: Vec<&String> = event.payload.keys().filter(|key| !key.starts_with("_chunk")).collect();
    keys.sort_unstable();
    for key in keys {
        key.hash(hasher);
        hash_value(&event.payload[key], hasher);
    }
}

fn stamp(kind: &Kind, events: &[ThreadEvent]) -> u64 {
    let mut hasher = DefaultHasher::new();
    match kind {
        Kind::User(at) | Kind::Compaction(at) | Kind::Notice { at, .. } => hash_event(&events[*at], &mut hasher),
        Kind::Step(step) => {
            (step.closed, step.error, step.stopped).hash(&mut hasher);
            for part in &step.parts {
                hash_event(&events[part.at], &mut hasher);
                part.next.is_some().hash(&mut hasher);
                part.end.is_some().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

impl Row {
    pub fn is_user(&self) -> bool {
        matches!(self.kind, Kind::User(_))
    }

    /// Where the part written by event `at` is among the texts, or among the thoughts, of this step.
    pub fn ordinal(&self, events: &[ThreadEvent], at: usize) -> Option<usize> {
        let Kind::Step(step) = &self.kind else { return None };
        let of = |part: &Part| piece(&events[part.at]);
        let index = step.parts.iter().position(|part| part.at == at)?;
        let kind = of(&step.parts[index]);
        Some(step.parts[..index].iter().filter(|part| of(part) == kind).count())
    }

    pub fn restamp(&mut self, events: &[ThreadEvent]) {
        self.stamp = stamp(&self.kind, events);
    }

    pub fn message(&self, events: &[ThreadEvent], thread: &Thread) -> Option<Message> {
        parse_message(&self.json(events, thread))
    }

    fn json(&self, events: &[ThreadEvent], thread: &Thread) -> Value {
        match &self.kind {
            Kind::User(at) => user(&events[*at]),
            Kind::Notice { text, .. } => json!({
                "type": "synthetic", "id": self.id, "description": text, "metadata": { "source": "tavcode" },
            }),
            Kind::Compaction(at) => compaction(&events[*at]),
            Kind::Step(step) => self.step(step, events, thread),
        }
    }

    fn step(&self, step: &Step, events: &[ThreadEvent], thread: &Thread) -> Value {
        let content: Vec<Value> = step.parts.iter().map(|part| part_json(part, step.closed, events)).collect();
        let created = step.parts.first().map(|part| part.at).or(step.error).map_or(0, |at| {
            let event = &events[at];
            let started = field(event, "_streamStartedAt");
            millis(if started.is_empty() { &event.created_at } else { started })
        });
        let mut value = json!({
            "type": "assistant",
            "id": self.id,
            "content": content,
            "model": { "id": thread.model, "providerID": thread.provider_instance_id, "variant": thread.thinking_level.as_str() },
            "agent": thread.runtime_mode.as_str(),
            "time": { "created": created, "completed": step.closed.map(|at| at.max(created)) },
        });
        if let Some(at) = step.error {
            value["error"] = json!({ "type": "agent", "message": event_text_ref(&events[at]) });
        } else if step.stopped {
            value["error"] = json!({ "type": "aborted", "message": "" });
        }
        if step.last && step.closed.is_some() && thread.context_used > 0 {
            value["tokens"] = json!({ "input": thread.context_used });
        }
        value
    }
}

fn part_json(part: &Part, closed: Option<i64>, events: &[ThreadEvent]) -> Value {
    let event = &events[part.at];
    let created = millis(&event.created_at);
    let end = part.end.map(|at| &events[at]);
    let over = closed.is_some();
    match event.kind.as_str() {
        "assistant_delta" | "assistant_message" => json!({ "type": "text", "text": event_text_ref(event) }),
        "thinking_delta" => {
            let started = field(event, "_streamStartedAt");
            let started = if started.is_empty() { created } else { millis(started) };
            let saved = (event.seq > 0).then_some(created);
            json!({
                "type": "reasoning", "text": event_text_ref(event),
                "time": { "created": started, "completed": saved.or(part.next).or(closed).map(|at| at.max(started)) },
            })
        }
        "plan" => tool(&event.id, "todowrite", "completed", created, json!({ "todos": todos(event) }), json!({})),
        "form_request" => question(event, end, created, over),
        "subagent_spawned" => subagent(event, end, created, over),
        _ => tools::part(&event.id, created, &event.payload, over),
    }
}

fn tool(id: &str, name: &str, status: &str, created: i64, input: Value, metadata: Value) -> Value {
    json!({
        "type": "tool", "id": id, "name": name,
        "state": { "status": status, "input": input, "metadata": metadata, "content": [] },
        "time": { "created": created, "ran": created },
    })
}

fn todos(event: &ThreadEvent) -> Vec<Value> {
    let entries = event.payload.get("entries").and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .map(|entry| json!({ "content": entry["content"], "status": entry["status"], "priority": entry["priority"] }))
        .collect()
}

fn question(event: &ThreadEvent, end: Option<&ThreadEvent>, created: i64, over: bool) -> Value {
    let fields = event.payload.get("fields").and_then(Value::as_array);
    let questions: Vec<Value> = fields
        .into_iter()
        .flatten()
        .map(|f| json!({ "question": f["title"].as_str().or_else(|| f["label"].as_str()).unwrap_or("") }))
        .collect();
    let dismissed = match end.map(|end| field(end, "status")) {
        Some("submitted") => false,
        Some(_) => true,
        None => over,
    };
    let status = if dismissed { "error" } else if end.is_some() { "completed" } else { "running" };
    let mut value = tool(&event.id, "question", status, created, json!({ "questions": questions }), json!({}));
    if dismissed {
        value["state"]["error"] = json!({ "message": "The user dismissed this question" });
    }
    value
}

fn subagent(event: &ThreadEvent, end: Option<&ThreadEvent>, created: i64, over: bool) -> Value {
    let failed = end.is_some_and(|end| field(end, "outcome") == "error");
    let status = if failed { "error" } else if end.is_some() || over { "completed" } else { "running" };
    let input = json!({ "description": field(event, "title"), "agent": field(event, "providerInstanceName") });
    let mut value = tool(&event.id, "subagent", status, created, input, json!({ "sessionID": field(event, "childThreadId") }));
    let summary = end.map(|end| clean_single_line(field(end, "summary"))).unwrap_or_default();
    if failed {
        value["state"]["error"] = json!({ "message": summary });
    }
    value
}

fn compaction(event: &ThreadEvent) -> Value {
    let notice = compaction_notice(event);
    let is = |key| notice.as_ref().is_some_and(|notice| is_set(notice, key));
    json!({
        "type": "compaction", "id": event.id, "summary": "",
        "status": if is("running") { "running" } else if is("failed") { "failed" } else { "completed" },
        "time": { "created": millis(&event.created_at) },
    })
}

fn user(event: &ThreadEvent) -> Value {
    json!({
        "type": "user", "id": event.id, "text": event_text_ref(event), "files": files(event),
        "time": { "created": millis(&event.created_at) },
    })
}

/// The attachments of a prompt. Their bytes are only read once they are drawn.
pub(super) fn files(event: &ThreadEvent) -> Vec<Value> {
    let list = event.payload.get("attachments").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(|file| {
            let (name, mime) = (file["name"].as_str().unwrap_or(""), file["mimeType"].as_str().unwrap_or(""));
            let uri = match (file["dataUrl"].as_str(), file["path"].as_str()) {
                (Some(url), _) => url.to_owned(),
                (None, Some(path)) => media::reference(&event.thread_id, &event.id, path),
                _ => return None,
            };
            Some(json!({ "type": "file", "name": name, "mime": mime, "uri": uri }))
        })
        .collect()
}
