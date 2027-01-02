use super::*;

#[derive(Debug, Clone)]
pub struct BackgroundTask {
    pub id: String,
    pub created_at: String,
    pub label: String,
    pub output: String,
    pub raw_status: String,
    pub status: &'static str,
    pub active: bool,
    /// The agent continues by itself when the task ends.
    pub wakes: bool,
    /// What the computer needs to stop this task alone.
    pub stop_id: Option<String>,
    /// What the button for that says.
    pub stop_label: &'static str,
}

fn task_status(raw: &str) -> &'static str {
    match raw {
        "completed" => "已完成",
        "failed" => "失敗",
        "cancelled" | "canceled" => "已取消",
        "stopped" => "已停止",
        "pending" => "等待中",
        _ => "執行中",
    }
}

/// tavcode itself writes handoffs and waits for things. Everything else is a running program.
pub(super) fn stop_label(kind: &str) -> &'static str {
    match kind {
        "handoff" => "略過",
        "wait" | "wait_ci" => "取消",
        _ => "停止",
    }
}

fn task_label(name: &str) -> String {
    if name.is_empty() { "背景作業".into() } else { name.into() }
}

/// Tasks the agent itself keeps track of, newest first, and the tool calls that began them.
/// `live` is what the computer reports now: a restart ends tasks without an event.
fn reported_tasks<'a>(
    events: &'a [ThreadEvent],
    live: &[ThreadBackgroundTask],
) -> (Vec<BackgroundTask>, HashSet<&'a str>) {
    let mut calls = HashSet::new();
    let known: HashSet<_> = events
        .iter()
        .filter(|e| is_status(e, "background_task"))
        .filter_map(|e| text_field(e, "taskId"))
        .collect();
    // A task can be older than the loaded part of the conversation.
    let mut tasks: Vec<_> = live
        .iter()
        .filter(|task| !known.contains(task.id.as_str()))
        .map(|task| BackgroundTask {
            id: task.id.clone(),
            created_at: task.started_at.clone(),
            label: task_label(&task.name),
            output: String::new(),
            raw_status: "running".into(),
            status: if task.wakes { "等待中" } else { task_status("running") },
            active: true,
            wakes: task.wakes,
            stop_id: Some(task.id.clone()).filter(|_| task.can_stop),
            stop_label: stop_label(&task.kind),
        })
        .collect();
    for event in events.iter().rev().filter(|e| is_status(e, "background_task")) {
        let id = text_field(event, "taskId").unwrap_or(&event.id);
        let call = text_field(event, "toolCallId").filter(|call| !call.is_empty());
        let output = call
            .and_then(|call| {
                calls.insert(call);
                events.iter().rev().find(|e| {
                    matches!(e.kind.as_str(), "tool_call" | "tool_update") && text_field(e, "toolCallId") == Some(call)
                })
            })
            .map(|e| extract_tool_meta(&e.payload, true).output_text)
            .unwrap_or_default();
        let active = live.iter().any(|task| task.id == id);
        let raw_status = match text_field(event, "state").unwrap_or("running") {
            "running" | "paused" if !active => "stopped",
            state => state,
        };
        tasks.push(BackgroundTask {
            id: event.id.clone(),
            created_at: event.created_at.clone(),
            label: task_label(text_field(event, "name").unwrap_or("")),
            output,
            raw_status: raw_status.to_string(),
            status: if active && flag(event, "wakes") { "等待中" } else { task_status(raw_status) },
            active,
            wakes: flag(event, "wakes"),
            stop_id: Some(id.to_string()).filter(|_| active && flag(event, "canStop")),
            stop_label: stop_label(text_field(event, "kind").unwrap_or("")),
        });
    }
    (tasks, calls)
}

/// Background commands found in the events, and the tasks that agents report themselves.
pub fn background_tasks(events: &[ThreadEvent], live: &[ThreadBackgroundTask]) -> Vec<BackgroundTask> {
    let (mut tasks, reported_calls) = reported_tasks(events, live);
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
        if text_field(ev, "toolCallId").is_some_and(|call| reported_calls.contains(call)) {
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
        let output = tool_output(&ev.payload);
        let status = task_status(&raw_status);
        let active = matches!(raw_status.as_str(), "pending" | "running" | "in_progress");
        tasks.push(BackgroundTask {
            id: ev.id.clone(),
            created_at: ev.created_at.clone(),
            label,
            output,
            raw_status,
            status,
            active,
            wakes: false,
            stop_id: None,
            stop_label: stop_label(""),
        });
    }
    tasks
}
