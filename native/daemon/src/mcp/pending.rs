//! Lets an agent take back or pause messages that were not sent yet. It cannot change what they
//! say or turn their sending on again: that stays with the user.
use super::access::Caller;
use super::{str_arg, tool_result, McpServer};
use crate::subagent_report::ReportTarget;
use serde_json::{json, Value};

pub(super) fn schemas() -> Vec<(Value, &'static str)> {
    vec![(
        json!({
            "name": "thread_pending",
            "description": "Withdraw messages that were not sent yet, or pause those held until a quota resets, in your own subagents. delegate_status and thread_read mode=\"status\" list them. In any other conversation only when the user named it. Only the user can resume what is paused.",
            "inputSchema": {
                "type": "object",
                "required": ["threadId", "action"],
                "properties": {
                    "threadId": { "type": "string" },
                    "action": { "type": "string", "enum": ["withdraw", "pause"] },
                    "messageId": { "type": "string", "description": "Withdraw only this one. Omit for all." },
                    "userNamedIt": { "type": "boolean", "description": "The user explicitly asked for this in this conversation. Needed for one that is not your subagent." },
                    "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device." }
                },
                "additionalProperties": false
            }
        }),
        "thread pending queue queued held message withdraw cancel pause quota 待送出 撤回 暫停 排程",
    )]
}

impl McpServer {
    pub(super) async fn thread_pending(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let id = str_arg(args, "threadId").ok_or("threadId is required")?;
        self.check_can_prompt(caller, id)?;
        if !self.is_own_subagent(caller, id)? && args["userNamedIt"] != json!(true) {
            return Err(format!(
                "Thread \"{id}\" is not your subagent. Change it only when the user named it, and then set userNamedIt."
            ));
        }
        let mut out = match str_arg(args, "action") {
            Some("withdraw") => {
                let message = str_arg(args, "messageId");
                let taken = self.sessions.withdraw_pending(id, message).await;
                if let Some(message) = message.filter(|_| taken.is_empty()) {
                    return Err(format!("Message \"{message}\" was already sent or withdrawn"));
                }
                json!({ "ok": true, "withdrawn": taken })
            }
            Some("pause") => {
                self.sessions.pause_pending(id).await?;
                json!({ "ok": true, "paused": true })
            }
            _ => return Err("action must be \"withdraw\" or \"pause\"".into()),
        };
        if let Some(thread) = self.store.get_thread(id) {
            out["status"] = json!(thread.status);
            out["pending"] = Value::Object(self.sessions.pending(&thread));
        }
        Ok(tool_result(out, false))
    }

    /// Subagents belong to the root of the conversation that started them.
    fn is_own_subagent(&self, caller: &Caller, id: &str) -> Result<bool, String> {
        if let Some(remote) = &caller.remote {
            return Ok(self.store.get_report_target(id).is_some_and(|ReportTarget { environment_id, thread_id }| {
                environment_id == remote.thread.environment_id && thread_id == remote.thread.thread_id
            }));
        }
        let Some(own) = &caller.thread_id else { return Ok(false) };
        let root = self.root_thread_id(own)?;
        let parent = self.store.get_thread(id).and_then(|thread| thread.parent_thread_id);
        Ok(id != own && parent.is_some_and(|parent| parent == root || &parent == own))
    }
}
