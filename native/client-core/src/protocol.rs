use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub const DEFAULT_DAEMON_PORT: u16 = 4380;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    Claude,
    Codex,
    Antigravity,
}

impl DriverKind {
    pub fn label(&self) -> &'static str {
        match self {
            DriverKind::Claude => "Claude",
            DriverKind::Codex => "Codex",
            DriverKind::Antigravity => "Antigravity",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            DriverKind::Claude => "claude",
            DriverKind::Codex => "codex",
            DriverKind::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigMode {
    Shared,
    Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeMode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

impl RuntimeMode {
    pub fn label(&self) -> &'static str {
        match self {
            RuntimeMode::ApprovalRequired => "逐次核准",
            RuntimeMode::AutoAcceptEdits => "自動允許編輯",
            RuntimeMode::Auto => "自動執行",
            RuntimeMode::FullAccess => "完整存取",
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
    pub fn label(&self) -> &'static str {
        match self {
            ThinkingLevel::Low => "低",
            ThinkingLevel::Medium => "中",
            ThinkingLevel::High => "高",
            ThinkingLevel::Xhigh => "極高",
            ThinkingLevel::Max => "最大",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelInfo {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub thinking_levels: Option<Vec<ThinkingLevel>>,
    #[serde(default)]
    pub default_thinking_level: Option<ThinkingLevel>,
    #[serde(default)]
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
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub show_in_usage: bool,
    pub config_mode: ConfigMode,
    #[serde(default)]
    pub share_host_config: Option<bool>,
    #[serde(default)]
    pub config_dir: Option<String>,
    #[serde(default)]
    pub account_dir: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub launch_args: Option<Vec<String>>,
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub models: Option<Vec<ProviderModelInfo>>,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub plan_label: Option<String>,
    #[serde(default)]
    pub cli_version: Option<String>,
    #[serde(default)]
    pub signed_in: Option<bool>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRuntimeInfo {
    pub driver: DriverKind,
    pub label: String,
    pub package_name: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub binary_path: Option<String>,
    #[serde(default)]
    pub custom_binary_path: Option<String>,
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    #[serde(default)]
    pub repo_key: Option<String>,
    /// The folder no longer exists on its device.
    #[serde(default)]
    pub missing: bool,
    pub id: String,
    pub environment_id: String,
    pub name: String,
    pub monogram: String,
    pub path: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DirListing {
    pub dir: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub entries: Vec<DirListingEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DirListingEntry {
    pub name: String,
    pub path: String,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInput {
    pub name: String,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawnMessage {
    pub content: String,
    pub attachments: Option<Vec<AttachmentInput>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResumeItem {
    pub id: String,
    #[serde(default)]
    pub attempted: Option<bool>,
    pub content: String,
    #[serde(default)]
    pub attachments: Option<Vec<AttachmentInput>>,
    #[serde(default)]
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
    pub reason: String,
    #[serde(default)]
    pub detail: Option<String>,
    pub provider_instance_id: String,
    #[serde(default)]
    pub items: Vec<AutoResumeItem>,
    #[serde(default)]
    pub retry_count: Option<u32>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

/// Something the agent left running, which outlives its answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadBackgroundTask {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub started_at: String,
    /// The agent continues by itself when the task ends.
    #[serde(default)]
    pub wakes: bool,
    #[serde(default)]
    pub can_stop: bool,
}

impl Thread {
    /// The agent has answered, but goes on when something in the background ends.
    pub fn awaits_background(&self) -> bool {
        self.status == ThreadStatus::Idle && self.background_tasks.iter().any(|task| task.wakes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub environment_id: String,
    #[serde(default)]
    pub environment_name: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub project_monogram: Option<String>,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_commit: Option<String>,
    pub provider_instance_id: String,
    #[serde(default)]
    pub provider_instance_name: String,
    pub provider_driver: DriverKind,
    #[serde(default)]
    pub provider_badge: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_thinking")]
    pub thinking_level: ThinkingLevel,
    #[serde(default = "default_runtime_mode")]
    pub runtime_mode: RuntimeMode,
    #[serde(default)]
    pub acp_session_id: Option<String>,
    #[serde(default = "default_thread_status")]
    pub status: ThreadStatus,
    /// The user needs no more reminding of how it ended.
    #[serde(default)]
    pub dismissed: bool,
    /// The agent has put a question to the user that is still open.
    #[serde(default)]
    pub asks: bool,
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub auto_resume: Option<ThreadAutoResume>,
    #[serde(default)]
    pub diff_added: i64,
    #[serde(default)]
    pub diff_removed: i64,
    #[serde(default)]
    pub active_subagents: u32,
    #[serde(default)]
    pub total_subagents: u32,
    #[serde(default)]
    pub context_used: i64,
    #[serde(default)]
    pub context_max: i64,
    #[serde(default)]
    pub background_tasks: Vec<ThreadBackgroundTask>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub last_message_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEvent {
    #[serde(default)]
    pub seq: i64,
    pub id: String,
    pub thread_id: String,
    pub kind: String,
    #[serde(default)]
    pub payload: HashMap<String, Value>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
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
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    #[serde(default)]
    pub checked_at: String,
}

/// What one model used from one conversation folder on one day.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageRow {
    pub day: String,
    pub driver: DriverKind,
    pub source: String,
    pub account: String,
    pub model: String,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    #[serde(default)]
    pub cost: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageReport {
    pub environment_id: String,
    pub environment_name: String,
    pub today: String,
    pub rows: Vec<TokenUsageRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedProcess {
    pub id: String,
    pub environment_id: String,
    #[serde(default)]
    pub environment_name: String,
    pub pid: u32,
    #[serde(default)]
    pub creation_time: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub thread_title: Option<String>,
    pub label: String,
    #[serde(default)]
    pub command_line: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub ports: Vec<u16>,
    #[serde(default)]
    pub memory_mb: Option<f64>,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMembers {
    pub mobiles: Vec<String>,
    #[serde(default)]
    pub revoked: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerConnectionGrant {
    pub id: String,
    #[serde(default)]
    pub urls: Vec<String>,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSearchMatch {
    pub thread_id: String,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub match_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceStats {
    #[serde(default)]
    pub db_bytes: u64,
    #[serde(default)]
    pub wal_bytes: u64,
    #[serde(default)]
    pub event_count: i64,
    #[serde(default)]
    pub temp_uploads_bytes: u64,
    #[serde(default)]
    pub temp_uploads_count: u64,
    #[serde(default)]
    pub worktrees_count: u64,
    #[serde(default)]
    pub active_agent_sessions: u64,
    #[serde(default)]
    pub idle_agent_sessions: u64,
    #[serde(default)]
    pub daemon_memory_mb: f64,
    #[serde(default)]
    pub last_compacted_at: Option<String>,
    #[serde(default)]
    pub db_compaction_version: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceCleanupResult {
    #[serde(default)]
    pub before_db_bytes: u64,
    #[serde(default)]
    pub after_db_bytes: u64,
    #[serde(default)]
    pub reclaimed_bytes: i64,
    #[serde(default)]
    pub events_removed: u64,
    #[serde(default)]
    pub events_compacted: u64,
    #[serde(default)]
    pub images_stripped: u64,
    #[serde(default)]
    pub temp_files_removed: u64,
    #[serde(default)]
    pub temp_bytes_reclaimed: u64,
    #[serde(default)]
    pub idle_sessions_closed: u64,
    #[serde(default)]
    pub stats: MaintenanceStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: String,
    pub label: String,
    pub status: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageLocation {
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelRestartResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentPeer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub active_url: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub tunnel_hostname: Option<String>,
    #[serde(default)]
    pub tunnel_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileSummary {
    pub path: String,
    pub status: String,
    #[serde(default)]
    pub added: i64,
    #[serde(default)]
    pub removed: i64,
    #[serde(default)]
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEntryItem {
    pub name: String,
    pub subpath: String,
    pub path: String,
    pub is_directory: bool,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub is_image: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEntryResponse {
    pub kind: String, // "directory" | "file"
    pub name: String,
    pub path: String,
    pub root_path: String,
    #[serde(default)]
    pub subpath: String,
    #[serde(default)]
    pub parent_subpath: Option<String>,
    #[serde(default)]
    pub entries: Option<Vec<ThreadEntryItem>>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub is_image: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContentResponse {
    pub path: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub binary: Option<bool>,
    #[serde(default)]
    pub truncated: Option<bool>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub encoding: Option<String>,
    #[serde(default)]
    pub data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffResponse {
    pub path: String,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeVariants {
    #[serde(default)]
    pub light: Option<HashMap<String, String>>,
    #[serde(default)]
    pub dark: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeJsonV1 {
    pub version: u8,
    pub name: String,
    pub appearance: String,
    #[serde(default)]
    pub canvas: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub colors: HashMap<String, String>,
    #[serde(default)]
    pub variants: Option<ThemeVariants>,
    #[serde(default)]
    pub css: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_env_name")]
    pub environment_name: String,
    #[serde(default = "default_appearance")]
    pub appearance: String,
    #[serde(default = "default_theme_id")]
    pub active_theme_id: String,
    #[serde(default)]
    pub auto_start_daemon: bool,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub only_notify_when_needs_you: bool,
    #[serde(default = "default_editor")]
    pub default_editor: String,
    #[serde(default)]
    pub auto_compact_idle_minutes: u32,
    #[serde(default)]
    pub auto_compact_min_tokens: u32,
    #[serde(default)]
    pub auto_resume_enabled: bool,
    #[serde(default)]
    pub auto_clean_merged_worktrees: bool,
    #[serde(default)]
    pub auto_clean_worktree_days: u32,
    #[serde(default)]
    pub agent_idle_shutdown_minutes: u32,
    #[serde(default)]
    pub compact_completed_turns: bool,
    #[serde(default)]
    pub auto_clean_temp_uploads_hours: u32,
    #[serde(default)]
    pub voice_base_url: String,
    #[serde(default)]
    pub voice_model: String,
    #[serde(default)]
    pub voice_thinking_level: String,
    #[serde(default)]
    pub voice_prompt: String,
    #[serde(default)]
    pub voice_record_mode: String,
    #[serde(default)]
    pub voice_segment_seconds: u64,
    #[serde(default)]
    pub has_voice_api_key: bool,
    #[serde(default)]
    pub lan_enabled: bool,
    #[serde(default)]
    pub tunnel_enabled: bool,
    #[serde(default)]
    pub tunnel_hostname: String,
    #[serde(default)]
    pub has_tunnel_token: bool,
    #[serde(default)]
    pub remote_auth_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            environment_name: default_env_name(),
            appearance: default_appearance(),
            active_theme_id: default_theme_id(),
            auto_start_daemon: false,
            close_to_tray: true,
            notifications_enabled: true,
            only_notify_when_needs_you: true,
            default_editor: default_editor(),
            auto_compact_idle_minutes: 0,
            auto_compact_min_tokens: 0,
            auto_resume_enabled: true,
            auto_clean_merged_worktrees: false,
            auto_clean_worktree_days: 7,
            agent_idle_shutdown_minutes: 60,
            compact_completed_turns: false,
            auto_clean_temp_uploads_hours: 24,
            voice_base_url: String::new(),
            voice_model: String::new(),
            voice_thinking_level: "off".to_string(),
            voice_prompt: String::new(),
            voice_record_mode: "unlimited".into(),
            voice_segment_seconds: 60,
            has_voice_api_key: false,
            lan_enabled: false,
            tunnel_enabled: false,
            tunnel_hostname: String::new(),
            has_tunnel_token: false,
            remote_auth_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSnapshot {
    pub environment: EnvironmentPeer,
    #[serde(default)]
    pub peers: Vec<EnvironmentPeer>,
    #[serde(default)]
    pub settings: AppSettings,
    #[serde(default)]
    pub instances: Vec<ProviderInstance>,
    #[serde(default)]
    pub runtimes: Vec<AcpRuntimeInfo>,
    #[serde(default)]
    pub projects: Option<Vec<Project>>,
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub usage: Vec<ProviderUsageSnapshot>,
    #[serde(default)]
    pub processes: Vec<TrackedProcess>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonHealthResponse {
    pub ok: bool,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub environment_id: Option<String>,
    #[serde(default)]
    pub supports_idle_shutdown: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedSelection {
    pub provider_instance_id: String,
    pub runtime_mode: RuntimeMode,
    pub model: String,
    pub thinking_level: ThinkingLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageInput {
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_selection: Option<ExpectedSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<AttachmentInput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<RuntimeMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateThreadInput {
    pub auto_pull: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isolation: Option<String>,
    pub provider_instance_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<RuntimeMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<AttachmentInput>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstanceInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_in_usage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_mode: Option<ConfigMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_host_config: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecisionInput {
    pub request_id: String,
    pub decision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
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
pub struct SecretSubmissionInput {
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingBundle {
    pub environment_id: String,
    pub environment_name: String,
    #[serde(default)]
    pub urls: Vec<String>,
    pub pairing_code: String,
    #[serde(default)]
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeemedPairing {
    #[serde(default)]
    pub group_id: Option<String>,
    pub environment_id: String,
    #[serde(default)]
    pub environment_name: String,
    pub token: String,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceInput {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    pub driver: DriverKind,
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
    pub show_in_usage: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedTempFile {
    pub name: String,
    pub mime_type: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadTempResponse {
    pub files: Vec<UploadedTempFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPageResponse {
    #[serde(default)]
    pub commands: Option<ThreadEvent>,
    pub events: Vec<ThreadEvent>,
    #[serde(default)]
    pub turns: Vec<ThreadEvent>,
    #[serde(default)]
    pub before: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub version: String,
    pub automatic: bool,
    pub stage: String,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsClientMessage {
    SubscribeThread {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "afterSeq", skip_serializing_if = "Option::is_none")]
        after_seq: Option<i64>,
    },
    UnsubscribeThread {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    Ping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsServerMessage {
    Hello {
        #[serde(rename = "environmentId")]
        environment_id: String,
        #[serde(rename = "environmentName")]
        environment_name: String,
        version: String,
        #[serde(rename = "supportsThreadResync", default)]
        supports_thread_resync: bool,
    },
    Pong,
    ThreadUpsert {
        thread: Thread,
        #[serde(default)]
        reply: Option<String>,
    },
    ThreadDeleted {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    ThreadEvent {
        event: ThreadEvent,
    },
    ThreadResync {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    FormRequested {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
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

fn default_true() -> bool {
    true
}

fn default_thinking() -> ThinkingLevel {
    ThinkingLevel::Medium
}

fn default_runtime_mode() -> RuntimeMode {
    RuntimeMode::AutoAcceptEdits
}

fn default_thread_status() -> ThreadStatus {
    ThreadStatus::Idle
}

fn default_env_name() -> String {
    "Workstation".to_string()
}

fn default_appearance() -> String {
    "light".to_string()
}

fn default_theme_id() -> String {
    "default".to_string()
}

fn default_editor() -> String {
    "vscode".to_string()
}
