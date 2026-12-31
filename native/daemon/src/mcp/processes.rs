//! Lets agents see and stop programs that were registered as running in the background.
use super::access::Caller;
use super::{str_arg, tool_result, McpServer};
use crate::types::TrackedProcess;
use serde_json::{json, Value};

pub(super) fn schemas() -> Vec<(Value, &'static str)> {
    vec![
        (
            json!({
                "name": "process_list",
                "description": "List registered background programs (see register_background_process) with ports and memory. `own` marks those of this conversation or its subagents.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "ownOnly": { "type": "boolean" } },
                    "additionalProperties": false
                }
            }),
            "process background server port list running 背景程式",
        ),
        (
            json!({
                "name": "process_stop",
                "description": "Stop a registered background program and everything it started. Only for programs of this conversation or its subagents.",
                "inputSchema": {
                    "type": "object",
                    "required": ["processId"],
                    "properties": { "processId": { "type": "string", "description": "The id from process_list." } },
                    "additionalProperties": false
                }
            }),
            "process background server stop kill end 背景程式 停止",
        ),
    ]
}

impl McpServer {
    pub(super) async fn process_list(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        // Leaves out what has ended since the last look.
        self.tracker.scan().await;
        let processes: Vec<_> = self
            .tracker
            .list()
            .into_iter()
            .map(|p| (self.owns(caller, &p), p))
            .filter(|(own, _)| *own || args["ownOnly"] != true)
            .map(|(own, p)| {
                json!({
                    "id": p.id, "label": p.label, "pid": p.pid, "ports": p.ports, "memoryMb": p.memory_mb,
                    "cwd": p.cwd, "startedAt": p.started_at, "threadId": p.thread_id,
                    "threadTitle": p.thread_title, "own": own,
                })
            })
            .collect();
        Ok(tool_result(json!({ "processes": processes }), false))
    }

    pub(super) async fn process_stop(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let id = str_arg(args, "processId").ok_or("processId is required")?;
        self.tracker.scan().await;
        let process = self.tracker.list().into_iter().find(|p| p.id == id)
            .ok_or_else(|| format!("No running process \"{id}\". See process_list."))?;
        if !self.owns(caller, &process) {
            return Err(format!(
                "\"{}\" belongs to another conversation. Ask the user to stop it in the processes panel.",
                process.label
            ));
        }
        self.tracker.kill_by_id(id).await;
        Ok(tool_result(json!({ "ok": true, "stopped": process.label }), false))
    }

    /// A conversation and its subagents share their programs. The device's own token has them all.
    fn owns(&self, caller: &Caller, process: &TrackedProcess) -> bool {
        if caller.remote.is_some() {
            return false;
        }
        let Some(caller) = &caller.thread_id else { return true };
        let root = |id: &str| self.root_thread_id(id).ok();
        process.thread_id.as_deref().and_then(root).is_some_and(|owner| root(caller) == Some(owner))
    }
}
