//! A tavcode conversation as the session the interface lists.

use serde_json::{Value, json};
use tavcode_client_core::protocol::{Project, Thread, ThreadStatus};

use super::rows::{is_working, millis};
use crate::model::{SessionInfo, parse_session};

pub(super) fn info(thread: &Thread) -> SessionInfo {
    let (created, updated) = (millis(&thread.created_at), millis(&thread.updated_at));
    let ended = if thread.last_message_at.is_empty() { updated } else { millis(&thread.last_message_at) };
    let working = is_working(thread);
    let outcome = match thread.status {
        ThreadStatus::Error => Some("failed"),
        ThreadStatus::Stopped => Some("interrupted"),
        ThreadStatus::Idle => Some("succeeded"),
        _ => None,
    };
    parse_session(&json!({
        "id": thread.id,
        "parentID": thread.parent_thread_id,
        "projectID": thread.project_id,
        "title": thread.title,
        "location": { "directory": thread.cwd },
        "model": model(thread),
        "agent": thread.runtime_mode.as_str(),
        "outcome": outcome,
        "time": {
            "created": created,
            "updated": ended.max(created),
            "busy": working.then_some(updated),
            "idle": (!working).then_some(ended),
            "viewed": (!working && (!thread.unread || thread.dismissed)).then_some(ended),
            "archived": thread.settled.then_some(updated),
        },
    }))
}

pub(super) fn model(thread: &Thread) -> Value {
    json!({ "id": thread.model, "providerID": thread.provider_instance_id, "variant": thread.thinking_level.as_str() })
}

/// The event that tells the interface a run began or ended, when `next` differs in that.
pub(super) fn run_event(before: Option<&Thread>, next: &Thread) -> Option<(&'static str, Value)> {
    let (was, is) = (before.is_some_and(is_working), is_working(next));
    if was == is {
        return None;
    }
    let ty = match next.status {
        _ if is => "session.execution.started",
        ThreadStatus::Error => "session.execution.failed",
        ThreadStatus::Stopped => "session.execution.interrupted",
        _ => "session.execution.succeeded",
    };
    Some((ty, json!({ "sessionID": next.id, "eventCreated": millis(&next.updated_at) })))
}

pub(super) fn project(project: &Project) -> Value {
    json!({
        "id": project.id,
        "canonical": project.path,
        "name": project.name,
        "vcs": "git",
        "time": { "created": millis(&project.created_at), "updated": millis(&project.updated_at) },
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::thread;
    use super::*;

    #[test]
    fn a_finished_conversation_is_unread_until_it_is_seen() {
        let mut thread = thread("idle");
        thread.unread = true;
        assert!(info(&thread).unread());
        thread.unread = false;
        assert!(!info(&thread).unread());
    }

    #[test]
    fn a_session_keeps_its_account_model_and_folder() {
        let info = info(&thread("running"));
        let model = info.model_ref().unwrap();
        assert_eq!((model.provider.as_str(), model.id.as_str(), model.variant.as_str()), ("acc", "opus", "high"));
        assert_eq!((&*info.directory, &*info.title), ("C:/p", "Title"));
        assert!(info.busy.is_some() && info.idle.is_none());
    }

    #[test]
    fn only_a_change_of_running_is_announced() {
        let (idle, running) = (thread("idle"), thread("running"));
        let ty = |before: Option<&Thread>, next: &Thread| run_event(before, next).map(|(ty, _)| ty);
        assert_eq!(ty(Some(&idle), &running), Some("session.execution.started"));
        assert_eq!(ty(Some(&running), &thread("needs_approval")), None);
        assert_eq!(ty(Some(&running), &thread("stopped")), Some("session.execution.interrupted"));
        assert_eq!(ty(None, &idle), None);
    }
}
