use crate::subagent_report::ReportTarget;
use crate::types::*;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_DAEMON_PORT: u16 = 4380;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateThreadInput {
    pub environment_id: Option<String>,
    pub project_id: Option<String>,
    pub parent_thread_id: Option<String>,
    pub title: Option<String>,
    pub cwd: String,
    pub isolation: Option<String>, // "shared" | "worktree"
    pub provider_instance_id: String,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub runtime_mode: Option<RuntimeMode>,
    pub initial_prompt: Option<String>,
    pub attachments: Option<Vec<AttachmentInput>>,
    pub auto_pull: Option<bool>,
    /// Set by the daemon itself, never by a client.
    #[serde(skip)]
    pub report_to: Option<ReportTarget>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedSelection {
    pub provider_instance_id: String,
    pub runtime_mode: RuntimeMode,
    pub model: String,
    pub thinking_level: ThinkingLevel,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageInput {
    pub content: String,
    pub expected_selection: Option<ExpectedSelection>,
    pub attachments: Option<Vec<AttachmentInput>>,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub runtime_mode: Option<RuntimeMode>,
    pub provider_instance_id: Option<String>,
    pub mode: Option<String>, // "queue" | "steer"
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceInput {
    pub name: String,
    pub display_name: Option<String>,
    pub badge: Option<String>,
    pub driver: DriverKind,
    pub config_mode: ConfigMode,
    pub share_host_config: Option<bool>,
    pub config_dir: Option<String>,
    pub account_dir: Option<String>,
    pub command: Option<String>,
    pub launch_args: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub default_model: Option<String>,
    pub show_in_usage: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstanceInput {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub badge: Option<String>,
    pub enabled: Option<bool>,
    pub show_in_usage: Option<bool>,
    pub config_mode: Option<ConfigMode>,
    pub share_host_config: Option<bool>,
    pub config_dir: Option<String>,
    pub account_dir: Option<String>,
    pub command: Option<String>,
    pub launch_args: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecisionInput {
    pub request_id: String,
    pub decision: String, // "approve" | "approve_always" | "deny" | "deny_always"
    pub option_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingBundle {
    pub environment_id: String,
    pub environment_name: String,
    pub urls: Vec<String>,
    pub pairing_code: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSnapshot {
    pub environment: EnvironmentPeer,
    pub peers: Vec<EnvironmentPeer>,
    pub settings: AppSettings,
    pub instances: Vec<ProviderInstance>,
    pub runtimes: Vec<AcpRuntimeInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<Project>>,
    pub threads: Vec<Thread>,
    pub usage: Vec<ProviderUsageSnapshot>,
    pub processes: Vec<TrackedProcess>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsClientMessage {
    SubscribeThread {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "afterSeq")]
        after_seq: Option<i64>,
    },
    UnsubscribeThread {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    Ping,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsServerMessage {
    Hello {
        #[serde(rename = "environmentId")]
        environment_id: String,
        #[serde(rename = "environmentName")]
        environment_name: String,
        version: String,
        #[serde(rename = "supportsThreadResync", skip_serializing_if = "Option::is_none")]
        supports_thread_resync: Option<bool>,
    },
    Pong,
    ThreadUpsert {
        thread: Thread,
        /// The start of the final reply, when the conversation has just finished.
        #[serde(skip_serializing_if = "Option::is_none")]
        reply: Option<String>,
    },
    ThreadDeleted {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    ThreadEvent {
        event: ThreadEvent,
    },
    /// A question in a conversation the client does not follow, so it can still announce it.
    FormRequested {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    ThreadResync {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    InstancesUpdated {
        instances: Vec<ProviderInstance>,
    },
    RuntimesUpdated {
        runtimes: Vec<AcpRuntimeInfo>,
    },
    UsageUpdated {
        usage: Vec<ProviderUsageSnapshot>,
    },
    ProcessesUpdated {
        processes: Vec<TrackedProcess>,
    },
    PeersUpdated {
        peers: Vec<EnvironmentPeer>,
    },
    SettingsUpdated {
        settings: AppSettings,
    },
}

pub fn make_short_thread_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(12);
    out.push_str("thr_");
    for _ in 0..8 {
        let idx = rng.gen_range(0..ALPHABET.len());
        out.push(ALPHABET[idx] as char);
    }
    out
}

pub fn normalize_instance_name(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let mut out = String::with_capacity(lower.len().min(32));
    let mut prev_dash = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    trimmed.chars().take(32).collect()
}

pub fn derive_badge(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(2)
        .collect();
    if clean.is_empty() {
        "AG".to_string()
    } else {
        clean
    }
}
