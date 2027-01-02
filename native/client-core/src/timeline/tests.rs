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
fn edits_and_promotions_replay_without_extra_messages() {
    let events = replay_thread_events(vec![
        ev("a", "user_message", json!({"pending":true,"content":"first"})),
        ev("b", "user_message", json!({"pending":true,"content":"second"})),
        ev("edit", "queue_changed", json!({"id":"b","content":"edited","order":["b","a"]})),
        ev("send", "queue_changed", json!({"id":"b","mode":"steer","order":["b","a"]})),
    ]);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].id, "b");
    assert_eq!(event_text_ref(&events[0]), "edited");
    assert_eq!(text_field(&events[0], "mode"), Some("steer"));
    assert_eq!(events[1].id, "a");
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
    assert!(background_tasks(&events, &[]).is_empty());
    events.push(ev("a", "assistant_message", json!({"content": "started"})));
    assert_eq!(background_tasks(&events, &[])[0].label, "test");
    events[0].payload.insert("status".into(), json!("completed"));
    assert!(background_tasks(&events, &[]).is_empty());
}

#[test]
fn extracts_background_tasks_with_raw_and_localized_status() {
    let events = vec![
        ev("e1", "tool_call", json!({ "toolCallId": "r4", "kind": "execute", "status": "in_progress", "rawInput": { "command": "npm run dev", "run_in_background": true }, "rawOutput": "ready" })),
        ev("e2", "tool_call", json!({ "toolCallId": "r5", "kind": "execute", "status": "failed", "rawInput": { "command": "npm run e2e", "run_in_background": true }, "rawOutput": "1 failed" })),
    ];
    let tasks = background_tasks(&events, &[]);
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

fn at(id: &str, kind: &str, second: u32, payload: Value) -> ThreadEvent {
    let mut event = ev(id, kind, payload);
    event.created_at = format!("2026-12-29T13:{:02}:{:02}Z", second / 60, second % 60);
    event
}

/// `+` marks a block with a header or an answer with actions; `*` marks open work.
fn outline(blocks: &[TimelineBlock]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match block {
            TimelineBlock::Event { event, is_final } => {
                format!("{}{}", event.id, if *is_final { "+" } else { "" })
            }
            TimelineBlock::Work { turn_id, items, active, timing, .. } => {
                let ids: Vec<_> = items
                    .iter()
                    .flat_map(|item| match item {
                        WorkItem::Event(e) => std::slice::from_ref(e),
                        WorkItem::Batch(batch) => batch.as_slice(),
                    })
                    .map(|e| e.id.as_str())
                    .collect();
                format!(
                    "{turn_id}({}){}{}",
                    ids.join(" "),
                    if timing.is_some() { "+" } else { "" },
                    if *active { "*" } else { "" }
                )
            }
        })
        .collect()
}

fn seconds(blocks: &[TimelineBlock]) -> Vec<u64> {
    let now = "2026-12-29T14:00:00Z".parse().unwrap();
    blocks
        .iter()
        .filter_map(|block| match block {
            TimelineBlock::Work { timing: Some(turn), .. } => Some(turn.elapsed_ms(now) / 1000),
            _ => None,
        })
        .collect()
}

fn end(id: &str, second: u32) -> ThreadEvent {
    at(id, "assistant_message", second, json!({"content": "done", "stopReason": "end_turn"}))
}

#[test]
fn work_the_agent_begins_by_itself_is_a_turn_of_its_own() {
    let mut events = vec![at("q", "user_message", 0, json!({})), at("t", "tool_call", 5, json!({})), end("a", 10)];
    // Before computers marked these turns, only the finished answer tells them apart.
    let legacy = [at("t2", "tool_call", 600, json!({})), at("t3", "tool_call", 610, json!({}))];
    let blocks = build_timeline_blocks(&[&events[..], &legacy[..]].concat(), false);
    assert_eq!(outline(&blocks), ["q", "t(t)+", "a+", "t2(t2 t3)+"]);
    assert_eq!(seconds(&blocks), [10, 10]);

    events.extend([
        at("w", "status_change", 598, json!({"status": "turn_started", "cause": "task", "detail": "CI"})),
        at("t2", "tool_call", 600, json!({})),
    ]);
    assert_eq!(outline(&build_timeline_blocks(&events, true)), ["q", "t(t)+", "a+", "w", "t2(t2)+*"]);
    events.extend([
        at("a2", "assistant_message", 620, json!({"content": "green", "stopReason": "end_turn"})),
        at("w2", "status_change", 621, json!({"status": "turn_ended"})),
    ]);
    let blocks = build_timeline_blocks(&events, false);
    assert_eq!(outline(&blocks), ["q", "t(t)+", "a+", "w", "t2(t2)+", "a2+"]);
    assert_eq!(seconds(&blocks), [10, 22]);
    // The status can lag behind the end of the turn.
    assert_eq!(outline(&build_timeline_blocks(&events, true)), outline(&blocks));
}

#[test]
fn summarizing_an_idle_conversation_is_not_work() {
    let events = [
        at("q", "user_message", 0, json!({})),
        at("t", "tool_call", 5, json!({})),
        end("a", 10),
        at("c", "tool_call", 3000, json!({"title": "Compact conversation", "status": "completed"})),
    ];
    let blocks = build_timeline_blocks(&events, false);
    assert_eq!(outline(&blocks), ["q", "t(t)+", "a+", "c"]);
    assert_eq!(seconds(&blocks), [10]);
    assert!(matches!(&blocks[3], TimelineBlock::Event { event, .. } if event.kind == "context_compacted"));
}

#[test]
fn a_summary_is_over_once_its_sizes_are_known() {
    let meta = |facts: Value| json!({"jetbrains": {"air": {"contextCompaction": facts}}});
    let notice = |payload: Value| compaction_notice(&at("c", "tool_call", 0, payload)).unwrap().payload;
    let started = notice(json!({"status": "in_progress", "_meta": meta(json!({"version": 1}))}));
    assert_eq!(started["running"], true);
    // Clean-up of saved history dropped the update that said "completed".
    let sized = notice(json!({"status": "in_progress", "_meta": meta(json!({"preTokens": 172220, "postTokens": 11363}))}));
    assert_eq!((&sized["running"], &sized["beforeTokens"], &sized["afterTokens"]), (&json!(false), &json!(172220), &json!(11363)));
    let failed = notice(json!({"status": "failed", "title": "Compact conversation"}));
    assert_eq!((&failed["running"], &failed["failed"]), (&json!(false), &json!(true)));
    assert!(compaction_notice(&at("t", "tool_call", 0, json!({"title": "Read"}))).is_none());
}

#[test]
fn cards_do_not_split_a_turn_into_separate_folds() {
    let events = [
        at("q", "user_message", 0, json!({})),
        at("t", "tool_call", 1, json!({})),
        at("say", "assistant_message", 2, json!({"content": "next"})),
        at("ok", "approval_request", 3, json!({})),
        at("t2", "tool_call", 4, json!({})),
        at("note", "system_notice", 5, json!({})),
        at("t3", "tool_call", 6, json!({})),
        end("a", 7),
    ];
    assert_eq!(
        outline(&build_timeline_blocks(&events, false)),
        ["q", "t(t say)+", "ok", "t(t2)", "note", "t(t3)", "a+"]
    );
}

fn steer(id: &str, second: u32) -> ThreadEvent {
    at(id, "user_message", second, json!({"content": id, "mode": "steer", "pending": true}))
}

fn status_of(id: &str, message: &str, status: &str, second: u32) -> ThreadEvent {
    at(id, "status_change", second, json!({"messageId": message, "status": status}))
}

#[test]
fn a_steer_belongs_to_the_work_it_interrupts() {
    let long = "字".repeat(80);
    let mut raw = vec![
        at("q", "user_message", 0, json!({})),
        at("t", "tool_call", 1, json!({"toolCallId": "t"})),
        steer("s", 2),
        status_of("s1", "s", "sent", 3),
        // Still about the first message, although the second was already sent.
        at("late", "assistant_message", 4, json!({"content": long})),
    ];
    let events = replay_thread_events(raw.clone());
    assert_eq!(events.last().unwrap().id, "s");
    assert_eq!(events.last().unwrap().payload["sent"], true);
    assert_eq!(outline(&build_timeline_blocks(&events, true)), ["q", "t(t)+*", "late", "s"]);

    raw.push(status_of("s2", "s", "delivered", 5));
    raw.push(at("t2", "tool_call", 6, json!({"toolCallId": "t2"})));
    let events = replay_thread_events(raw.clone());
    assert_eq!(outline(&build_timeline_blocks(&events, true)), ["q", "t(t)+*", "late+", "s", "t(t2)*"]);

    raw.push(end("a", 9));
    let events = replay_thread_events(raw);
    let blocks = build_timeline_blocks(&events, false);
    assert_eq!(outline(&blocks), ["q", "t(t)+", "late+", "s", "t(t2)", "a+"]);
    assert_eq!(seconds(&blocks), [9]);
}

#[test]
fn a_steer_that_missed_the_work_begins_a_turn() {
    let work = [at("q", "user_message", 0, json!({})), at("t", "tool_call", 1, json!({}))];
    for last in [end("a", 3), at("a", "error", 3, json!({}))] {
        let mut raw = work.to_vec();
        raw.extend([
            last,
            steer("s", 4),
            status_of("s1", "s", "delivered", 5),
            at("t2", "tool_call", 6, json!({})),
        ]);
        let blocks = build_timeline_blocks(&replay_thread_events(raw), true);
        assert_eq!(outline(&blocks).last().unwrap(), "t2(t2)+*");
    }
    // A queued message always waits for the work to end.
    let mut raw = work.to_vec();
    let mut queued = steer("s", 2);
    queued.payload.insert("mode".into(), json!("queue"));
    raw.extend([queued, status_of("s1", "s", "delivered", 5), at("t2", "tool_call", 6, json!({}))]);
    let blocks = build_timeline_blocks(&replay_thread_events(raw), true);
    assert_eq!(outline(&blocks), ["q", "t(t)+", "s", "t2(t2)+*"]);
}

#[test]
fn a_long_answer_survives_its_closing_line() {
    let text = |id: &str, second, length: usize, extra: Value| {
        let mut event = at(id, "assistant_message", second, json!({"content": "x".repeat(length)}));
        event.payload.extend(extra.as_object().unwrap().clone());
        event
    };
    let turn = |tools: usize, answer: ThreadEvent| {
        let mut events = vec![at("q", "user_message", 0, json!({})), at("t", "tool_call", 1, json!({})), answer];
        events.extend((0..tools).map(|_| at("x", "tool_call", 3, json!({}))));
        events.push(text("bye", 4, 40, json!({"stopReason": "end_turn"})));
        outline(&build_timeline_blocks(&events, false))
    };
    assert_eq!(turn(1, text("a", 2, 500, json!({}))), ["q", "t(t)+", "a+", "t(x)", "bye+"]);
    assert_eq!(turn(2, text("a", 2, 500, json!({}))), ["q", "t(t a x x)+", "bye+"]);
    assert_eq!(turn(1, text("a", 2, 90, json!({}))), ["q", "t(t a x)+", "bye+"]);
    assert_eq!(turn(1, text("a", 2, 500, json!({"phase": "commentary"}))), ["q", "t(t a x)+", "bye+"]);
    assert_eq!(turn(2, text("a", 2, 90, json!({"phase": "final_answer"}))), ["q", "t(t)+", "a+", "t(x x)", "bye+"]);
}

#[test]
fn reported_tasks_replace_the_guess_from_their_tool_call() {
    let task = |id: &str, state: &str| at(id, "status_change", 3, json!({
        "status": "background_task", "taskId": "b1", "name": "CI", "state": state,
        "toolCallId": "c", "wakes": true, "canStop": true,
    }));
    let live = [ThreadBackgroundTask { id: "b1".into(), name: "CI".into(), wakes: true, ..Default::default() }];
    let mut events = replay_thread_events(vec![
        at("c", "tool_call", 1, json!({
            "toolCallId": "c", "status": "completed", "rawOutput": "started",
            "rawInput": {"command": "gh run watch", "run_in_background": true},
        })),
        at("d", "assistant_delta", 2, json!({"text": "I "})),
        task("k", "running"),
        at("d2", "assistant_delta", 4, json!({"text": "wait"})),
    ]);
    assert_eq!(event_text(events.last().unwrap()), "I wait");
    let tasks = background_tasks(&events, &live);
    assert_eq!(tasks.len(), 1);
    assert_eq!((tasks[0].label.as_str(), tasks[0].status, tasks[0].output.as_str()), ("CI", "等待中", "started"));
    assert_eq!((tasks[0].stop_id.as_deref(), tasks[0].stop_label), (Some("b1"), "停止"));
    let waits = [ThreadBackgroundTask { id: "w1".into(), kind: "wait".into(), can_stop: true, ..Default::default() }];
    assert_eq!(background_tasks(&[], &waits)[0].stop_label, "取消");
    assert_eq!(background_tasks(&[], &live)[0].label, "CI");
    // The computer restarted and nobody was left to report the end.
    assert_eq!(background_tasks(&events, &[])[0].status, "已停止");
    merge_thread_event(&mut events, task("k2", "completed"));
    let tasks = background_tasks(&events, &[]);
    assert_eq!((tasks.len(), tasks[0].status, tasks[0].active), (1, "已完成", false));
}
