use super::*;
use crate::timeline::{merge_thread_event, replay_thread_events};
use serde_json::json;

fn event(id: &str, kind: &str, payload: Value) -> ThreadEvent {
    serde_json::from_value(json!({
        "threadId": "chat", "id": id, "kind": kind, "payload": payload,
    })).unwrap()
}

fn messages(content: &TimelineContent) -> Vec<(&str, &str)> {
    content.blocks.iter().map(|block| {
        let TimelineBlock::Event { event, .. } = block else { panic!("unexpected work group") };
        (event.id.as_str(), content.reply_text(event).unwrap_or_else(|| event_text_ref(event)))
    }).collect()
}

#[test]
fn streams_keep_their_own_bubbles_through_tools_and_finalization() {
    let mut events = replay_thread_events(vec![
        event("q", "user_message", json!({"content": "檢查一下"})),
        event("a", "assistant_message", json!({"content": "先檢查", "phase": "commentary"})),
        event("think", "thinking_delta", json!({"text": "hidden"})),
        event("plan", "plan", json!({})),
        event("t", "tool_call", json!({"toolCallId": "read", "title": "Read"})),
        event("u", "tool_update", json!({"toolCallId": "read", "status": "failed",
            "locations": [{"path": "C:/shots/a.png"}]})),
        event("blank", "assistant_message", json!({"content": "  "})),
        event("b", "assistant_message", json!({"content": "換個方法"})),
        event("child", "subagent_completed", json!({"outcome": "error"})),
        event("c", "assistant_delta", json!({"_streamKey": "c", "_chunk": 1, "text": "結果"})),
        event("c", "assistant_delta", json!({"_streamKey": "c", "_chunk": 2, "text": "\n\n正常"})),
    ]);
    let expected = [("q", "檢查一下"), ("a", "先檢查"), ("b", "換個方法"), ("c", "結果\n\n正常")];
    let live = TimelineContent::new(&events, true, &[], true);
    assert_eq!(messages(&live), expected[..3]);
    assert_eq!(messages(&TimelineContent::new(&events, false, &[], true)), expected[..3]);
    assert!(live.galleries.is_empty());
    let mut saved = event("c", "assistant_message", json!({
        "_streamKey": "c", "content": "結果\n\n正常", "stopReason": "end_turn",
    }));
    saved.seq = 12;
    merge_thread_event(&mut events, saved);
    assert_eq!(messages(&TimelineContent::new(&events, true, &[], true)), expected);
    let finished = TimelineContent::new(&events, false, &[], true);
    assert_eq!(messages(&finished), expected);
    assert!(matches!(finished.blocks.last(), Some(TimelineBlock::Event { is_final: true, .. })));

    let detailed = TimelineContent::new(&events, false, &[], false);
    assert!(detailed.blocks.iter().any(|b| matches!(b, TimelineBlock::Work { .. })));
    assert_eq!(detailed.galleries[""].len(), 1);
}

#[test]
fn only_a_failed_turn_adds_a_failure_bubble_without_diagnostics() {
    let events = [
        event("t", "tool_call", json!({"status": "failed"})),
        event("s", "status_change", json!({"status": "stopped"})),
        event("n", "system_notice", json!({"content": "warning"})),
        event("a", "assistant_message", json!({"content": "部分結果", "stopReason": "error"})),
        event("e", "error", json!({"message": "internal details", "reason": "rate_limit"})),
    ];
    let content = TimelineContent::new(&events, false, &[], true);
    // Running out of quota is a notice of its own.
    let [TimelineBlock::Event { event: reply, .. }, TimelineBlock::Event { event: limit, .. }] = &content.blocks[..] else {
        panic!("expected the reply and the notice")
    };
    assert_eq!(content.reply_text(reply), Some("部分結果"));
    assert!(is_usage_limit(limit) && content.reply_text(limit).is_none());
    let failed = [event("e", "error", json!({"message": "internal details"}))];
    assert_eq!(messages(&TimelineContent::new(&failed, false, &[], true)), [("e", "回覆失敗")]);
    assert_eq!(event_text_ref(&events[4]), "internal details");
}

#[test]
fn summarizing_the_conversation_shows_between_bubbles() {
    let mut events = replay_thread_events(vec![
        event("q", "user_message", json!({"content": "/compact"})),
        event("c", "tool_call", json!({"toolCallId": "c", "title": "Compact conversation", "status": "in_progress"})),
    ]);
    let running = |events: &[ThreadEvent]| {
        let content = TimelineContent::new(events, true, &[], true);
        let Some(TimelineBlock::Event { event, .. }) = content.blocks.last() else { panic!("no notice") };
        assert_eq!(event.kind, "context_compacted");
        event.payload["running"].as_bool().unwrap()
    };
    assert!(running(&events));
    merge_thread_event(&mut events, event("u", "tool_update", json!({"toolCallId": "c", "status": "completed"})));
    assert!(!running(&events));
}

#[test]
fn requests_stay_actionable_only_until_answered() {
    let mut events = vec![
        event("a", "approval_request", json!({"requestId": "a"})),
        event("s", "secret_request", json!({"requestId": "s"})),
        event("f", "form_request", json!({"requestId": "f"})),
    ];
    let pending = TimelineContent::new(&events, true, &[], true);
    assert_eq!(messages(&pending), [("a", ""), ("s", "")]);
    assert_eq!(pending.pending_forms.len(), 1);
    for (id, kind) in [("a", "approval_resolved"), ("s", "secret_resolved"), ("f", "form_resolved")] {
        merge_thread_event(&mut events, event(kind, kind, json!({"requestId": id})));
    }
    let answered = TimelineContent::new(&events, true, &[], true);
    assert!(answered.blocks.is_empty() && answered.pending_forms.is_empty());
}
