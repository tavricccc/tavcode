//! Wakes agents when something they wait for has happened, so that they need not ask for it.

use super::*;
use crate::ci;
use crate::db::agent_sessions::Speaker;
use crate::db::waits::{Successor, Wait, WaitFor};
use std::time::{Duration as Pause, Instant};

/// Between two steps of its work an agent can look finished for a moment.
const SETTLE: Pause = Pause::from_secs(4);
/// Workflows can start late, or not at all.
const NO_RUNS_AFTER: i64 = 10 * 60;
const REPLY_CHARS: usize = 2_000;

/// How a conversation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ending {
    Completed,
    Error,
    Stopped,
}

impl Ending {
    fn as_str(self) -> &'static str {
        match self {
            Ending::Completed => "completed",
            Ending::Error => "failed",
            Ending::Stopped => "stopped",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Ending::Completed => "已完成",
            Ending::Error => "執行失敗",
            Ending::Stopped => "已停止",
        }
    }
}

/// What the looks at a wait so far have shown. Lost with a restart, which only costs another look.
#[derive(Default)]
pub(super) struct Looks {
    /// Since when a conversation looks finished, and its last event then.
    ended: HashMap<String, (Instant, i64)>,
    /// Waits whose runs were all over at the last look, without a failure.
    settled: HashSet<String>,
}

/// What GitHub said about a wait.
pub struct CiAnswer {
    wait: Wait,
    verdict: Option<ci::Verdict>,
    text: String,
}

fn is_over(expires_at: &Option<String>) -> bool {
    expires_at.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok()).is_some_and(|at| at <= Utc::now())
}

fn age_secs(wait: &Wait) -> i64 {
    DateTime::parse_from_rfc3339(&wait.created_at).map_or(0, |at| (Utc::now() - at.to_utc()).num_seconds())
}

pub fn short_commit(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub(super) fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

impl SessionManager {
    /// Shows the waits of the last run again.
    pub(super) fn restore_waits(&self) {
        for wait in self.store.list_waits() {
            self.store.add_own_task(&wait.thread_id, self.wait_task(&wait));
        }
    }

    fn wait_task(&self, wait: &Wait) -> ThreadBackgroundTask {
        let name = match &wait.what {
            WaitFor::Thread { thread_id, .. } => {
                let title = self.store.get_thread(thread_id).map_or_else(|| thread_id.clone(), |t| t.title);
                format!("等「{title}」結束")
            }
            WaitFor::Ci { commit, .. } => format!("GitHub CI {}", short_commit(commit)),
            WaitFor::OwnEnd(next) => {
                let name = self.instances.get(&next.instance_id).map_or_else(|| next.instance_id.clone(), |i| i.display_name);
                format!("結束後通知 {name}")
            }
        };
        ThreadBackgroundTask {
            id: wait.id.clone(),
            name,
            kind: if matches!(wait.what, WaitFor::Ci { .. }) { "wait_ci" } else { "wait" }.into(),
            started_at: wait.created_at.clone(),
            wakes: !matches!(wait.what, WaitFor::OwnEnd(_)),
            can_stop: true,
        }
    }

    pub fn add_wait(&self, thread_id: &str, what: WaitFor, expires_at: Option<String>) -> Result<Wait, String> {
        if let WaitFor::Thread { thread_id: target, .. } = &what {
            self.check_wait_can_end(thread_id, target)?;
        }
        let wait = self.store.add_wait(thread_id, what, expires_at)?;
        self.own_task_began(thread_id, self.wait_task(&wait));
        Ok(wait)
    }

    /// Two conversations that wait for each other would never go on.
    fn check_wait_can_end(&self, waiting: &str, target: &str) -> Result<(), String> {
        if waiting == target {
            return Err("A conversation cannot wait for itself. notify_on_finish acts on its end.".into());
        }
        let parents = |id: &str| {
            let mut chain = Vec::new();
            let mut next = self.store.get_thread(id).and_then(|t| t.parent_thread_id);
            while let Some(parent) = next.filter(|p| !chain.contains(p)) {
                next = self.store.get_thread(&parent).and_then(|t| t.parent_thread_id);
                chain.push(parent);
            }
            chain
        };
        if parents(target).iter().any(|id| id == waiting) {
            return Err("Subagents report on their own when they finish. End your turn; no wait is needed.".into());
        }
        if parents(waiting).iter().any(|id| id == target) {
            return Err("That conversation waits for this subagent, so it cannot finish first.".into());
        }
        let waits = self.store.list_waits();
        let (mut open, mut seen) = (vec![target.to_owned()], HashSet::new());
        while let Some(id) = open.pop() {
            if id == waiting {
                return Err("That conversation already waits for this one.".into());
            }
            if seen.insert(id.clone()) {
                open.extend(waits.iter().filter(|w| w.thread_id == id).filter_map(|w| match &w.what {
                    WaitFor::Thread { thread_id, .. } => Some(thread_id.clone()),
                    _ => None,
                }));
            }
        }
        Ok(())
    }

    pub fn cancel_wait(&self, thread_id: &str, wait_id: &str) -> bool {
        let known = self.store.list_waits().iter().any(|w| w.id == wait_id && w.thread_id == thread_id);
        let cancelled = known && self.store.remove_wait(wait_id);
        if cancelled {
            self.own_task_ended(thread_id, wait_id, "cancelled");
        }
        cancelled
    }

    /// The user stopped the conversation, so nothing of it may start again by itself.
    pub(super) fn cancel_waits(&self, thread_id: &str) {
        for wait in self.store.list_waits().iter().filter(|w| w.thread_id == thread_id) {
            self.cancel_wait(thread_id, &wait.id);
        }
    }

    /// How the conversation ended. `None` while anything in it can still go on by itself.
    pub fn ending(&self, thread: &Thread) -> Option<Ending> {
        // What the user stopped stays paused until they want it back.
        let given_up = |r: &ThreadAutoResume| thread.status == ThreadStatus::Stopped && r.automatic == Some(false);
        let resumes = thread.auto_resume.as_ref()
            .is_some_and(|r| r.provider_instance_id == thread.provider_instance_id && !given_up(r));
        let queued = self.queued_messages.lock().get(&thread.id).is_some_and(|q| !q.is_empty());
        if resumes
            || queued
            || self.has_open_secret(&thread.id)
            || thread.active_subagents > 0
            || self.active_turns.lock().contains(&thread.id)
            || self.store.agent_tasks(&thread.id).iter().any(|task| task.wakes)
            || self.store.list_waits().iter().any(|w| w.thread_id == thread.id && !matches!(w.what, WaitFor::OwnEnd(_)))
        {
            return None;
        }
        match thread.status {
            ThreadStatus::Idle => Some(Ending::Completed),
            ThreadStatus::Error => Some(Ending::Error),
            ThreadStatus::Stopped => Some(Ending::Stopped),
            _ => None,
        }
    }

    /// The last reply, or why there is none.
    pub fn last_words(&self, thread_id: &str, ending: Ending) -> String {
        let last_of = |kind: &str, field: &str| {
            self.store.last_event_text(thread_id, kind, field).filter(|text| !text.trim().is_empty())
        };
        let reply = self
            .store
            .spoken_after(thread_id, 0, &HashSet::new())
            .into_iter()
            .rev()
            .find(|m| m.speaker == Speaker::Agent)
            .map(|m| m.text);
        let reason = match ending {
            Ending::Completed => None,
            Ending::Error => last_of("error", "message"),
            Ending::Stopped => last_of("status_change", "reason"),
        };
        let mut out = String::new();
        if let Some(reason) = reason {
            out.push_str(&format!("Reason: {}\n", shorten(&reason, 500)));
        }
        out.push_str(&match reply {
            Some(text) => format!("Last reply:\n{}", shorten(&text, REPLY_CHARS)),
            None => "It gave no reply.".into(),
        });
        out
    }

    /// Looks at everything that this device can tell without asking GitHub.
    pub async fn check_waits(self: &Arc<Self>) {
        let mut looks = self.looks.lock().await;
        let waits = self.store.list_waits();
        looks.ended.retain(|id, _| waits.iter().any(|w| match &w.what {
            WaitFor::Thread { thread_id, .. } => thread_id == id,
            WaitFor::OwnEnd(_) => &w.thread_id == id,
            WaitFor::Ci { .. } => false,
        }));
        for mut wait in waits {
            let Some(owner) = self.store.get_thread(&wait.thread_id) else { continue };
            if !self.can_be_woken(&owner) {
                continue;
            }
            let expired = is_over(&wait.expires_at);
            match wait.what.clone() {
                WaitFor::Thread { thread_id, told_about_question } => {
                    let Some(target) = self.store.get_thread(&thread_id) else {
                        self.wake(&wait, "failed", "等待的對話已刪除",
                            &format!("Conversation {thread_id} was deleted before it finished.")).await;
                        continue;
                    };
                    if let Some(ending) = self.settled_ending(&mut looks, &target) {
                        self.wake(&wait, ending.as_str(), &format!("「{}」{}", target.title, ending.label()), &format!(
                            "Conversation {thread_id} \"{}\" {}.\n{}\n\n(thread_send reaches it. Read more with thread_read only when needed.)",
                            target.title, ending.as_str(), self.last_words(&thread_id, ending),
                        )).await;
                    } else if expired {
                        self.wake(&wait, "failed", &format!("等「{}」已逾時", target.title), &format!(
                            "The wait for conversation {thread_id} \"{}\" timed out. Its status is {}. It is no longer watched.",
                            target.title, target.status.as_str(),
                        )).await;
                    } else if target.status == ThreadStatus::NeedsApproval && !told_about_question {
                        wait.what = WaitFor::Thread { thread_id: thread_id.clone(), told_about_question: true };
                        self.store.update_wait(&wait);
                        self.tell(&wait.thread_id, &format!("「{}」正在等你核准", target.title), &format!(
                            "[Wait {}]: Conversation {thread_id} \"{}\" cannot go on until the user approves something there. \
                             Tell the user in one sentence, then end your turn. The wait goes on.",
                            wait.id, target.title,
                        )).await;
                    }
                }
                WaitFor::OwnEnd(next) => {
                    if let Some(ending) = self.settled_ending(&mut looks, &owner) {
                        self.start_successor(&wait, &owner, &next, ending).await;
                    }
                }
                WaitFor::Ci { commit, .. } if expired => {
                    let short = short_commit(&commit);
                    self.wake(&wait, "failed", &format!("等 GitHub CI {short} 已逾時"), &format!(
                        "The wait for the GitHub Actions runs of {commit} timed out. They are no longer watched.",
                    )).await;
                }
                WaitFor::Ci { .. } => {}
            }
        }
    }

    /// A conversation that waits for its quota gets the news after that.
    fn can_be_woken(&self, owner: &Thread) -> bool {
        owner.auto_resume.is_none()
    }

    fn settled_ending(&self, looks: &mut Looks, thread: &Thread) -> Option<Ending> {
        let Some(ending) = self.ending(thread) else {
            looks.ended.remove(&thread.id);
            return None;
        };
        let seq = self.store.get_latest_event_seq(&thread.id);
        let since = looks.ended.entry(thread.id.clone()).or_insert((Instant::now(), seq));
        if since.1 != seq {
            *since = (Instant::now(), seq);
        }
        (since.0.elapsed() >= SETTLE).then_some(ending)
    }

    /// Ends a wait and tells its agent.
    async fn wake(self: &Arc<Self>, wait: &Wait, state: &str, notice: &str, message: &str) {
        if self.store.remove_wait(&wait.id) {
            self.own_task_ended(&wait.thread_id, &wait.id, state);
            self.tell(&wait.thread_id, notice, &format!("[Wait {} is over]: {message}", wait.id)).await;
        }
    }

    /// The agent gets the message. The user sees it too, in place of the notice.
    pub(super) async fn tell(self: &Arc<Self>, thread_id: &str, notice: &str, message: &str) {
        self.emit_custom_event(thread_id, "system_notice", json!({ "content": notice, "reason": "wait", "message": message }));
        let input = SendMessageInput {
            content: message.to_owned(),
            expected_selection: None,
            attachments: None,
            model: None,
            thinking_level: None,
            runtime_mode: None,
            provider_instance_id: None,
            mode: Some("queue".into()),
        };
        // Clients leave messages of this source out: the notice has it already.
        if let Err(e) = self.send_message_with_source(thread_id, input, Some("subagent")).await {
            eprintln!("[waits] could not wake {thread_id}: {e}");
        }
    }

    async fn start_successor(self: &Arc<Self>, wait: &Wait, owner: &Thread, next: &Successor, ending: Ending) {
        if !self.store.remove_wait(&wait.id) {
            return;
        }
        let request = match (&next.error_message, ending) {
            (_, Ending::Completed) | (None, _) => &next.message,
            (Some(message), _) => message,
        };
        let prompt = format!(
            "{request}\n\n---\nFrom conversation {} \"{}\" ({}), which {}.\n{}\n\n\
             (To answer or ask it, use thread_send with that id. Read more of it with thread_read only when needed.)",
            owner.id, owner.title, owner.provider_instance_name, ending.as_str(), self.last_words(&owner.id, ending),
        );
        let title = next.title.clone().unwrap_or_else(|| shorten(request.trim(), 48));
        let created = self.create_thread(CreateThreadInput {
            environment_id: None,
            project_id: owner.project_id.clone(),
            parent_thread_id: None,
            title: Some(title.clone()),
            // The same files, also when they are in a worktree.
            cwd: owner.worktree_path.clone().unwrap_or_else(|| owner.cwd.clone()),
            isolation: None,
            provider_instance_id: next.instance_id.clone(),
            model: next.model.clone(),
            thinking_level: next.thinking_level,
            // The user may have lowered the permissions since.
            runtime_mode: Some(next.runtime_mode.min(owner.runtime_mode)),
            initial_prompt: Some(prompt),
            attachments: None,
            auto_pull: None,
        }, None)
        .await;
        let (state, notice) = match &created {
            Ok(thread) => ("completed", format!("已開新對話「{title}」通知 {}", thread.provider_instance_name)),
            Err(e) => ("failed", format!("結束後的通知沒有送出：{e}")),
        };
        self.own_task_ended(&owner.id, &wait.id, state);
        self.emit_custom_event(&owner.id, "system_notice", json!({
            "content": notice, "reason": "wait", "threadId": created.ok().map(|t| t.id),
        }));
    }

    /// Asks GitHub about every wait for a commit. Takes a while and changes nothing.
    pub async fn ask_github(&self) -> Vec<CiAnswer> {
        // The answer has no use yet for a conversation that waits for its quota.
        let waits = self.store.list_waits().into_iter().filter(|wait| {
            self.store.get_thread(&wait.thread_id).is_some_and(|owner| owner.auto_resume.is_none())
        });
        let mut answers = Vec::new();
        for wait in waits {
            let WaitFor::Ci { dir, commit } = wait.what.clone() else { continue };
            let dir = Path::new(&dir);
            let answer = match ci::runs_of(dir, &commit).await {
                Ok(runs) => {
                    let verdict = ci::verdict(&runs);
                    let mut text = ci::summary(&runs);
                    if verdict == ci::Verdict::Failed {
                        text.push_str(&ci::failure_logs(dir, &runs).await);
                    }
                    CiAnswer { wait, verdict: Some(verdict), text }
                }
                // The network may be back at the next look. The time limit ends this otherwise.
                Err(text) => {
                    eprintln!("[waits] {}: {text}", wait.id);
                    CiAnswer { wait, verdict: None, text }
                }
            };
            answers.push(answer);
        }
        answers
    }

    pub async fn act_on_ci(self: &Arc<Self>, answers: Vec<CiAnswer>) {
        let mut looks = self.looks.lock().await;
        for CiAnswer { wait, verdict, text } in answers {
            let WaitFor::Ci { commit, .. } = &wait.what else { continue };
            let Some(owner) = self.store.get_thread(&wait.thread_id) else { continue };
            if !self.can_be_woken(&owner) {
                continue;
            }
            let short = short_commit(commit);
            let settled = matches!(verdict, Some(ci::Verdict::Passed | ci::Verdict::Cancelled));
            // A workflow that starts after another one, or again, shows only at a later look.
            let settled_before = if settled { !looks.settled.insert(wait.id.clone()) } else { looks.settled.remove(&wait.id) };
            match verdict {
                Some(ci::Verdict::Passed) if settled_before => {
                    looks.settled.remove(&wait.id);
                    self.wake(&wait, "completed", &format!("GitHub CI {short} 全部通過"), &format!(
                        "All GitHub Actions runs of {commit} passed.\n{text}",
                    )).await;
                }
                Some(ci::Verdict::Cancelled) if settled_before => {
                    looks.settled.remove(&wait.id);
                    self.wake(&wait, "cancelled", &format!("GitHub CI {short} 有流程被取消"), &format!(
                        "No GitHub Actions run of {commit} failed, but at least one was cancelled, so not everything was checked.\n{text}",
                    )).await;
                }
                Some(ci::Verdict::Failed) => {
                    self.wake(&wait, "failed", &format!("GitHub CI {short} 失敗"), &format!(
                        "GitHub Actions failed for {commit}. Runs that still go on are no longer watched.\n{text}",
                    )).await;
                }
                Some(ci::Verdict::NoRuns) if age_secs(&wait) >= NO_RUNS_AFTER => {
                    self.wake(&wait, "failed", &format!("GitHub 上沒有 {short} 的 CI"), &format!(
                        "GitHub shows no Actions runs for {commit} after 10 minutes. Was it pushed, and does a workflow match it?",
                    )).await;
                }
                _ => {}
            }
        }
    }
}
