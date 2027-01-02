//! Tools that can act on a paired device.
use super::access::{Caller, RemoteCaller};
use super::{str_arg, tool_result, McpServer};
use crate::subagent_report::ReportTarget;
use serde_json::{json, Value};

const REMOTE_TOOLS: &[&str] = &[
    "thread_create",
    "thread_list",
    "thread_read",
    "thread_search",
    "thread_send",
    "thread_pending",
    "delegate_task",
    "delegate_status",
    "task_status",
    "delegate_cancel",
    "task_cancel",
];

impl McpServer {
    /// Runs the tool on the device named in the arguments, or returns `None` when that is this one.
    pub(super) async fn call_on_device(
        &self,
        name: &str,
        args: &Value,
        caller: &Caller,
    ) -> Option<Result<Value, String>> {
        if !REMOTE_TOOLS.contains(&name) {
            return None;
        }
        let device = str_arg(args, "environment").or_else(|| str_arg(args, "environmentId"))?;
        if device == self.store.get_environment_id()
            || device.to_lowercase() == self.store.get_app_settings().environment_name.to_lowercase()
        {
            return None;
        }
        Some(self.forward(device, name, args, caller).await)
    }

    async fn forward(&self, device: &str, name: &str, args: &Value, caller: &Caller) -> Result<Value, String> {
        let mut args = args.clone();
        if let Some(obj) = args.as_object_mut() {
            obj.remove("environment");
            obj.remove("environmentId");
            // Settled here, so a device with an older version keeps to it as well.
            if matches!(name, "thread_create" | "delegate_task") {
                if let Some(mode) = self.new_thread_mode(caller, &Value::Object(obj.clone()))? {
                    obj.insert("runtimeMode".into(), json!(mode));
                }
            }
        }
        let identity = match (&caller.thread_id, self.mode_limit(caller)?) {
            (Some(id), Some(runtime_mode)) => Some(RemoteCaller {
                thread: ReportTarget {
                    environment_id: self.store.get_environment_id(),
                    // Reports go to the root, as they do for children on this device.
                    thread_id: self.root_thread_id(id)?,
                },
                runtime_mode,
            }),
            _ => None,
        };
        let result = self.peers.forward_mcp_tool_call(device, name, &args, identity.as_ref()).await?;
        match &identity {
            Some(caller) if name == "delegate_task" && result.get("isError") != Some(&json!(true)) => {
                self.record_remote_child(device, &caller.thread.thread_id, &args, result)
            }
            _ => Ok(result),
        }
    }

    /// Shows the child in the caller's conversation until its report arrives.
    fn record_remote_child(&self, device: &str, parent_id: &str, args: &Value, result: Value) -> Result<Value, String> {
        let mut child: Value = result["content"][0]["text"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .filter(Value::is_object)
            .ok_or_else(|| "The other device returned an unreadable result".to_string())?;
        let peer = self.peers.get_stored_peer(device).map(|p| p.peer);
        child["environmentId"] = json!(peer.as_ref().map(|p| &p.id));
        child["environmentName"] = json!(peer.as_ref().map(|p| &p.name));
        if child["reportsBack"] != true {
            child["note"] = json!("That device runs an older version and will not report back. Tell the user. Read the result with thread_read and environmentId when they ask.");
            return Ok(tool_result(child, false));
        }
        let title = str_arg(args, "title")
            .map(String::from)
            .unwrap_or_else(|| str_arg(args, "task").unwrap_or_default().chars().take(64).collect());
        self.sessions.emit_custom_event(parent_id, "subagent_spawned", json!({
            "childThreadId": child["childThreadId"],
            "title": title,
            "providerInstanceName": child["providerInstanceName"],
            "providerDriver": child["providerDriver"],
            "providerBadge": child["providerBadge"],
            "model": child["model"],
            "environmentId": child["environmentId"],
            "environmentName": child["environmentName"],
        }));
        Ok(tool_result(child, false))
    }

    pub(super) fn root_thread_id(&self, thread_id: &str) -> Result<String, String> {
        let mut root = thread_id.to_string();
        let mut seen = std::collections::HashSet::new();
        while let Some(parent) = self.store.get_thread(&root).ok_or("Missing delegation parent")?.parent_thread_id {
            if !seen.insert(parent.clone()) {
                return Err("Cyclic delegation ancestry".into());
            }
            root = parent;
        }
        Ok(root)
    }
}
