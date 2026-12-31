//! Tools to be woken later instead of asking again and again.
use super::access::Caller;
use super::{str_arg, tool_result, McpServer};
use crate::ci;
use crate::db::waits::{Successor, Wait, WaitFor};
use crate::types::ThinkingLevel;
use chrono::{Duration, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::path::Path;

const THREAD_MINUTES: i64 = 24 * 60;
const CI_MINUTES: i64 = 3 * 60;
const MAX_MINUTES: i64 = 7 * 24 * 60;
const NEXT: &str = "End your turn now. tavcode wakes you; do not poll.";

pub(super) fn schemas() -> Vec<(Value, &'static str)> {
    let schema = |name: &str, description: &str, required: Value, properties: Value| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object", "required": required, "properties": properties, "additionalProperties": false
            }
        })
    };
    vec![
        (
            schema(
                "wait_for_thread",
                "Be woken when another conversation on this device finishes, fails or is stopped, with its last reply. Not for your own subagents: they report by themselves. End your turn afterwards.",
                json!(["threadId"]),
                json!({
                    "threadId": { "type": "string" },
                    "timeoutMinutes": { "type": "number", "description": "Default 1440." }
                }),
            ),
            "wait watch monitor thread conversation agent finish done wake 等待 監控 對話 結束",
        ),
        (
            schema(
                "wait_for_ci",
                "Be woken when all GitHub Actions runs of a pushed commit passed, or as soon as one failed, with the end of its log. Use this instead of `gh run watch` or polling. End your turn afterwards.",
                json!([]),
                json!({
                    "commit": { "type": "string", "description": "Default: HEAD of this conversation's folder." },
                    "cwd": { "type": "string", "description": "A folder of another repository." },
                    "timeoutMinutes": { "type": "number", "description": "Default 180." }
                }),
            ),
            "wait watch monitor ci github actions workflow run build checks 盯 等待",
        ),
        (
            schema(
                "notify_on_finish",
                "When this conversation has finished all its work or failed, start a new conversation with another agent and give it your message. tavcode adds this conversation's id, outcome and last reply, so both can talk with thread_send. Happens once; not after the user stops this conversation.",
                json!(["instance", "message"]),
                json!({
                    "instance": { "type": "string", "description": "Name from list_instances." },
                    "model": { "type": "string" },
                    "thinkingLevel": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                    "runtimeMode": { "type": "string", "enum": ["approval-required", "auto-accept-edits", "auto", "full-access"], "description": "Defaults to this thread's mode and cannot exceed it." },
                    "title": { "type": "string" },
                    "message": { "type": "string" },
                    "errorMessage": { "type": "string", "description": "Used instead of message when this conversation fails." }
                }),
            ),
            "notify tell finish done error other agent model review handoff 結束 通知 完成後",
        ),
        (
            schema("wait_list", "List what this conversation waits for.", json!([]), json!({})),
            "wait list watch notify 等待",
        ),
        (
            schema(
                "wait_cancel",
                "Cancel a wait or a notify_on_finish of this conversation.",
                json!(["waitId"]),
                json!({ "waitId": { "type": "string" } }),
            ),
            "wait cancel watch notify 取消 等待",
        ),
    ]
}

fn deadline(args: &Value, default: i64) -> String {
    let minutes = args["timeoutMinutes"].as_f64().map_or(default, |m| m as i64).clamp(1, MAX_MINUTES);
    (Utc::now() + Duration::minutes(minutes)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn waiting_thread(caller: &Caller) -> Result<&str, String> {
    caller.thread_id.as_deref().ok_or_else(|| "Only a conversation on this device can wait".into())
}

fn describe(wait: &Wait) -> Value {
    let mut out = json!({ "waitId": wait.id, "since": wait.created_at, "until": wait.expires_at });
    match &wait.what {
        WaitFor::Thread { thread_id, .. } => out["threadId"] = json!(thread_id),
        WaitFor::Ci { commit, .. } => out["commit"] = json!(commit),
        WaitFor::OwnEnd(next) => out["notifies"] = json!({ "instance": next.instance_id, "message": next.message }),
    }
    out
}

impl McpServer {
    pub(super) fn wait_for_thread(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let waiting = waiting_thread(caller)?;
        let id = str_arg(args, "threadId").ok_or("threadId is required")?;
        let target = self.store.get_thread(id)
            .ok_or_else(|| format!("Thread \"{id}\" not found on this device"))?;
        // Nothing would happen any more in one that is over.
        if let Some(ending) = self.sessions.ending(&target) {
            return Ok(tool_result(json!({
                "waiting": false, "outcome": ending, "threadId": target.id, "title": target.title,
                "result": self.sessions.last_words(&target.id, ending),
            }), false));
        }
        let wait = self.sessions.add_wait(
            waiting,
            WaitFor::Thread { thread_id: target.id.clone(), told_about_question: false },
            Some(deadline(args, THREAD_MINUTES)),
        )?;
        Ok(tool_result(json!({ "waiting": true, "wait": describe(&wait), "title": target.title, "next": NEXT }), false))
    }

    pub(super) async fn wait_for_ci(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let waiting = waiting_thread(caller)?;
        let thread = self.store.get_thread(waiting).ok_or("The calling thread no longer exists")?;
        let dir = str_arg(args, "cwd").unwrap_or_else(|| thread.worktree_path.as_deref().unwrap_or(&thread.cwd));
        let commit = self.git.resolve_commit(Path::new(dir), str_arg(args, "commit").unwrap_or("HEAD")).await?;
        // Also shows at once when gh is missing or not signed in.
        let runs = ci::runs_of(Path::new(dir), &commit).await?;
        let wait = self.sessions.add_wait(
            waiting,
            WaitFor::Ci { dir: dir.to_owned(), commit },
            Some(deadline(args, CI_MINUTES)),
        )?;
        let mut result = json!({ "waiting": true, "wait": describe(&wait), "runs": ci::summary(&runs), "next": NEXT });
        if runs.is_empty() {
            result["note"] = json!("GitHub shows no runs for this commit yet. If it is not pushed, push it first.");
        }
        Ok(tool_result(result, false))
    }

    pub(super) fn notify_on_finish(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let thread_id = waiting_thread(caller)?;
        let name = str_arg(args, "instance").ok_or("instance is required")?;
        let instance = self.instances.get(name).filter(|i| i.enabled)
            .ok_or_else(|| format!("Provider instance \"{name}\" not found or turned off. See list_instances."))?;
        let message = str_arg(args, "message").ok_or("message is required")?;
        let runtime_mode = self.new_thread_mode(caller, args)?.ok_or("The calling thread no longer exists")?;
        let text = |key: &str| str_arg(args, key).map(str::to_owned);
        let next = Successor {
            instance_id: instance.id,
            model: text("model"),
            thinking_level: str_arg(args, "thinkingLevel").and_then(ThinkingLevel::from_str_opt),
            runtime_mode,
            title: text("title"),
            message: message.to_owned(),
            error_message: text("errorMessage"),
        };
        let wait = self.sessions.add_wait(thread_id, WaitFor::OwnEnd(Box::new(next)), None)?;
        Ok(tool_result(json!({ "ok": true, "wait": describe(&wait), "notifies": instance.display_name }), false))
    }

    pub(super) fn wait_list(&self, caller: &Caller) -> Result<Value, String> {
        let thread_id = waiting_thread(caller)?;
        let waits: Vec<_> = self.store.list_waits().iter().filter(|w| w.thread_id == thread_id).map(describe).collect();
        Ok(tool_result(json!({ "waits": waits }), false))
    }

    pub(super) fn wait_cancel(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let id = str_arg(args, "waitId").ok_or("waitId is required")?;
        if !self.sessions.cancel_wait(waiting_thread(caller)?, id) {
            return Err(format!("This conversation has no wait \"{id}\". See wait_list."));
        }
        Ok(tool_result(json!({ "ok": true, "cancelled": id }), false))
    }
}
