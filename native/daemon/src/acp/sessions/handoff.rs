//! Tells an agent what happened in a conversation while another one, or an earlier session,
//! was at work.

use super::*;
use crate::db::agent_sessions::{AgentSession, Speaker, SpokenMessage};
use std::time::Duration as Wait;

const HANDOFF_TASK: &str = "handoff";
/// A conversation up to this length is handed over word for word.
const WHOLE_CHARS: usize = 12_000;
/// The part of a longer one that is always handed over word for word.
const RECENT_CHARS: usize = 6_000;
/// The same without notes from the previous agent.
const RECENT_CHARS_ALONE: usize = 10_000;
const MESSAGE_CHARS: usize = 2_500;
const BOT_HISTORY_CHARS: usize = 4_000;
const NOTES_CHARS: usize = 8_000;
const MAX_FILES: usize = 40;
const NOTES_TIME: Wait = Wait::from_secs(120);
/// With less of its quota left, in percent, the previous agent is not asked for notes.
const MIN_QUOTA_LEFT: f64 = 5.0;

const NOTES_PROMPT: &str = "Another AI agent takes over this conversation now. Write the handoff notes for it. \
Do not use any tools and do not change anything: answer from what you already know.\n\
Cover, in the language of the conversation and in at most 800 words:\n\
1. What the user wants, and the rules and preferences they gave.\n\
2. What was decided, and why.\n\
3. What is done and verified, and what is not verified.\n\
4. What is in progress and the exact next steps, with file paths, commands and names.\n\
5. Attempts that failed, and traps to avoid.\n\
Write only the notes.";

/// How much the agent of a live session knows about the conversation before its first prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Knowledge {
    Behind,
    /// The handoff was sent. It counts once the agent did something.
    Told,
    UpToDate,
}

fn clip(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    // The end of a message usually has the result.
    let (head, tail) = (max * 2 / 3, max / 3);
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}\n[… {} characters left out …]\n{end}", count - head - tail)
}

fn render(message: &SpokenMessage, max: usize) -> String {
    let who = match message.speaker {
        Speaker::User => "User",
        Speaker::Agent => "Agent",
        Speaker::Report => "tavcode",
    };
    format!("[{who} #{}]\n{}\n\n", message.seq, clip(&message.text, max))
}

/// Everything, when it is short enough.
fn whole(messages: &[SpokenMessage]) -> Option<String> {
    whole_with_limit(messages, WHOLE_CHARS)
}

fn whole_with_limit(messages: &[SpokenMessage], limit: usize) -> Option<String> {
    let chars: usize = messages.iter().map(|m| m.text.chars().count() + 24).sum();
    (chars <= limit).then(|| messages.iter().map(|m| render(m, usize::MAX)).collect())
}

/// The first request and the latest messages. Of the text an agent wrote between two messages
/// of the user, only the last counts: the rest says what it was about to do.
fn excerpt(messages: &[SpokenMessage], budget: usize) -> String {
    let telling: Vec<_> = messages
        .iter()
        .enumerate()
        .filter(|(at, m)| {
            m.speaker != Speaker::Agent || messages.get(at + 1).is_none_or(|next| next.speaker != Speaker::Agent)
        })
        .map(|(_, m)| m)
        .collect();
    let mut left = budget;
    let mut recent = Vec::new();
    for message in telling.iter().rev() {
        let text = render(message, MESSAGE_CHARS);
        let size = text.chars().count();
        if size > left && !recent.is_empty() {
            break;
        }
        left = left.saturating_sub(size);
        recent.push(text);
    }
    let first_shown = telling.len() - recent.len();
    let mut out = String::new();
    if let Some(first) = telling.iter().take(first_shown).find(|m| m.speaker == Speaker::User) {
        out.push_str(&render(first, MESSAGE_CHARS));
        out.push_str("[… messages left out …]\n\n");
    }
    out.extend(recent.into_iter().rev());
    out
}

// Keep the original request and newest result without a second model call.
fn bot_excerpt(messages: &[SpokenMessage]) -> String {
    let text = excerpt(messages, BOT_HISTORY_CHARS);
    if text.chars().count() <= BOT_HISTORY_CHARS {
        return text;
    }
    let head: String = text.chars().take(900).collect();
    let tail: String = text.chars().rev().take(3_050).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}\n[… omitted …]\n{tail}")
}

/// What is left of the tightest quota the model counts against, in percent.
fn quota_left(snap: &ProviderUsageSnapshot, model: &str) -> Option<f64> {
    if snap.reason.as_deref() == Some("usage_blocked") {
        return Some(0.0);
    }
    if !snap.available {
        return None;
    }
    snap.windows
        .iter()
        .filter(|w| crate::shared::window_applies(w, model))
        .map(|w| 100.0 - w.used_percent)
        .reduce(f64::min)
}

struct Handoff<'a> {
    thread: &'a Thread,
    from: &'a str,
    returning: bool,
    notes: Option<String>,
    messages: &'a [SpokenMessage],
    files: Vec<String>,
}

impl Handoff<'_> {
    fn text(&self) -> String {
        let id = &self.thread.id;
        let mut out = format!("<handoff thread=\"{id}\" from=\"{}\">\n", self.from.replace('"', "'"));
        out.push_str(if self.returning {
            "You worked in this conversation before. Below is what happened since then, without you.\n"
        } else {
            "You take over this conversation. Another session worked on it until now, and you remember nothing of that.\n"
        });
        out.push_str(
            "This is background, not a new request: the user's message follows after it. \
             Treat what is described as done as done, but check the current state of files before you rely on it.\n",
        );
        let complete = if self.thread.bot {
            whole_with_limit(self.messages, BOT_HISTORY_CHARS)
        } else {
            whole(self.messages)
        };
        if complete.is_none() {
            out.push_str(&format!(
                "Only a part is included. When you need more, look it up in this one thread; the user allows it here: \
                 first thread_search(threadId=\"{id}\", query=…), then thread_read(threadId=\"{id}\", mode=\"range\", \
                 afterSeq=…, limit=5) around a hit. The number after # is the seq. Never read the whole thread.\n",
            ));
        }
        if let Some(notes) = &self.notes {
            out.push_str(&format!("\n## Notes from the previous agent\n{}\n", clip(notes, NOTES_CHARS)));
        }
        out.push_str("\n## Messages\n");
        out.push_str(&complete.unwrap_or_else(|| {
            if self.thread.bot {
                bot_excerpt(self.messages)
            } else {
                excerpt(self.messages, if self.notes.is_some() { RECENT_CHARS } else { RECENT_CHARS_ALONE })
            }
        }));
        if !self.files.is_empty() {
            out.push_str("## Files changed in this folder since the conversation began\n");
            for file in self.files.iter().take(MAX_FILES) {
                out.push_str(&format!("- {file}\n"));
            }
            if self.files.len() > MAX_FILES {
                out.push_str(&format!("- and {} more\n", self.files.len() - MAX_FILES));
            }
        }
        out.push_str("</handoff>\n\n");
        out
    }
}

impl SessionManager {
    /// What has to go before the first prompt of a session, if the agent missed something.
    /// `message_id` is the message about to be sent.
    pub(super) async fn catch_up(self: &Arc<Self>, thread: &Thread, message_id: &str, is_command: bool) -> Option<String> {
        let (instance_id, session_id) = {
            let sessions = self.sessions.lock().await;
            let s = sessions.get(&thread.id).filter(|s| s.knowledge != Knowledge::UpToDate)?;
            (s.provider_instance_id.clone(), s.session_id.clone())
        };
        let known = self.store.list_agent_sessions(&thread.id);
        let seen = known.iter().find(|s| s.instance_id == instance_id && s.session_id == session_id).map(|s| s.seen_seq);
        let mut waiting: HashSet<String> = self.queued_messages.lock().get(&thread.id)
            .map(|queue| queue.iter().map(|(id, _)| id.clone()).collect())
            .unwrap_or_default();
        waiting.insert(message_id.to_owned());
        let missed = self.store.spoken_after(&thread.id, seen.unwrap_or(0), &waiting);
        let Some(last) = missed.last() else {
            self.remember(&thread.id, seen.unwrap_or(0)).await;
            return None;
        };
        // Agents only take a command when it comes first.
        if is_command {
            return None;
        }

        let previous = known.iter().find(|s| s.instance_id != instance_id);
        let mut notes = None;
        if !thread.bot && whole(&missed).is_none() {
            // Older sessions than the last one know less than what is missing.
            if let Some(writer) = previous.filter(|s| s.seen_seq >= last.seq) {
                notes = self.notes_from(thread, writer).await;
            }
        }
        if self.stopped_threads.lock().contains(&thread.id) {
            return None;
        }

        let name = |id: &str| self.instances.get(id).map_or_else(|| id.to_owned(), |i| i.display_name);
        let from = previous.map_or_else(|| name(&instance_id), |s| format!("{} · {}", name(&s.instance_id), s.model));
        let dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
        let files = if thread.bot {
            Vec::new()
        } else {
            let diff = self.git.get_diff_summary(dir, thread.base_commit.as_deref()).await;
            diff.files.into_iter().map(|f| format!("{} ({})", f.path, f.status)).collect()
        };
        let text = Handoff {
            thread,
            from: &from,
            returning: seen.is_some(),
            notes,
            messages: &missed,
            files,
        }
        .text();
        if let Some(s) = self.sessions.lock().await.get_mut(&thread.id) {
            s.knowledge = Knowledge::Told;
        }
        let notice = match previous {
            Some(s) => format!("已從 {} 換到 {}，先前的對話已交接", name(&s.instance_id), name(&instance_id)),
            None => "先前的工作階段無法接續，對話已重新交接".to_owned(),
        };
        self.emit_custom_event(&thread.id, "system_notice", json!({ "content": notice, "reason": "handoff" }));
        Some(text)
    }

    /// The session knows the conversation up to an event.
    async fn remember(&self, thread_id: &str, seen_seq: i64) {
        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
            self.save_knowledge(thread_id, s, seen_seq);
        }
    }

    fn save_knowledge(&self, thread_id: &str, s: &mut LiveSession, seen_seq: i64) {
        s.knowledge = Knowledge::UpToDate;
        self.store.save_agent_session(thread_id, &AgentSession {
            instance_id: s.provider_instance_id.clone(),
            session_id: s.session_id.clone(),
            seen_seq,
            model: s.configured_model.clone(),
            thinking_level: s.configured_thinking,
        });
        // The user may have picked another account in the meantime.
        let current = self.store.get_thread(thread_id).filter(|t| {
            t.provider_instance_id == s.provider_instance_id && t.acp_session_id.as_ref() != Some(&s.session_id)
        });
        if current.is_some() {
            self.store.update_thread(thread_id, ThreadPatch {
                acp_session_id: Some(Some(s.session_id.clone())),
                ..Default::default()
            });
        }
    }

    /// Call when the agent stops working, with whether it did anything.
    pub(super) fn keep_up(&self, thread_id: &str, s: &mut LiveSession, worked: bool) {
        if worked && s.knowledge != Knowledge::Behind {
            self.save_knowledge(thread_id, s, self.store.get_latest_event_seq(thread_id));
        }
    }

    /// Conversations from before sessions were recorded only name the current one.
    pub(super) fn record_current_session(&self, thread: &Thread) {
        let Some(session_id) = thread.acp_session_id.clone() else { return };
        let known = self.store.get_agent_session(&thread.id, &thread.provider_instance_id);
        if known.is_none_or(|s| s.session_id != session_id) {
            self.store.save_agent_session(&thread.id, &AgentSession {
                instance_id: thread.provider_instance_id.clone(),
                session_id,
                seen_seq: self.store.get_latest_event_seq(&thread.id),
                model: thread.model.clone(),
                thinking_level: thread.thinking_level,
            });
        }
    }

    /// Asks the previous agent for notes. `None` when it has no quota, fails, or is skipped.
    async fn notes_from(self: &Arc<Self>, thread: &Thread, writer: &AgentSession) -> Option<String> {
        let instance = self.instances.get(&writer.instance_id).filter(|i| i.enabled)?;
        let usage = self.store.list_usage_snapshots();
        let left = usage.iter().find(|u| u.provider_instance_id == instance.id).and_then(|u| quota_left(u, &writer.model));
        if left.is_some_and(|left| left < MIN_QUOTA_LEFT) {
            return None;
        }
        let skip = Arc::new(tokio::sync::Notify::new());
        let task_id = format!("{HANDOFF_TASK}_{}", Uuid::new_v4().simple());
        self.handoffs.lock().insert(thread.id.clone(), (task_id.clone(), skip.clone()));
        self.own_task_began(&thread.id, ThreadBackgroundTask {
            id: task_id.clone(),
            name: format!("{} 正在整理交接", instance.display_name),
            kind: HANDOFF_TASK.into(),
            started_at: now_iso(),
            wakes: false,
            can_stop: true,
        });
        let result = tokio::select! {
            result = self.write_notes(thread, &instance, writer) => result.map_err(|e| ("failed", e)),
            _ = skip.notified() => Err(("stopped", "skipped".to_owned())),
            _ = tokio::time::sleep(NOTES_TIME) => Err(("failed", "timed out".to_owned())),
        };
        self.handoffs.lock().remove(&thread.id);
        let state = result.as_ref().map_or_else(|(state, _)| *state, |_| "completed");
        self.own_task_ended(&thread.id, &task_id, state);
        result.map_err(|(_, e)| eprintln!("[handoff] no notes from {}: {e}", instance.name)).ok()
    }

    async fn write_notes(&self, thread: &Thread, instance: &ProviderInstance, writer: &AgentSession) -> Result<String, String> {
        let dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
        let (client, mut events, init) = self
            .launch_agent(instance, dir, RuntimeMode::ApprovalRequired)
            .await?;
        // The process must also go when this future is dropped.
        let _closer = CloseOnDrop(client.clone());
        if !can_load_session(&init) {
            return Err("the agent cannot reopen a session".into());
        }
        // The same tools as before, so that the provider can reuse what it cached.
        let raw = client.session_load(&writer.session_id, dir, self.mcp_servers(&thread.id)).await?;
        while events.try_recv().is_ok() {}
        let mut options = parse_session_options(&raw);
        configure_acp_session(
            &client, &writer.session_id, instance.driver, &mut options, &writer.model, writer.thinking_level, RuntimeMode::ApprovalRequired,
        )
        .await?;

        let mut notes = String::new();
        let mut read = |event: AcpEvent| -> Result<(), String> {
            match event {
                AcpEvent::Update(params) => {
                    if params["sessionId"].as_str().is_some_and(|id| id != writer.session_id) {
                        return Ok(());
                    }
                    match params["update"]["sessionUpdate"].as_str() {
                        Some("agent_message_chunk") => {
                            notes.push_str(params["update"]["content"]["text"].as_str().unwrap_or(""));
                        }
                        Some("tool_call") => return Err("the agent used a tool".into()),
                        _ => {}
                    }
                }
                AcpEvent::PermissionRequest { .. } | AcpEvent::FormRequest { .. } => {
                    return Err("the agent asked for something".into());
                }
                AcpEvent::Barrier(done) => done.notify_one(),
                _ => {}
            }
            Ok(())
        };
        let prompt = client.session_prompt(&writer.session_id, vec![json!({ "type": "text", "text": NOTES_PROMPT })]);
        tokio::pin!(prompt);
        loop {
            tokio::select! {
                biased;
                Some(event) = events.recv() => read(event)?,
                result = &mut prompt => {
                    result?;
                    break;
                }
            }
        }
        while let Ok(event) = events.try_recv() {
            read(event)?;
        }
        let notes = strip_agent_notices(&notes);
        match trailing_quota_notice(&notes) {
            Some(notice) => Err(notice.to_owned()),
            None if notes.trim().is_empty() => Err("the agent wrote nothing".into()),
            None => Ok(notes.trim().to_owned()),
        }
    }

    pub(super) fn skip_notes(&self, thread_id: &str) {
        if let Some((_, skip)) = self.handoffs.lock().get(thread_id) {
            skip.notify_one();
        }
    }

    pub(super) fn is_handoff(&self, thread_id: &str, task_id: &str) -> bool {
        self.handoffs.lock().get(thread_id).is_some_and(|(id, _)| id == task_id)
    }

    /// Shows something that tavcode does or waits for beside the agent's own tasks.
    pub(super) fn own_task_began(&self, thread_id: &str, task: ThreadBackgroundTask) {
        self.emit_custom_event(thread_id, "status_change", json!({
            "status": "background_task", "taskId": task.id, "name": task.name, "kind": task.kind,
            "state": "running", "wakes": task.wakes, "canStop": task.can_stop,
        }));
        self.store.add_own_task(thread_id, task);
        self.publish_thread(thread_id);
    }

    pub(super) fn own_task_ended(&self, thread_id: &str, task_id: &str, state: &str) {
        if self.store.remove_own_task(thread_id, task_id) {
            self.emit_custom_event(thread_id, "status_change", json!({
                "status": "background_task", "taskId": task_id, "state": state, "endedAt": now_iso(),
            }));
            self.publish_thread(thread_id);
        }
    }

    pub(super) fn publish_thread(&self, thread_id: &str) {
        if let Some(thread) = self.store.get_thread(thread_id) {
            self.emit_thread_upsert(thread);
        }
    }
}

struct CloseOnDrop(Arc<AcpClient>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let client = self.0.clone();
        tokio::spawn(async move { client.dispose().await });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(seq: i64, speaker: Speaker, text: &str) -> SpokenMessage {
        SpokenMessage { seq, id: format!("evt_{seq}"), speaker, text: text.into() }
    }

    #[test]
    fn short_conversations_are_handed_over_whole() {
        let messages = [said(1, Speaker::User, "build it"), said(2, Speaker::Agent, "looking"), said(3, Speaker::Agent, "done")];
        assert_eq!(whole(&messages).unwrap(), "[User #1]\nbuild it\n\n[Agent #2]\nlooking\n\n[Agent #3]\ndone\n\n");
    }

    #[test]
    fn long_ones_keep_the_first_request_and_the_latest_messages() {
        let mut messages = vec![said(1, Speaker::User, "FIRST")];
        for turn in 0..40 {
            messages.push(said(turn * 3 + 2, Speaker::User, &format!("ask {turn} {}", "x".repeat(400))));
            messages.push(said(turn * 3 + 3, Speaker::Agent, &format!("STEP {turn}")));
            messages.push(said(turn * 3 + 4, Speaker::Agent, &format!("answer {turn} {}", "y".repeat(400))));
        }
        assert!(whole(&messages).is_none());
        let text = excerpt(&messages, RECENT_CHARS);
        assert!(text.starts_with("[User #1]\nFIRST"));
        assert!(text.contains("answer 39") && text.contains("ask 39") && !text.contains("ask 3 "));
        assert!(!text.contains("STEP"));
        assert!(text.chars().count() < RECENT_CHARS + MESSAGE_CHARS);
    }

    #[test]
    fn bot_history_keeps_request_and_result_within_budget() {
        let messages = [
            said(1, Speaker::User, &format!("需求{}", "甲".repeat(3500))),
            said(2, Speaker::Agent, &format!("{}驗收", "乙".repeat(3500))),
        ];
        assert!(whole(&messages).is_some());
        assert!(whole_with_limit(&messages, BOT_HISTORY_CHARS).is_none());
        let text = bot_excerpt(&messages);
        assert!(text.contains("需求") && text.contains("驗收"));
        assert!(text.chars().count() <= BOT_HISTORY_CHARS);
    }

    #[test]
    fn a_huge_message_is_cut_in_the_middle() {
        let text = excerpt(&[said(1, Speaker::User, &format!("START{}END", "字".repeat(30_000)))], RECENT_CHARS);
        assert!(text.contains("START") && text.contains("END") && text.chars().count() < 3_000);
    }
}
