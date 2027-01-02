//! What a conversation is up to, and whom that concerns. The list, its order and its labels all follow this.

use crate::format::format_short_countdown;
use crate::protocol::{Thread, ThreadAutoResume, ThreadBackgroundTask, ThreadStatus};
use crate::ui::TavcodeApp;
use crate::ui::parts::Tone;

/// Who has to do something next, in the order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Concern {
    User,
    Agent,
    Nobody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// The agent has asked something or needs a secret.
    Asks,
    NeedsApproval,
    Failed,
    /// Work is left that will not go on by itself.
    Paused,
    /// The computer went away in the middle of the work.
    Interrupted,
    NewReply,
    Running,
    AwaitsSubagents,
    /// What it waits for, in words.
    Awaits(&'static str),
    Retries,
    /// How long until it goes on, in words.
    Resumes(String),
    /// A subagent that was stopped. Above it, whoever stopped the work knows.
    Stopped,
    Quiet,
}

impl Standing {
    /// `paused` says that the schedule of the conversation, if any, will not start by itself.
    fn of(thread: &Thread, paused: bool) -> Self {
        // The agent that gave it the work reads the answer of a subagent.
        let subagent = thread.parent_thread_id.is_some();
        let unless_dismissed = |standing| if thread.dismissed { Self::Quiet } else { standing };
        if thread.asks {
            return Self::Asks;
        }
        if thread.status == ThreadStatus::NeedsApproval {
            return Self::NeedsApproval;
        }
        if let Some(resume) = &thread.auto_resume {
            return if paused {
                unless_dismissed(Self::Paused)
            } else if resume.resume_at.is_empty() {
                Self::Retries
            } else {
                Self::Resumes(format_short_countdown(&resume.resume_at, resume.reason != "limit_reached"))
            };
        }
        match thread.status {
            ThreadStatus::Running => Self::Running,
            ThreadStatus::WaitingSubagent => Self::AwaitsSubagents,
            ThreadStatus::Error => unless_dismissed(Self::Failed),
            ThreadStatus::Idle if thread.active_subagents > 0 => Self::AwaitsSubagents,
            ThreadStatus::Idle if let Some(task) = thread.background_tasks.iter().find(|task| task.wakes) => {
                Self::Awaits(awaited(task))
            }
            ThreadStatus::Stopped if subagent => Self::Stopped,
            ThreadStatus::Stopped if thread.unread => Self::Interrupted,
            ThreadStatus::Idle if thread.unread && !subagent => Self::NewReply,
            _ => Self::Quiet,
        }
    }

    /// Whether only the user can let the agent go on.
    pub fn blocks(&self) -> bool {
        matches!(self, Self::Asks | Self::NeedsApproval)
    }

    /// Whether a look at the conversation is all it takes.
    fn ends_when_read(&self) -> bool {
        matches!(self, Self::NewReply | Self::Interrupted)
    }

    /// Whether the user can put it aside without doing anything about it.
    pub fn can_dismiss(&self) -> bool {
        self.concern() == Concern::User && !self.blocks()
    }

    /// The same for the open conversation, where a reply counts as read at once.
    pub fn can_dismiss_open(&self) -> bool {
        self.can_dismiss() && !self.ends_when_read()
    }

    pub fn concern(&self) -> Concern {
        match self {
            Self::Asks | Self::NeedsApproval | Self::Failed | Self::Paused | Self::Interrupted | Self::NewReply => Concern::User,
            Self::Running | Self::AwaitsSubagents | Self::Awaits(_) | Self::Retries | Self::Resumes(_) => Concern::Agent,
            Self::Stopped | Self::Quiet => Concern::Nobody,
        }
    }

    /// Symbol, words and tone; without a symbol it is at work.
    pub fn look(&self) -> Option<(Option<&'static str>, String, Tone)> {
        let (symbol, label, tone) = match self {
            Self::Asks => (Some("message-square"), "等你回", Tone::Warning),
            Self::NeedsApproval => (Some("shield-question"), "待核准", Tone::Warning),
            Self::Failed => (Some("circle-alert"), "出錯", Tone::Error),
            Self::Paused => (Some("pause"), "已暫停", Tone::Warning),
            Self::Interrupted => (Some("circle-stop"), "已中斷", Tone::Warning),
            Self::NewReply => (Some("circle-dot"), "有新回覆", Tone::Accent),
            Self::Running => (None, "執行中", Tone::Muted),
            Self::AwaitsSubagents => (Some("bot"), "等子代理", Tone::Muted),
            Self::Awaits(what) => (Some("clock-3"), *what, Tone::Muted),
            Self::Retries => (Some("clock-3"), "等待重試", Tone::Muted),
            Self::Resumes(left) => (Some("clock-3"), left.as_str(), Tone::Muted),
            Self::Stopped => (Some("circle-stop"), "已停止", Tone::Muted),
            Self::Quiet => return None,
        };
        Some((symbol, label.to_owned(), tone))
    }
}

fn awaited(task: &ThreadBackgroundTask) -> &'static str {
    match task.kind.as_str() {
        "wait_ci" => "等 CI",
        "wait" => "等對話",
        _ => "等背景工作",
    }
}

impl TavcodeApp {
    /// Whether a conversation that waits for its quota will not go on by itself.
    fn resume_paused(&self, thread: &Thread, resume: &ThreadAutoResume) -> bool {
        resume.provider_instance_id != thread.provider_instance_id
            || (resume.reason != "manual" && !resume.automatic.unwrap_or_else(|| self.auto_resume_for(Some(&thread.environment_id))))
    }

    /// Without its subagents.
    fn own_standing(&self, thread: &Thread) -> Standing {
        Standing::of(thread, thread.auto_resume.as_ref().is_some_and(|resume| self.resume_paused(thread, resume)))
    }

    /// What a subagent needs from the user shows on the conversation above it, which the list always has.
    pub(crate) fn standing(&self, thread: &Thread) -> Standing {
        let own = self.own_standing(thread);
        if own.blocks() || thread.total_subagents == 0 {
            return own;
        }
        self.threads
            .iter()
            .filter(|child| child.parent_thread_id.as_deref() == Some(thread.id.as_str()))
            .map(|child| self.own_standing(child))
            .find(Standing::blocks)
            .unwrap_or(own)
    }

    /// The part of the list a conversation is in. One that was just read stays where it is until
    /// another one is opened, so that the list does not move under the pointer.
    pub(crate) fn listed_concern(&self, thread: &Thread) -> Concern {
        let concern = self.standing(thread).concern();
        let held = !self.phone.active() && self.just_read.as_ref() == Some(&thread.id);
        if held && concern == Concern::Nobody { Concern::User } else { concern }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn thread(change: Value) -> Thread {
        let mut thread = json!({
            "id": "t", "environmentId": "e", "title": "t", "providerInstanceId": "p", "providerDriver": "claude",
            "status": "idle"
        });
        thread.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        serde_json::from_value(thread).unwrap()
    }

    fn standing(change: Value) -> Standing {
        Standing::of(&thread(change), false)
    }

    #[test]
    fn only_an_open_question_waits_for_an_answer() {
        assert_eq!(standing(json!({"unread": true})), Standing::NewReply);
        assert_eq!(standing(json!({"asks": true, "status": "needs_approval"})), Standing::Asks);
        // Some agents go on working after they asked.
        assert_eq!(standing(json!({"asks": true, "status": "running"})), Standing::Asks);
        assert_eq!(standing(json!({"status": "needs_approval"})), Standing::NeedsApproval);
        assert_eq!(standing(json!({})), Standing::Quiet);
    }

    #[test]
    fn an_answer_is_not_the_end_while_something_still_wakes_the_agent() {
        assert_eq!(standing(json!({"unread": true, "activeSubagents": 1})), Standing::AwaitsSubagents);
        let task = |kind: &str, wakes: bool| json!({"unread": true, "backgroundTasks": [{"id": "b", "kind": kind, "wakes": wakes}]});
        assert_eq!(standing(task("wait_ci", true)), Standing::Awaits("等 CI"));
        assert_eq!(standing(task("wait", true)), Standing::Awaits("等對話"));
        assert_eq!(standing(task("shell", true)), Standing::Awaits("等背景工作"));
        assert_eq!(standing(task("shell", false)), Standing::NewReply);
    }

    #[test]
    fn failures_stay_until_they_are_put_aside() {
        assert_eq!(standing(json!({"status": "error"})), Standing::Failed);
        assert_eq!(standing(json!({"status": "error", "dismissed": true})), Standing::Quiet);
        let resume = json!({"resumeAt": "2027-01-01T00:00:00Z", "reason": "limit_reached", "providerInstanceId": "p"});
        let waiting = thread(json!({"status": "error", "autoResume": resume}));
        assert_eq!(Standing::of(&waiting, true), Standing::Paused);
        assert_eq!(Standing::of(&waiting, false).concern(), Concern::Agent);
    }

    #[test]
    fn stopping_is_news_only_when_the_user_did_not_do_it() {
        assert_eq!(standing(json!({"status": "stopped"})), Standing::Quiet);
        assert_eq!(standing(json!({"status": "stopped", "unread": true})), Standing::Interrupted);
        assert_eq!(standing(json!({"status": "stopped", "unread": true, "parentThreadId": "p"})), Standing::Stopped);
        assert_eq!(standing(json!({"unread": true, "parentThreadId": "p"})), Standing::Quiet);
    }

    #[test]
    fn what_blocks_the_agent_cannot_be_put_aside() {
        assert!(!Standing::Asks.can_dismiss() && !Standing::NeedsApproval.can_dismiss() && !Standing::Running.can_dismiss());
        assert!(Standing::NewReply.can_dismiss() && Standing::Failed.can_dismiss());
        assert!(!Standing::NewReply.can_dismiss_open() && Standing::Paused.can_dismiss_open());
        assert!(Concern::User < Concern::Agent && Concern::Agent < Concern::Nobody);
    }
}
