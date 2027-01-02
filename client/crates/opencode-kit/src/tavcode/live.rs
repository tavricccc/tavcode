//! One open conversation: its events so far, and what the interface must hear about each change.

use serde_json::{Value, json};
use tavcode_client_core::protocol::{Thread, ThreadEvent};
use tavcode_client_core::timeline::{event_text_ref, merge_thread_event, replay_thread_events};

use super::rows::{Row, files, is_waiting, is_working, millis, rows};
use super::{pending, session};
use crate::client::{DeltaKind, Incoming, StreamDelta};
use crate::model::Message;

pub(super) struct Live {
    thread: Thread,
    events: Vec<ThreadEvent>,
    rows: Vec<Row>,
}

/// A prompt that waits for the agent.
#[derive(Clone, PartialEq)]
struct Waiting {
    id: String,
    item: Value,
}

fn event(ty: &str, data: Value) -> Incoming {
    Incoming::Event { ty: ty.into(), data }
}

fn delivery(event: &ThreadEvent) -> &'static str {
    if event.payload.get("mode").and_then(Value::as_str) == Some("steer") { "steer" } else { "queue" }
}

fn inbox_item(event: &ThreadEvent) -> Value {
    json!({
        "type": "user",
        "payload": { "text": event_text_ref(event), "files": files(event) },
        "delivery": delivery(event),
    })
}

impl Live {
    pub fn new(thread: Thread, page: Vec<ThreadEvent>) -> Self {
        let events = replay_thread_events(page);
        let rows = rows(&events, is_working(&thread));
        Self { thread, events, rows }
    }

    pub fn last_seq(&self) -> i64 {
        self.events.iter().map(|event| event.seq).max().unwrap_or(0)
    }

    pub fn messages(&self) -> Vec<Message> {
        self.rows.iter().filter_map(|row| row.message(&self.events, &self.thread)).collect()
    }

    pub fn message(&self, id: &str) -> Option<Message> {
        self.rows.iter().find(|row| row.id == id)?.message(&self.events, &self.thread)
    }

    pub fn inbox(&self) -> Vec<Value> {
        self.waiting()
            .into_iter()
            .map(|waiting| {
                let mut item = waiting.item;
                item["id"] = json!(waiting.id);
                item
            })
            .collect()
    }

    pub fn requests(&self) -> Vec<(String, &'static str, Value)> {
        pending::open(&self.events)
    }

    fn waiting(&self) -> Vec<Waiting> {
        self.events.iter().filter(|e| is_waiting(e)).map(|e| Waiting { id: e.id.clone(), item: inbox_item(e) }).collect()
    }

    /// A newer read of the newest page, after events were missed.
    pub fn reload(&mut self, thread: Thread, page: Vec<ThreadEvent>) -> Vec<Incoming> {
        self.change(|live| {
            live.thread = thread;
            live.events = replay_thread_events(page);
        })
    }

    pub fn set_thread(&mut self, thread: Thread) -> Vec<Incoming> {
        let redraw = is_working(&self.thread) != is_working(&thread);
        if redraw {
            return self.change(|live| live.thread = thread);
        }
        self.thread = thread;
        Vec::new()
    }

    pub fn apply(&mut self, incoming: ThreadEvent) -> Vec<Incoming> {
        if let Some(delta) = self.append(&incoming) {
            return delta;
        }
        self.change(|live| merge_thread_event(&mut live.events, incoming))
    }

    /// The common case while a reply streams: more text for the part that is being written.
    fn append(&mut self, incoming: &ThreadEvent) -> Option<Vec<Incoming>> {
        let kind = match incoming.kind.as_str() {
            "assistant_delta" => DeltaKind::Text,
            "thinking_delta" => DeltaKind::Reasoning,
            _ => return None,
        };
        if incoming.seq > 0 || incoming.payload.contains_key("_snapshot") {
            return None;
        }
        let at = self.events.iter().rposition(|event| event.id == incoming.id)?;
        let ordinal = self.rows.last()?.ordinal(&self.events, at)?;
        let before = event_text_ref(&self.events[at]).len();
        merge_thread_event(&mut self.events, incoming.clone());
        let delta = event_text_ref(self.events.get(at)?).get(before..).unwrap_or("").to_owned();
        let row = self.rows.last_mut()?;
        row.restamp(&self.events);
        if delta.is_empty() {
            return Some(Vec::new());
        }
        Some(vec![Incoming::Delta(StreamDelta {
            kind,
            session_id: self.thread.id.clone(),
            assistant_message_id: row.id.clone(),
            ordinal: Some(ordinal as u64),
            part_id: None,
            delta,
            location: None,
            hub_at_us: None,
        })])
    }

    fn change(&mut self, edit: impl FnOnce(&mut Self)) -> Vec<Incoming> {
        let (waiting, requests) = (self.waiting(), self.requests());
        edit(self);
        let next = rows(&self.events, is_working(&self.thread));
        let previous = std::mem::replace(&mut self.rows, next);
        let mut out = self.inbox_changes(&waiting);
        out.extend(self.row_changes(&previous));
        out.extend(self.request_changes(&requests));
        out
    }

    fn inbox_changes(&self, before: &[Waiting]) -> Vec<Incoming> {
        let session = &self.thread.id;
        let now = self.waiting();
        let mut out = Vec::new();
        for old in before.iter().filter(|old| now.iter().all(|new| new.id != old.id)) {
            let read = self.rows.iter().any(|row| row.id == old.id);
            let ty = if read { "session.inbox.delivered" } else { "session.inbox.cancelled" };
            out.push(event(ty, json!({ "sessionID": session, "inboxID": old.id })));
        }
        for new in &now {
            let data = match before.iter().find(|old| old.id == new.id) {
                Some(old) if old == new => continue,
                Some(old) if old.item["payload"] == new.item["payload"] => {
                    let data = json!({ "sessionID": session, "inboxID": new.id, "delivery": new.item["delivery"] });
                    out.push(event("session.inbox.delivery.changed", data));
                    continue;
                }
                Some(_) => {
                    out.push(event("session.inbox.cancelled", json!({ "sessionID": session, "inboxID": new.id })));
                    &new.item
                }
                None => &new.item,
            };
            out.push(event("session.inbox.enqueued", json!({ "sessionID": session, "inboxID": new.id, "item": data })));
        }
        out
    }

    fn row_changes(&self, before: &[Row]) -> Vec<Incoming> {
        let old = |id: &str| before.iter().find(|row| row.id == id);
        let changed: Vec<usize> = (0..self.rows.len()).filter(|&i| old(&self.rows[i].id).is_none_or(|old| old.stamp != self.rows[i].stamp)).collect();
        let removed: Vec<String> = before.iter().filter(|row| self.rows.iter().all(|new| new.id != row.id)).map(|row| row.id.clone()).collect();
        let Some(&first) = changed.first() else {
            return if removed.is_empty() { Vec::new() } else { vec![self.rows_message(Vec::new(), removed)] };
        };
        let mut out = Vec::new();
        for row in changed.iter().map(|&i| &self.rows[i]).filter(|row| row.is_user() && old(&row.id).is_none()) {
            if let Some(source) = self.events.iter().find(|event| event.id == row.id) {
                out.push(event("session.user.message", json!({
                    "sessionID": self.thread.id, "messageID": row.id, "text": event_text_ref(source), "files": files(source),
                    "time": { "created": millis(&source.created_at) },
                })));
            }
        }
        // The row before the first change tells where the new ones belong.
        let anchor = first.checked_sub(1);
        let messages = anchor.into_iter().chain(changed).filter_map(|i| self.rows[i].message(&self.events, &self.thread)).collect();
        out.push(self.rows_message(messages, removed));
        out
    }

    fn rows_message(&self, messages: Vec<Message>, removed: Vec<String>) -> Incoming {
        Incoming::Rows { session: self.thread.id.clone(), messages, removed }
    }

    fn request_changes(&self, before: &[(String, &'static str, Value)]) -> Vec<Incoming> {
        let session = &self.thread.id;
        let now = self.requests();
        let mut out = Vec::new();
        for (id, ty, _) in before.iter().filter(|(id, ..)| now.iter().all(|(new, ..)| new != id)) {
            out.push(match *ty {
                "permission.asked" => event("permission.replied", json!({ "sessionID": session, "requestID": id })),
                _ => event("form.replied", json!({ "sessionID": session, "id": id })),
            });
        }
        for (_, ty, data) in now.into_iter().filter(|(id, ..)| before.iter().all(|(old, ..)| old != id)) {
            out.push(event(ty, data));
        }
        out
    }

    /// What the interface hears when the conversation itself changed.
    pub fn thread_changes(before: Option<&Thread>, next: &Thread) -> Vec<Incoming> {
        let run = session::run_event(before, next).map(|(ty, data)| event(ty, data));
        run.into_iter().chain([Incoming::Info(session::info(next))]).collect()
    }
}
