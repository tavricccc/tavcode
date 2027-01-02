use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    Claude,
    Codex,
    Antigravity,
}

impl DriverKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DriverKind::Claude => "claude",
            DriverKind::Codex => "codex",
            DriverKind::Antigravity => "antigravity",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(DriverKind::Claude),
            "codex" => Some(DriverKind::Codex),
            "antigravity" => Some(DriverKind::Antigravity),
            _ => None,
        }
    }

    pub const ALL: [DriverKind; 3] = [
        DriverKind::Claude,
        DriverKind::Codex,
        DriverKind::Antigravity,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigMode {
    Shared,
    Isolated,
}

impl ConfigMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConfigMode::Shared => "shared",
            ConfigMode::Isolated => "isolated",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "isolated" => ConfigMode::Isolated,
            _ => ConfigMode::Shared,
        }
    }
}

/// Ordered from the fewest to the most permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeMode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

impl RuntimeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuntimeMode::ApprovalRequired => "approval-required",
            RuntimeMode::AutoAcceptEdits => "auto-accept-edits",
            RuntimeMode::Auto => "auto",
            RuntimeMode::FullAccess => "full-access",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "approval-required" => Some(RuntimeMode::ApprovalRequired),
            "auto-accept-edits" => Some(RuntimeMode::AutoAcceptEdits),
            "auto" => Some(RuntimeMode::Auto),
            "full-access" => Some(RuntimeMode::FullAccess),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ThinkingLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThinkingLevel::Low => "low",
            ThinkingLevel::Medium => "medium",
            ThinkingLevel::High => "high",
            ThinkingLevel::Xhigh => "xhigh",
            ThinkingLevel::Max => "max",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "low" => Some(ThinkingLevel::Low),
            "medium" => Some(ThinkingLevel::Medium),
            "high" => Some(ThinkingLevel::High),
            "xhigh" => Some(ThinkingLevel::Xhigh),
            "max" => Some(ThinkingLevel::Max),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelInfo {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_levels: Option<Vec<ThinkingLevel>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstance {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub badge: String,
    pub driver: DriverKind,
    pub enabled: bool,
    pub show_in_usage: bool,
    pub config_mode: ConfigMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_host_config: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ProviderModelInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRuntimeInfo {
    pub driver: DriverKind,
    pub label: String,
    pub package_name: String,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub binary_path: Option<String>,
    pub custom_binary_path: Option<String>,
    pub status: String, // "installed" | "missing" | "updating" | "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub last_checked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_key: Option<String>,
    /// The folder no longer exists on this device.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    pub id: String,
    pub environment_id: String,
    pub name: String,
    pub monogram: String,
    pub path: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Idle,
    Running,
    WaitingSubagent,
    NeedsApproval,
    Error,
    Stopped,
}

impl ThreadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThreadStatus::Idle => "idle",
            ThreadStatus::Running => "running",
            ThreadStatus::WaitingSubagent => "waiting_subagent",
            ThreadStatus::NeedsApproval => "needs_approval",
            ThreadStatus::Error => "error",
            ThreadStatus::Stopped => "stopped",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "idle" => Some(ThreadStatus::Idle),
            "running" => Some(ThreadStatus::Running),
            "waiting_subagent" => Some(ThreadStatus::WaitingSubagent),
            "needs_approval" => Some(ThreadStatus::NeedsApproval),
            "error" => Some(ThreadStatus::Error),
            "stopped" => Some(ThreadStatus::Stopped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInput {
    pub name: String,
    pub mime_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResumeItem {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempted: Option<bool>,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<AttachmentInput>>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAutoResume {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<String>,
    pub resume_at: String,
    pub reason: String, // "limit_reached" | "quota_exhausted" | "manual"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub provider_instance_id: String,
    pub items: Vec<AutoResumeItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_count: Option<u32>,
    pub created_at: String,
    pub updated_at: String,
}

/// Something an agent left running, which outlives its answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadBackgroundTask {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub started_at: String,
    /// The agent continues by itself when the task ends.
    pub wakes: bool,
    pub can_stop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub environment_id: String,
    pub environment_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub project_monogram: Option<String>,
    pub parent_thread_id: Option<String>,
    pub title: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    pub provider_instance_id: String,
    pub provider_instance_name: String,
    pub provider_driver: DriverKind,
    pub provider_badge: String,
    pub model: String,
    pub thinking_level: ThinkingLevel,
    pub runtime_mode: RuntimeMode,
    pub acp_session_id: Option<String>,
    pub status: ThreadStatus,
    /// Put away in the web app. Nothing else acts on it.
    pub settled: bool,
    /// The user needs no more reminding of how it ended. Whatever happens next undoes this.
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub bot: bool,
    pub unread: bool,
    #[serde(default)]
    pub auto_resume: Option<ThreadAutoResume>,
    pub diff_added: i64,
    pub diff_removed: i64,
    pub active_subagents: i64,
    pub total_subagents: i64,
    pub context_used: i64,
    pub context_max: i64,
    /// Only known while the agent's process lives, and never saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_tasks: Vec<ThreadBackgroundTask>,
    /// The agent has put a question to the user that is still open. Never saved either.
    #[serde(default)]
    pub asks: bool,
    pub created_at: String,
    pub updated_at: String,
    pub last_message_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEvent {
    pub seq: i64,
    pub id: String,
    pub thread_id: String,
    pub kind: String,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub id: String,
    pub kind: String, // "session" | "weekly" | "monthly" | "scoped"
    pub label: String,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    /// Set when the quota covers one model only, so other models can keep running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Tokens one account used with one model on one local calendar day.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageRow {
    pub day: String,
    pub driver: DriverKind,
    /// Accounts that share a log folder share a source.
    pub source: String,
    pub account: String,
    pub model: String,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// Estimated US dollars at public API prices, or `None` for a model without one.
    pub cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageReport {
    pub environment_id: String,
    pub environment_name: String,
    pub today: String,
    pub rows: Vec<TokenUsageRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageSnapshot {
    pub environment_id: String,
    pub environment_name: String,
    pub provider_instance_id: String,
    pub provider_instance_name: String,
    pub driver: DriverKind,
    pub display_name: String,
    pub badge: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub windows: Vec<UsageWindow>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedProcess {
    pub id: String,
    pub environment_id: String,
    pub environment_name: String,
    pub pid: u32,
    pub creation_time: String,
    pub thread_id: Option<String>,
    pub thread_title: Option<String>,
    pub label: String,
    pub command_line: String,
    pub cwd: Option<String>,
    pub ports: Vec<u16>,
    pub memory_mb: Option<f64>,
    pub started_at: String,
    pub status: String, // "running" | "orphan" | "detached"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentPeer {
    pub id: String,
    pub name: String,
    pub is_local: bool,
    pub urls: Vec<String>,
    pub active_url: Option<String>,
    pub status: String, // "online" | "offline" | "connecting"
    pub version: Option<String>,
    pub last_seen_at: Option<String>,
    pub tunnel_hostname: Option<String>,
    pub tunnel_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileSummary {
    pub path: String,
    pub status: String, // "added" | "modified" | "deleted" | "renamed" | "untracked"
    pub added: i64,
    pub removed: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEntryItem {
    pub name: String,
    pub subpath: String,
    pub path: String,
    pub is_directory: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_image: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEntryResponse {
    pub kind: String, // "file" | "directory"
    pub name: String,
    pub path: String,
    pub root_path: String,
    pub subpath: String,
    pub parent_subpath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_image: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<ThreadEntryItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeJsonV1 {
    pub version: u32,
    pub name: String,
    pub appearance: String, // "light" | "dark"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    pub colors: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variants: Option<ThemeVariants>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeVariants {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub environment_name: String,
    pub appearance: String, // "light" | "dark" | "system"
    pub active_theme_id: String,
    pub auto_start_daemon: bool,
    pub close_to_tray: bool,
    pub notifications_enabled: bool,
    pub only_notify_when_needs_you: bool,
    pub default_editor: String,
    pub auto_compact_idle_minutes: u64,
    pub auto_compact_min_tokens: u64,
    pub auto_resume_enabled: bool,
    pub auto_clean_merged_worktrees: bool,
    pub auto_clean_worktree_days: u64,
    pub agent_idle_shutdown_minutes: u64,
    pub compact_completed_turns: bool,
    pub auto_clean_temp_uploads_hours: u64,
    pub voice_base_url: String,
    pub voice_model: String,
    pub voice_thinking_level: String, // "off" | "minimal" | "low" | "medium" | "high"
    pub voice_prompt: String,
    pub voice_record_mode: String, // "unlimited" | "chunked" | "limit"
    pub voice_segment_seconds: u64,
    pub has_voice_api_key: bool,
    pub tunnel_enabled: bool,
    pub tunnel_hostname: String,
    pub has_tunnel_token: bool,
    pub remote_auth_enabled: bool,
    /// Devices on the same network may connect without a tunnel.
    pub lan_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NameValuePair {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMcpServerConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub server_type: String, // "http" | "sse" | "stdio"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<Vec<NameValuePair>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Vec<NameValuePair>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskRecord {
    pub id: String,
    pub thread_id: String,
    pub prompt: String,
    pub run_at: String,
    pub cron: Option<String>,
    pub max_runs: Option<i64>,
    pub runs: i64,
    pub active: bool,
    pub paused: bool,
    pub created_at: String,
    pub last_run_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretSubmissionInput {
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormOption {
    pub value: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub field_type: Option<String>,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
    pub options: Vec<FormOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormReply {
    pub request_id: String,
    pub action: String, // "accept" | "decline" | "cancel"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<HashMap<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceStats {
    pub db_bytes: u64,
    pub wal_bytes: u64,
    pub event_count: i64,
    pub temp_uploads_bytes: u64,
    pub temp_uploads_count: u64,
    pub worktrees_count: u64,
    pub active_agent_sessions: u64,
    pub idle_agent_sessions: u64,
    pub daemon_memory_mb: f64,
    pub last_compacted_at: Option<String>,
    pub db_compaction_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceCleanupResult {
    pub before_db_bytes: u64,
    pub after_db_bytes: u64,
    pub reclaimed_bytes: i64,
    pub events_removed: u64,
    pub events_compacted: u64,
    pub images_stripped: u64,
    pub temp_files_removed: u64,
    pub temp_bytes_reclaimed: u64,
    pub idle_sessions_closed: u64,
    pub stats: MaintenanceStats,
}
