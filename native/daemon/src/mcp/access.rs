//! Who is calling a tool, and what that caller may hand to another thread.
use super::{str_arg, McpServer};
use crate::subagent_report::ReportTarget;
use crate::types::{DriverSet, RuntimeMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const CALLER_META: &str = "tavcode/caller";

/// A thread on a paired device, as that device describes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCaller {
    #[serde(flatten)]
    pub thread: ReportTarget,
    pub runtime_mode: RuntimeMode,
}

/// Neither field is set for a client that uses the device's own access token.
#[derive(Debug, Clone)]
pub struct Caller {
    pub thread_id: Option<String>,
    pub remote: Option<RemoteCaller>,
    /// Drivers the calling daemon or client understands (defaults to all for local threads).
    pub allowed_drivers: DriverSet,
}

impl Default for Caller {
    fn default() -> Self {
        Self {
            thread_id: None,
            remote: None,
            allowed_drivers: DriverSet::ALL,
        }
    }
}

impl Caller {
    /// A local thread is known by its token, so what it says about itself is ignored.
    pub fn from_request(
        thread_id: Option<&str>,
        params: &Value,
        allowed_drivers: DriverSet,
    ) -> Self {
        let remote = match thread_id {
            Some(_) => None,
            None => params
                .get("_meta")
                .and_then(|m| m.get(CALLER_META))
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        };
        Self {
            thread_id: thread_id.map(String::from),
            remote,
            allowed_drivers,
        }
    }
}

impl RemoteCaller {
    pub fn to_meta(&self) -> Value {
        serde_json::json!({ CALLER_META: self })
    }
}

impl McpServer {
    /// The most a caller may grant. `None` means no limit.
    pub(super) fn mode_limit(&self, caller: &Caller) -> Result<Option<RuntimeMode>, String> {
        match (&caller.thread_id, &caller.remote) {
            (Some(id), _) => self
                .store
                .get_thread(id)
                .map(|t| Some(t.runtime_mode))
                .ok_or_else(|| "The calling thread no longer exists".to_string()),
            (None, Some(remote)) => Ok(Some(remote.runtime_mode)),
            (None, None) => Ok(None),
        }
    }

    /// The mode for a new thread: the requested one within the caller's, or the caller's own.
    pub(super) fn new_thread_mode(&self, caller: &Caller, args: &Value) -> Result<Option<RuntimeMode>, String> {
        let limit = self.mode_limit(caller)?;
        let Some(name) = str_arg(args, "runtimeMode") else { return Ok(limit) };
        let wanted = RuntimeMode::from_str_opt(name).ok_or_else(|| format!("Unknown runtimeMode \"{name}\""))?;
        match limit {
            Some(max) if wanted > max => Err(format!(
                "runtimeMode \"{}\" exceeds this thread's \"{}\". Omit it to use the same mode, or ask the user to raise this thread's mode.",
                wanted.as_str(),
                max.as_str()
            )),
            _ => Ok(Some(wanted)),
        }
    }

    /// A prompt runs with the permissions of the thread that receives it.
    pub(super) fn check_can_prompt(&self, caller: &Caller, thread_id: &str) -> Result<(), String> {
        let target = self
            .store
            .get_thread(thread_id)
            .ok_or_else(|| format!("Thread \"{thread_id}\" not found"))?;
        match self.mode_limit(caller)? {
            Some(max) if target.runtime_mode > max => Err(format!(
                "Thread \"{thread_id}\" runs in \"{}\", above this thread's \"{}\". Ask the user to send it.",
                target.runtime_mode.as_str(),
                max.as_str()
            )),
            _ => Ok(()),
        }
    }

    /// An MCP server is a command that starts with every agent, without an approval.
    pub(super) fn check_can_change_servers(&self, caller: &Caller) -> Result<(), String> {
        match self.mode_limit(caller)? {
            Some(max) if max < RuntimeMode::Auto => Err(format!(
                "This thread's mode \"{}\" cannot change MCP servers. Ask the user to do it in the settings or raise the mode.",
                max.as_str()
            )),
            _ => Ok(()),
        }
    }
}
