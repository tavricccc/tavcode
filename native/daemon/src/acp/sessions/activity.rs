//! What an agent does outside of a prompt: work that it begins by itself, tasks that it
//! leaves running, and messages that it has received but not read yet.

use super::*;
use std::time::{Duration as Wait, Instant};

/// An agent without start and end marks is done when it is quiet this long after a report of its usage.
const QUIET: Wait = Wait::from_secs(3);
/// The same without that report: the next step may take a while to begin.
const THINKING: Wait = Wait::from_secs(120);
/// A running command can be silent. A lost end mark must not keep the conversation busy forever.
const WORKING: Wait = Wait::from_secs(30 * 60);
const POLL: Wait = Wait::from_millis(200);
/// How long after the end of a task new work counts as its consequence.
const CONSEQUENCE: Wait = Wait::from_secs(30);

#[derive(Default)]
pub(super) struct Activity {
    pub tasks: Vec<ThreadBackgroundTask>,
    pub own_turn: Option<OwnTurn>,
    /// Messages the agent has received, oldest first, that it reads at its next step.
    pub unread: Vec<String>,
    /// The kind of text that the agent says it is writing, or has just written.
    pub phase: Option<String>,
    /// Work of its own that the agent announced before the current prompt had ended.
    next_turn: Option<OwnTurn>,
    open_tools: HashSet<String>,
    /// Calls of Claude's `SendUserFile` that have not ended, with what they were asked to send.
    file_calls: HashMap<String, Value>,
    /// Before the first prompt, agents only print notices.
    prompted: bool,
    ended_task: Option<(Instant, Value)>,
    /// `drive_own_turn` runs for this session.
    driving: bool,
    /// The last turn of its own left something in the conversation.
    produced: bool,
}

/// Work that the agent began without a message from the user.
pub(super) struct OwnTurn {
    /// The agent will report the end of the turn under this name.
    marker: Option<String>,
    cause: Value,
    /// Saved with the first thing the agent does, so that empty turns leave no trace.
    announced: bool,
    deadline: Instant,
}

impl OwnTurn {
    fn new(marker: Option<String>, cause: Value) -> Self {
        Self { marker, cause, announced: false, deadline: Instant::now() + THINKING }
    }
}

/// `Background command "Run CI" completed (exit code 0)` and similar.
fn cause_from(description: &str) -> Value {
    static NAME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static EXIT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let name = NAME.get_or_init(|| regex::Regex::new(r#""(.+)""#).unwrap());
    let exit = EXIT.get_or_init(|| regex::Regex::new(r"exit code (-?\d+)").unwrap());
    let text = description.trim();
    if text.is_empty() {
        return json!({ "cause": "agent" });
    }
    let Some(task) = name.captures(text).map(|found| found[1].to_string()) else {
        return json!({ "cause": "agent", "detail": text });
    };
    let after = text.rsplit('"').next().unwrap_or("").to_lowercase();
    let state = if after.contains("fail") || exit.captures(&after).is_some_and(|code| &code[1] != "0") {
        "failed"
    } else if after.contains("stopped") || after.contains("killed") {
        "stopped"
    } else if after.contains("complete") || after.contains("ended") || after.contains("finished") {
        "completed"
    } else {
        "running"
    };
    json!({ "cause": "task", "state": state, "detail": task })
}

/// Agents report that they summarize the conversation as if it were a tool.
fn is_compaction(update: &Value) -> bool {
    update["title"] == "Compact conversation"
        || update.pointer("/_meta/jetbrains/air/contextCompaction").is_some_and(|v| !v.is_null())
}

fn is_over(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "cancelled" | "canceled" | "stopped")
}

impl SessionManager {
    /// Follows tasks, turns and tools. Returns true for updates that mean nothing else.
    pub(super) fn observe(self: &Arc<Self>, thread_id: &str, s: &mut LiveSession, kind: &str, update: &Value) -> bool {
        let text = |key: &str| update[key].as_str().unwrap_or("").to_owned();
        let handled = match kind {
            "async_task_spawned" if update["taskType"] == "turn" => {
                let turn = OwnTurn::new(Some(text("asyncTaskId")), cause_from(&text("description")));
                self.own_turn_began(thread_id, s, turn);
                true
            }
            "async_task_spawned" => {
                self.task_began(thread_id, s, update);
                true
            }
            "async_task_progress" => {
                let id = text("asyncTaskId");
                let named = [&mut s.activity.own_turn, &mut s.activity.next_turn]
                    .into_iter()
                    .flatten()
                    .find(|turn| turn.marker.as_deref() == Some(&id));
                if let (Some(turn), Some(cause)) = (named, update["description"].as_str()) {
                    turn.cause = cause_from(cause);
                }
                true
            }
            "async_task_state_update" => {
                if is_over(&text("state")) {
                    self.task_ended(thread_id, s, &text("asyncTaskId"), &text("state"));
                }
                true
            }
            "session_info_update" => {
                const CODEX: &str = "codex";
                match update.pointer("/_meta/codex/threadStatus/type").and_then(Value::as_str) {
                    Some("active") if !s.busy && s.activity.prompted => {
                        let turn = OwnTurn::new(Some(CODEX.into()), s.activity.recent_cause());
                        self.own_turn_began(thread_id, s, turn);
                    }
                    Some("idle") => self.task_ended(thread_id, s, CODEX, "completed"),
                    _ => {}
                }
                false
            }
            "tool_call" | "tool_call_update" if !is_compaction(update) => {
                let id = text("toolCallId");
                if is_over(&text("status")) {
                    s.activity.open_tools.remove(&id);
                } else if kind == "tool_call" {
                    s.activity.open_tools.insert(id);
                }
                if kind == "tool_call" {
                    self.begin_own_work(thread_id, s);
                }
                false
            }
            "agent_message_chunk" | "agent_thought_chunk" | "plan" | "usage_update" => false,
            // Anything else says nothing about how far the agent is.
            _ => return false,
        };
        let hold = match &s.activity.own_turn {
            Some(turn) if turn.marker.is_some() => WORKING,
            _ if !s.activity.open_tools.is_empty() => WORKING,
            _ if kind == "usage_update" => QUIET,
            _ => THINKING,
        };
        if let Some(turn) = &mut s.activity.own_turn {
            turn.deadline = Instant::now() + hold;
        }
        handled
    }

    /// Call when a tool call was saved: the agent reads new messages together with the results.
    pub(super) fn read_after_tools(&self, thread_id: &str, s: &mut LiveSession, update: &Value) {
        let ended = update["status"].as_str().is_some_and(is_over);
        if ended && s.busy && s.activity.own_turn.is_none() && s.activity.open_tools.is_empty() {
            self.deliver_unread(thread_id, s);
        }
    }

    /// Call for every report of usage: some of them mark the end of an answer.
    pub(super) fn read_after_answer(&self, thread_id: &str, s: &mut LiveSession, update: &Value) {
        let answered = if s.driver == DriverKind::Codex {
            s.activity.phase.as_deref() == Some("final_answer") && s.activity.open_tools.is_empty()
        } else {
            // Claude reports the cost once per answer.
            !update["cost"].is_null()
        };
        if answered && s.busy && s.activity.own_turn.is_none() && !s.activity.unread.is_empty() {
            s.activity.phase = Some("final_answer".into());
            self.deliver_unread(thread_id, s);
        }
    }

    /// The agent has read every message that it had received.
    pub(super) fn deliver_unread(&self, thread_id: &str, s: &mut LiveSession) {
        if s.activity.unread.is_empty() {
            return;
        }
        // What was written until now did not know about the messages.
        self.flush_stream(thread_id, s, None);
        s.activity.phase = None;
        self.settle_unread(thread_id, s, "delivered");
    }

    pub(super) fn settle_unread(&self, thread_id: &str, s: &mut LiveSession, status: &str) {
        for id in std::mem::take(&mut s.activity.unread) {
            self.emit_custom_event(thread_id, "status_change", json!({ "messageId": id, "status": status }));
        }
    }

    /// Claude hands files over with a tool of its own, which only its own apps show.
    pub(super) fn note_file_delivery(&self, thread_id: &str, s: &mut LiveSession, update: &Value) {
        let Some(id) = update["toolCallId"].as_str() else { return };
        let calls = &mut s.activity.file_calls;
        if update.pointer("/_meta/claudeCode/toolName").and_then(Value::as_str) == Some("SendUserFile") {
            calls.entry(id.to_owned()).or_default();
        }
        let Some(asked) = calls.get_mut(id) else { return };
        if update["rawInput"]["files"].is_array() {
            *asked = update["rawInput"].clone();
        }
        if !matches!(update["status"].as_str(), Some("completed" | "failed")) {
            return;
        }
        let asked = calls.remove(id).unwrap_or_default();
        let Some(thread) = self.store.get_thread(thread_id) else { return };
        let root = Path::new(thread.worktree_path.as_deref().unwrap_or(&thread.cwd));
        if let Some(sent) = sent_files(&asked, root) {
            self.emit_custom_event(thread_id, "files_sent", sent);
        }
    }

    /// Hands a message to the agent. It counts as read later.
    pub(super) fn mark_sent(&self, thread_id: &str, s: &mut LiveSession, id: String) {
        self.emit_custom_event(thread_id, "status_change", json!({ "messageId": id, "status": "sent" }));
        s.activity.unread.push(id);
    }

    /// Call before saving something the agent did. Outside of a prompt it opens a turn of the
    /// agent's own. Returns false for output that belongs to no work at all.
    pub(super) fn begin_own_work(self: &Arc<Self>, thread_id: &str, s: &mut LiveSession) -> bool {
        if s.activity.own_turn.is_none() {
            if s.busy {
                return true;
            }
            if !s.activity.prompted {
                return false;
            }
            let turn = OwnTurn::new(None, s.activity.recent_cause());
            self.own_turn_began(thread_id, s, turn);
        }
        if let Some(turn) = s.activity.own_turn.as_mut().filter(|turn| !turn.announced) {
            turn.announced = true;
            let mut payload = turn.cause.clone();
            payload["status"] = json!("turn_started");
            s.assistant_buffer.clear();
            self.emit_custom_event(thread_id, "status_change", payload);
        }
        true
    }

    fn own_turn_began(self: &Arc<Self>, thread_id: &str, s: &mut LiveSession, turn: OwnTurn) {
        if let Some(current) = s.activity.own_turn.as_mut().filter(|current| current.marker.is_none()) {
            // It wrote something before it told that this was a turn.
            current.marker = turn.marker;
            return;
        }
        self.close_own_turn(thread_id, s);
        if s.busy {
            s.activity.next_turn = Some(turn);
        } else {
            s.activity.own_turn = Some(turn);
            self.drive(thread_id, s);
        }
    }

    fn close_own_turn(&self, thread_id: &str, s: &mut LiveSession) {
        let Some(turn) = s.activity.own_turn.take() else { return };
        s.last_activity = Instant::now();
        s.activity.produced |= turn.announced;
        // A message that reached the agent in the middle of this work continues it.
        let continued = !s.activity.unread.is_empty();
        self.flush_stream(thread_id, s, (!continued).then_some("end_turn"));
        if continued {
            self.settle_unread(thread_id, s, "delivered");
        } else if turn.announced {
            self.emit_custom_event(thread_id, "status_change", json!({ "status": "turn_ended" }));
        }
        self.keep_up(thread_id, s, turn.announced);
    }

    /// Call when a prompt takes the session.
    pub(super) fn prompt_began(&self, s: &mut LiveSession) {
        s.busy = true;
        s.last_activity = Instant::now();
        s.activity.prompted = true;
        s.activity.phase = None;
        s.activity.produced = false;
        s.activity.open_tools.clear();
    }

    /// Call when a prompt has ended and its output is saved.
    pub(super) fn prompt_ended(self: &Arc<Self>, thread_id: &str, s: &mut LiveSession) {
        s.busy = false;
        s.last_activity = Instant::now();
        s.activity.produced = false;
        if s.activity.own_turn.is_none() {
            s.activity.own_turn = s.activity.next_turn.take();
        }
        self.drive(thread_id, s);
    }

    /// Announces the next message. While the agent is in work of its own, the message
    /// waits for the end of that work and stays below its output.
    pub(super) async fn announce_queued(&self, thread_id: &str, id: String) {
        let mut sessions = self.sessions.lock().await;
        let Some(s) = sessions.get_mut(thread_id).filter(|s| s.activity.own_turn.is_some()) else {
            self.emit_custom_event(thread_id, "status_change", json!({ "messageId": id, "status": "delivered" }));
            return;
        };
        self.mark_sent(thread_id, s, id);
        // Without marks nobody would report the end.
        if s.activity.own_turn.as_ref().is_some_and(|turn| turn.marker.is_none()) {
            self.close_own_turn(thread_id, s);
        }
    }

    fn task_began(&self, thread_id: &str, s: &mut LiveSession, update: &Value) {
        let id = update["asyncTaskId"].as_str().unwrap_or("");
        if id.is_empty() || s.activity.tasks.iter().any(|task| task.id == id) {
            return;
        }
        // It no longer holds up the agent.
        if let Some(call) = update["toolCallId"].as_str() {
            s.activity.open_tools.remove(call);
        }
        let text = |key: &str| update[key].as_str().map(str::trim).filter(|v| !v.is_empty());
        let task = ThreadBackgroundTask {
            id: id.to_owned(),
            name: text("name").or(text("description")).unwrap_or("").to_owned(),
            kind: text("taskType").unwrap_or("").to_owned(),
            started_at: now_iso(),
            // Codex is only told about the end when it asks.
            wakes: s.driver == DriverKind::Claude,
            can_stop: update["canStop"] == true,
        };
        self.emit_custom_event(thread_id, "status_change", json!({
            "status": "background_task",
            "taskId": task.id, "name": task.name, "kind": task.kind, "state": "running",
            "toolCallId": update["toolCallId"], "wakes": task.wakes, "canStop": task.can_stop,
        }));
        s.activity.tasks.push(task);
        self.publish_tasks(thread_id, s);
    }

    fn task_ended(&self, thread_id: &str, s: &mut LiveSession, id: &str, state: &str) {
        let is_turn = |turn: &Option<OwnTurn>| turn.as_ref().is_some_and(|t| t.marker.as_deref() == Some(id));
        if is_turn(&s.activity.next_turn) {
            s.activity.next_turn = None;
        } else if is_turn(&s.activity.own_turn) {
            self.close_own_turn(thread_id, s);
        } else if let Some(at) = s.activity.tasks.iter().position(|task| task.id == id) {
            let task = s.activity.tasks.remove(at);
            s.last_activity = Instant::now();
            self.report_task_end(thread_id, &task, state);
            let cause = json!({ "cause": "task", "state": state, "detail": task.name });
            s.activity.ended_task = Some((Instant::now(), cause));
            self.publish_tasks(thread_id, s);
        }
    }

    fn report_task_end(&self, thread_id: &str, task: &ThreadBackgroundTask, state: &str) {
        self.emit_custom_event(thread_id, "status_change", json!({
            "status": "background_task", "taskId": task.id, "state": state, "endedAt": now_iso(),
        }));
    }

    fn publish_tasks(&self, thread_id: &str, s: &LiveSession) {
        self.store.set_background_tasks(thread_id, s.activity.tasks.clone());
        if let Some(thread) = self.store.get_thread(thread_id) {
            self.emit_thread_upsert(thread);
        }
    }

    /// Call for a session that is about to go: its process takes all of this with it.
    pub(super) fn end_activity(&self, thread_id: &str, s: &mut LiveSession) {
        self.settle_unread(thread_id, s, "cancelled");
        for request_id in s.pending_forms.keys() {
            self.set_question(thread_id, request_id, false);
        }
        s.activity.next_turn = None;
        if s.activity.own_turn.take().is_some_and(|turn| turn.announced) {
            self.emit_custom_event(thread_id, "status_change", json!({ "status": "turn_ended" }));
        }
        if !s.activity.tasks.is_empty() {
            for task in std::mem::take(&mut s.activity.tasks) {
                self.report_task_end(thread_id, &task, "stopped");
            }
            self.publish_tasks(thread_id, s);
        }
    }

    pub async fn stop_background_task(&self, thread_id: &str, task_id: &str) -> Result<bool, String> {
        if self.is_handoff(thread_id, task_id) {
            self.skip_notes(thread_id);
            return Ok(true);
        }
        if self.cancel_wait(thread_id, task_id) {
            return Ok(true);
        }
        let (client, session_id) = {
            let sessions = self.sessions.lock().await;
            let Some(s) = sessions.get(thread_id).filter(|s| s.activity.tasks.iter().any(|t| t.id == task_id)) else {
                return Ok(false);
            };
            (s.client.clone(), s.session_id.clone())
        };
        let params = json!({ "sessionId": session_id, "asyncTaskId": task_id });
        let result = client.request("_session/async_task/stop", params, 15_000).await?;
        Ok(result["stopped"] == true)
    }

    fn drive(self: &Arc<Self>, thread_id: &str, s: &mut LiveSession) {
        if s.busy || s.activity.driving || s.activity.own_turn.is_none() {
            return;
        }
        s.activity.driving = true;
        let mgr = self.clone();
        let tid = thread_id.to_owned();
        // `run_queue` can lead back here, so its future has to be erased.
        let task: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
            Box::pin(async move { mgr.drive_own_turn(tid).await });
        tokio::spawn(task);
    }

    /// Owns the conversation while the agent works by itself, as `run_turn_loop` does for prompts.
    async fn drive_own_turn(self: Arc<Self>, thread_id: String) {
        // The prompt before it may still be saving its result.
        loop {
            let mut sessions = self.sessions.lock().await;
            let Some(s) = sessions.get_mut(&thread_id) else { return };
            if s.busy || (s.activity.own_turn.is_none() && !s.activity.produced) {
                s.activity.driving = false;
                return;
            }
            if self.active_turns.lock().insert(thread_id.clone()) {
                break;
            }
            drop(sessions);
            tokio::time::sleep(POLL).await;
        }

        let mut shown = false;
        loop {
            let (steer_ready, show, over) = {
                let mut sessions = self.sessions.lock().await;
                let Some(s) = sessions.get_mut(&thread_id) else {
                    drop(sessions);
                    self.own_turn_lost(&thread_id).await;
                    return;
                };
                let asks = !s.pending_approvals.is_empty() || s.pending_forms.values().any(|form| !form.is_async);
                match &mut s.activity.own_turn {
                    // The agent goes on only after the user has answered.
                    Some(turn) if asks => turn.deadline = Instant::now() + THINKING,
                    Some(turn) if turn.deadline <= Instant::now() => self.close_own_turn(&thread_id, s),
                    _ => {}
                }
                let show = !shown
                    && (s.activity.produced || s.activity.own_turn.as_ref().is_some_and(|turn| turn.announced));
                if show && !asks {
                    self.set_running(&thread_id);
                }
                // Agents take a command only as a prompt of its own, after this work.
                let steer = !asks && self.queued_messages.lock().get(&thread_id).and_then(|queue| queue.first())
                    .is_some_and(|(_, m)| m.mode.as_deref() == Some("steer") && !is_slash_command(&m.content));
                (s.steer_ready.clone(), show, s.activity.own_turn.is_none() || steer)
            };
            if show {
                shown = true;
                self.announce_child_run(&thread_id).await;
            }
            if over {
                break;
            }
            let _ = tokio::time::timeout(POLL, steer_ready.notified()).await;
        }

        let finished = {
            let mut sessions = self.sessions.lock().await;
            sessions.get_mut(&thread_id).and_then(|s| {
                s.activity.driving = false;
                let produced = std::mem::take(&mut s.activity.produced);
                (produced && s.activity.own_turn.is_none())
                    .then(|| strip_agent_notices(&std::mem::take(&mut s.assistant_buffer)))
            })
        };
        let go_on = match finished {
            Some(answer) => self.finish_own_turn(&thread_id, answer).await,
            None => true,
        };
        self.run_queue(&thread_id, go_on).await;
    }

    fn set_running(&self, thread_id: &str) {
        let patch = ThreadPatch { status: Some(ThreadStatus::Running), ..Default::default() };
        if let Some(thread) = self.store.update_thread(thread_id, patch) {
            self.emit_thread_upsert(thread);
        }
    }

    /// Returns false when the work failed, and with it whatever waits for its end.
    async fn finish_own_turn(self: &Arc<Self>, thread_id: &str, answer: String) -> bool {
        let Some(thread) = self.store.get_thread(thread_id) else { return false };
        if let Some(notice) = trailing_quota_notice(&answer) {
            self.fail_turn(thread_id, notice, Some("rate_limit")).await;
            self.notify_parent_thread(&thread, "error", notice).await;
            return false;
        }
        let dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
        let diff = self.git.get_diff_summary(dir, thread.base_commit.as_deref()).await;
        let known = diff.source != "unavailable";
        let queued = self.queued_messages.lock().get(thread_id).is_some_and(|queue| !queue.is_empty());
        let patch = ThreadPatch {
            status: Some(if queued { ThreadStatus::Running } else { ThreadStatus::Idle }),
            unread: Some(!queued),
            diff_added: known.then_some(diff.added),
            diff_removed: known.then_some(diff.removed),
            ..Default::default()
        };
        if let Some(updated) = self.store.update_thread(thread_id, patch) {
            self.emit_thread_upsert(updated.clone());
            if !queued {
                let summary = if answer.trim().is_empty() { "Finished" } else { answer.as_str() };
                self.notify_parent_thread(&updated, "completed", summary).await;
            }
        }
        true
    }

    /// The session ended in the middle of the agent's own work.
    async fn own_turn_lost(self: &Arc<Self>, thread_id: &str) {
        let stopped = self.stopped_threads.lock().remove(thread_id);
        {
            let mut active = self.active_turns.lock();
            self.cancel_waiting(thread_id);
            active.remove(thread_id);
        }
        if let Some(thread) = self.store.get_thread(thread_id).filter(|_| !stopped) {
            let reason = "代理程式已關閉，這次工作沒有完成";
            self.fail_turn(thread_id, reason, None).await;
            self.notify_parent_thread(&thread, "error", reason).await;
        }
        self.idle_changed.notify_one();
    }
}

impl Activity {
    /// Why the agent goes on, as far as its last reports tell.
    fn recent_cause(&self) -> Value {
        match &self.ended_task {
            Some((at, cause)) if at.elapsed() < CONSEQUENCE => cause.clone(),
            _ => json!({ "cause": "agent" }),
        }
    }

    /// The process still has something to do, although no prompt is open.
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.own_turn.is_none() && self.next_turn.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_cause_of_a_turn() {
        let cause = |text: &str| {
            let cause = cause_from(text);
            [cause["cause"].clone(), cause["state"].clone(), cause["detail"].clone()]
        };
        assert_eq!(
            cause(r#"Background command "Run "all" tests" completed (exit code 0)"#),
            [json!("task"), json!("completed"), json!(r#"Run "all" tests"#)]
        );
        assert_eq!(
            cause(r#"Background command "CI" completed (exit code 2)"#),
            [json!("task"), json!("failed"), json!("CI")]
        );
        assert_eq!(cause(r#"Monitor event: "log""#), [json!("task"), json!("running"), json!("log")]);
        assert_eq!(cause("Scheduled prompt"), [json!("agent"), Value::Null, json!("Scheduled prompt")]);
        assert_eq!(cause(""), [json!("agent"), Value::Null, Value::Null]);
    }
}

/// The files of a `SendUserFile` call that are really there, by full path.
fn sent_files(asked: &Value, root: &Path) -> Option<Value> {
    let files: Vec<Value> = asked["files"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|file| root.join(file))
        .filter(|path| path.is_file())
        .map(|path| json!({ "path": path.to_string_lossy().replace('\\', "/") }))
        .collect();
    (!files.is_empty()).then(|| json!({ "files": files, "caption": asked["caption"].as_str().unwrap_or("").trim() }))
}

#[test]
fn only_files_that_exist_are_shown_as_sent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    let sent = sent_files(&json!({ "files": ["a.png", "gone.pdf"], "caption": " here " }), dir.path()).unwrap();
    assert_eq!(sent["files"].as_array().unwrap().len(), 1);
    assert!(sent["files"][0]["path"].as_str().unwrap().ends_with("/a.png"));
    assert_eq!(sent["caption"], "here");
    assert!(sent_files(&json!({ "files": ["gone.pdf"] }), dir.path()).is_none());
    assert!(sent_files(&Value::Null, dir.path()).is_none());
}
