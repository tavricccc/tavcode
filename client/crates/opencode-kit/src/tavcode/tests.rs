use std::collections::HashSet;

use serde_json::{Value, json};
use tavcode_client_core::protocol::{Thread, ThreadEvent};

use super::live::Live;
use crate::client::Incoming;
use crate::model::{Message, NoticeKind, Part, ToolStatus, Transcript};

pub(super) fn thread(status: &str) -> Thread {
    serde_json::from_value(json!({
        "id": "thr_1", "environmentId": "e", "title": "Title", "cwd": "C:/p", "projectId": "p",
        "providerInstanceId": "acc", "providerDriver": "claude", "model": "opus", "thinkingLevel": "high",
        "status": status, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:10:00Z",
        "lastMessageAt": "2026-01-01T00:10:00Z",
    }))
    .unwrap()
}

/// A saved event. Each one is a second later than the one before.
pub(super) fn event(id: &str, kind: &str, payload: Value) -> ThreadEvent {
    use std::sync::atomic::{AtomicI64, Ordering};
    static SEQ: AtomicI64 = AtomicI64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    serde_json::from_value(json!({
        "seq": seq, "id": id, "threadId": "thr_1", "kind": kind, "payload": payload,
        "createdAt": format!("2026-01-01T{:02}:{:02}:{:02}Z", seq / 3600, seq / 60 % 60, seq % 60),
    }))
    .unwrap()
}

/// A piece of a reply that is still being written.
fn chunk(id: &str, kind: &str, number: u64, text: &str) -> ThreadEvent {
    let mut event = event(id, kind, json!({ "text": text, "_streamKey": id, "_chunk": number }));
    event.seq = 0;
    event
}

/// What the interface shows after hearing `incoming`.
fn hear(transcript: &mut Transcript, incoming: Vec<Incoming>) {
    for message in incoming {
        match message {
            Incoming::Rows { messages, removed, .. } => {
                transcript.apply_rows(messages, &removed);
            }
            Incoming::Delta(delta) => {
                transcript.apply(delta.event_type(), &delta.to_value(), 0);
            }
            Incoming::Event { ty, data } => {
                transcript.apply(&ty, &data, 0);
            }
            _ => {}
        }
    }
}

/// The ids, texts and states of the messages, for comparing two transcripts.
fn outline(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .map(|message| match message {
            Message::User { id, text } => format!("user {id} {}", text.as_cow()),
            Message::Assistant(step) => {
                let parts: Vec<String> = step
                    .parts
                    .iter()
                    .map(|part| match part {
                        Part::Text { text } => format!("text {}", text.as_cow()),
                        Part::Reasoning { text, .. } => format!("thought {}", text.as_cow()),
                        Part::Tool(tool) => format!("{} {:?}", tool.name, tool.status),
                    })
                    .collect();
                format!("step {} done={} {parts:?}", step.id, step.completed.is_some())
            }
            Message::Notice(notice) => format!("notice {} {:?}", notice.id, notice.kind),
            Message::Compaction(compaction) => format!("compaction {} {:?}", compaction.id, compaction.status),
            Message::Note { id, .. } => format!("note {id}"),
        })
        .collect()
}

fn whole_turn() -> Vec<ThreadEvent> {
    vec![
        event("u1", "user_message", json!({ "content": "Hi" })),
        chunk("r1", "thinking_delta", 1, "Let me"),
        chunk("r1", "thinking_delta", 2, " see"),
        event("r1", "thinking_delta", json!({ "text": "Let me see", "_streamKey": "r1" })),
        chunk("a1", "assistant_delta", 1, "I will"),
        chunk("a1", "assistant_delta", 2, " look."),
        event("a1", "assistant_message", json!({ "content": "I will look.", "_streamKey": "a1" })),
        event("t1", "tool_call", json!({ "toolCallId": "c1", "kind": "execute", "status": "in_progress", "rawInput": { "command": "ls" } })),
        event("t2", "tool_update", json!({ "toolCallId": "c1", "status": "completed", "terminalOutput": "a.rs" })),
        event("n1", "system_notice", json!({ "content": "Switched account" })),
        chunk("a2", "assistant_delta", 1, "One"),
        chunk("a2", "assistant_delta", 2, " file."),
        event("a2", "assistant_message", json!({ "content": "One file.", "_streamKey": "a2" })),
    ]
}

/// However a conversation is followed, it ends up looking as it does when it is opened later.
#[test]
fn following_live_shows_the_same_as_reading_later() {
    let events = whole_turn();
    for start in 0..events.len() {
        let mut live = Live::new(thread("running"), events[..start].to_vec());
        let mut shown = Transcript::default();
        shown.session = "thr_1".into();
        shown.merge(live.messages());
        for event in &events[start..] {
            let heard = live.apply(event.clone());
            hear(&mut shown, heard);
            assert_eq!(outline(&shown.messages), outline(&live.messages()), "from {start}, after {}", event.id);
        }
        let heard = live.set_thread(thread("idle"));
        hear(&mut shown, heard);
        let later = Live::new(thread("idle"), events.iter().filter(|event| event.seq > 0).cloned().collect());
        assert_eq!(outline(&shown.messages), outline(&later.messages()), "from {start}, at the end");
    }
}

#[test]
fn a_step_ends_where_the_agent_reads_its_results() {
    let live = Live::new(thread("idle"), whole_turn().into_iter().filter(|event| event.seq > 0 && event.kind != "system_notice").collect());
    let messages = live.messages();
    assert_eq!(messages.iter().map(Message::id).collect::<Vec<_>>(), ["u1", "r1", "a2"]);
    let Message::Assistant(step) = &messages[1] else { panic!() };
    assert!(matches!(step.parts.get(2), Some(Part::Tool(tool)) if tool.status == ToolStatus::Completed && tool.name == "shell"));
}

#[test]
fn more_text_is_sent_as_just_that() {
    let mut live = Live::new(thread("running"), vec![event("u1", "user_message", json!({ "content": "Hi" }))]);
    live.apply(chunk("a1", "assistant_delta", 1, "One"));
    let heard = live.apply(chunk("a1", "assistant_delta", 2, " two"));
    assert!(matches!(&heard[..], [Incoming::Delta(delta)] if delta.delta == " two" && delta.ordinal == Some(0) && delta.assistant_message_id == "a1"));
    assert!(live.apply(chunk("a1", "assistant_delta", 2, " two")).is_empty(), "a repeated piece adds nothing");
}

#[test]
fn a_waiting_message_moves_from_the_queue_into_the_conversation() {
    let types = |heard: &[Incoming]| -> Vec<String> {
        heard.iter().filter_map(|m| if let Incoming::Event { ty, .. } = m { Some(ty.clone()) } else { None }).collect()
    };
    let mut live = Live::new(thread("running"), vec![event("u1", "user_message", json!({ "content": "Hi" }))]);
    let heard = live.apply(event("u2", "user_message", json!({ "content": "And", "pending": true, "mode": "queue" })));
    assert_eq!(types(&heard), ["session.inbox.enqueued"]);
    assert_eq!((live.inbox().len(), live.messages().len()), (1, 1));
    let heard = live.apply(event("s", "status_change", json!({ "status": "started", "messageId": "u2" })));
    assert_eq!(types(&heard), ["session.inbox.delivered", "session.user.message"]);
    assert_eq!((live.inbox().len(), live.messages().len()), (0, 2));
}

#[test]
fn a_withdrawn_message_leaves_nothing() {
    let mut live = Live::new(thread("running"), vec![event("u2", "user_message", json!({ "content": "And", "pending": true }))]);
    let heard = live.apply(event("s", "status_change", json!({ "status": "withdrawn", "messageId": "u2" })));
    assert!(matches!(&heard[..], [Incoming::Event { ty, .. }] if ty == "session.inbox.cancelled"));
    assert!(live.messages().is_empty());
}

#[test]
fn an_error_and_a_stop_end_the_step() {
    let failed = Live::new(thread("error"), vec![event("e", "error", json!({ "message": "No quota" }))]).messages();
    assert!(matches!(&failed[..], [Message::Assistant(step)] if step.has_error() && step.completed.is_some()));
    let stopped = Live::new(thread("stopped"), vec![
        event("a", "assistant_message", json!({ "content": "Half" })),
        event("s", "status_change", json!({ "status": "stopped" })),
    ]);
    assert!(matches!(&stopped.messages()[..], [Message::Assistant(step)] if step.completed.is_some()));
}

#[test]
fn notices_and_subagents_have_their_own_rows() {
    let live = Live::new(thread("running"), vec![
        event("n", "system_notice", json!({ "content": "Resumed" })),
        event("c", "subagent_spawned", json!({ "childThreadId": "thr_2", "title": "Check" })),
        event("d", "subagent_completed", json!({ "childThreadId": "thr_2", "outcome": "completed", "summary": "Fine" })),
    ]);
    let messages = live.messages();
    assert!(matches!(&messages[0], Message::Notice(notice) if matches!(&notice.kind, NoticeKind::Text(text) if text == "Resumed")));
    let Message::Assistant(step) = &messages[1] else { panic!() };
    assert!(matches!(step.parts.get(0), Some(Part::Tool(tool)) if tool.name == "subagent" && tool.status == ToolStatus::Completed));
}

#[test]
fn a_request_is_announced_once_and_then_closed() {
    let mut live = Live::new(thread("running"), Vec::new());
    let heard = live.apply(event("q", "approval_request", json!({ "requestId": "r1", "toolCall": { "title": "Run" }, "options": [] })));
    assert!(matches!(&heard[..], [Incoming::Event { ty, .. }] if ty == "permission.asked"));
    let heard = live.apply(event("r", "approval_resolved", json!({ "requestId": "r1", "decision": "approve" })));
    assert!(matches!(&heard[..], [Incoming::Event { ty, data }] if ty == "permission.replied" && data["requestID"] == "r1"));
}

#[test]
fn every_row_has_an_id_of_its_own() {
    let live = Live::new(thread("running"), whole_turn());
    let messages = live.messages();
    let ids: HashSet<&str> = messages.iter().map(Message::id).collect();
    assert_eq!(ids.len(), messages.len());
}
