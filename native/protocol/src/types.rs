use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// HTTP / WebSocket header declaring the comma-separated list of `DriverKind`s a client understands.
/// Clients that omit this header (0.7.1 and older, and the archived web app) only receive legacy drivers.
pub const DRIVERS_HEADER: &str = "x-tavcode-drivers";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    Claude,
    Codex,
    Antigravity,
    Opencode,
    Pi,
    Grok,
}

impl DriverKind {
    /// As the interface shows it.
    pub fn label(&self) -> &'static str {
        match self {
            DriverKind::Claude => "Claude",
            DriverKind::Codex => "Codex",
            DriverKind::Antigravity => "Antigravity",
            DriverKind::Opencode => "OpenCode",
            DriverKind::Pi => "Pi",
            DriverKind::Grok => "Grok Build",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            DriverKind::Claude => "claude",
            DriverKind::Codex => "codex",
            DriverKind::Antigravity => "antigravity",
            DriverKind::Opencode => "opencode",
            DriverKind::Pi => "pi",
            DriverKind::Grok => "grok",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(DriverKind::Claude),
            "codex" => Some(DriverKind::Codex),
            "antigravity" => Some(DriverKind::Antigravity),
            "opencode" => Some(DriverKind::Opencode),
            "pi" => Some(DriverKind::Pi),
            "grok" => Some(DriverKind::Grok),
            _ => None,
        }
    }

    /// Drivers known to 0.7.1 and older clients (and the archived web app).
    pub const LEGACY: [DriverKind; 3] = [
        DriverKind::Claude,
        DriverKind::Codex,
        DriverKind::Antigravity,
    ];

    pub const ALL: [DriverKind; 6] = [
        DriverKind::Claude,
        DriverKind::Codex,
        DriverKind::Antigravity,
        DriverKind::Opencode,
        DriverKind::Pi,
        DriverKind::Grok,
    ];

    /// Value sent in [`DRIVERS_HEADER`] by clients and daemons built from this protocol.
    pub const ALL_HEADER_VALUE: &'static str = "claude,codex,antigravity,opencode,pi,grok";

    const fn bit(self) -> u8 {
        match self {
            DriverKind::Claude => 1 << 0,
            DriverKind::Codex => 1 << 1,
            DriverKind::Antigravity => 1 << 2,
            DriverKind::Opencode => 1 << 3,
            DriverKind::Pi => 1 << 4,
            DriverKind::Grok => 1 << 5,
        }
    }

    /// Whether tavcode can install and update this driver's ACP package via npm.
    pub fn installable_via_npm(&self) -> bool {
        !matches!(self, DriverKind::Antigravity)
    }

    /// Whether tavcode can query subscription quota or local token usage logs for this driver.
    pub fn supports_usage(&self) -> bool {
        matches!(
            self,
            DriverKind::Claude | DriverKind::Codex | DriverKind::Antigravity
        )
    }

    /// Whether this driver honors permission modes over ACP.
    pub fn supports_runtime_mode(&self) -> bool {
        !matches!(self, DriverKind::Pi)
    }

    /// The mode a conversation of this driver runs in. An agent that never asks for approval
    /// has full access whatever is recorded, so a lower mode is refused instead of promised.
    pub fn resolve_runtime_mode(&self, wanted: Option<RuntimeMode>) -> Result<RuntimeMode, String> {
        match wanted {
            _ if self.supports_runtime_mode() => Ok(wanted.unwrap_or(RuntimeMode::Auto)),
            None | Some(RuntimeMode::FullAccess) => Ok(RuntimeMode::FullAccess),
            Some(_) => Err("Pi 不會在執行前詢問，只能以「完整存取」使用。請先把存取權限改成「完整存取」。".into()),
        }
    }

    pub fn default_badge(&self) -> &'static str {
        match self {
            DriverKind::Claude => "CL",
            DriverKind::Codex => "CX",
            DriverKind::Antigravity => "AG",
            DriverKind::Opencode => "OC",
            DriverKind::Pi => "PI",
            DriverKind::Grok => "GK",
        }
    }
}

/// Bitset of drivers a client or paired daemon understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DriverSet(u8);

impl DriverSet {
    pub const EMPTY: Self = Self(0);
    pub const LEGACY: Self = Self(
        DriverKind::Claude.bit() | DriverKind::Codex.bit() | DriverKind::Antigravity.bit(),
    );
    pub const ALL: Self = Self(
        DriverKind::Claude.bit()
            | DriverKind::Codex.bit()
            | DriverKind::Antigravity.bit()
            | DriverKind::Opencode.bit()
            | DriverKind::Pi.bit()
            | DriverKind::Grok.bit(),
    );

    pub const fn contains(self, driver: DriverKind) -> bool {
        (self.0 & driver.bit()) != 0
    }

    pub fn contains_str(self, name: &str) -> bool {
        DriverKind::from_str_opt(name).is_some_and(|d| self.contains(d))
    }

    pub const fn is_all(self) -> bool {
        self.0 == Self::ALL.0
    }

    /// Parses a comma-separated driver list (ignoring unknown future driver names).
    /// Returns `None` if `raw` is blank.
    pub fn parse_list(raw: &str) -> Option<Self> {
        if raw.trim().is_empty() {
            return None;
        }
        let mut bits = 0u8;
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(driver) = DriverKind::from_str_opt(&trimmed.to_ascii_lowercase()) {
                bits |= driver.bit();
            }
        }
        Some(Self(bits))
    }

    /// Resolves supported drivers from header first, then query parameter, defaulting to [`Self::LEGACY`].
    pub fn from_header_or_query(header: Option<&str>, query: Option<&str>) -> Self {
        header
            .and_then(Self::parse_list)
            .or_else(|| query.and_then(Self::parse_list))
            .unwrap_or(Self::LEGACY)
    }
}

/// Deserializes a JSON array while skipping elements that fail to decode (for example,
/// items from a newer peer carrying a `DriverKind` this version does not recognize).
pub fn deserialize_skip_unknown<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let items = Vec::<Value>::deserialize(deserializer)?;
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<T>(item).ok())
        .collect())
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
    /// As the interface shows it.
    pub fn label(&self) -> &'static str {
        match self {
            RuntimeMode::ApprovalRequired => "逐次核准",
            RuntimeMode::AutoAcceptEdits => "自動允許編輯",
            RuntimeMode::Auto => "自動執行",
            RuntimeMode::FullAccess => "完整存取",
        }
    }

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
    /// As the interface shows it.
    pub fn label(&self) -> &'static str {
        match self {
            ThinkingLevel::Low => "低",
            ThinkingLevel::Medium => "中",
            ThinkingLevel::High => "高",
            ThinkingLevel::Xhigh => "極高",
            ThinkingLevel::Max => "最大",
        }
    }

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
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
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
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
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
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAutoResume {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<String>,
    pub resume_at: String,
    pub reason: String, // "limit_reached" | "quota_exhausted" | "manual"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub provider_instance_id: String,
    #[serde(default)]
    pub items: Vec<AutoResumeItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_count: Option<u32>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

/// Something an agent left running, which outlives its answer.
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub environment_id: String,
    #[serde(default)]
    pub environment_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub project_monogram: Option<String>,
    pub parent_thread_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    pub acp_session_id: Option<String>,
    #[serde(default = "default_thread_status")]
    pub status: ThreadStatus,
    /// Put away in the web app. Nothing else acts on it.
    #[serde(default)]
    pub settled: bool,
    /// The user needs no more reminding of how it ended. Whatever happens next undoes this.
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub unread: bool,
    pub auto_resume: Option<ThreadAutoResume>,
    #[serde(default)]
    pub diff_added: i64,
    #[serde(default)]
    pub diff_removed: i64,
    #[serde(default)]
    pub active_subagents: i64,
    #[serde(default)]
    pub total_subagents: i64,
    #[serde(default)]
    pub context_used: i64,
    #[serde(default)]
    pub context_max: i64,
    /// Only known while the agent's process lives, and never saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_tasks: Vec<ThreadBackgroundTask>,
    /// The agent has put a question to the user that is still open. Never saved either.
    #[serde(default)]
    pub asks: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub last_message_at: String,
}

impl Thread {
    /// The agent has answered, but goes on when something in the background ends.
    pub fn awaits_background(&self) -> bool {
        self.status == ThreadStatus::Idle && self.background_tasks.iter().any(|task| task.wakes)
    }
}

/// `P` is the payload: any JSON for the daemon, an object for the clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEvent<P = Value> {
    #[serde(default)]
    pub seq: i64,
    pub id: String,
    pub thread_id: String,
    pub kind: String,
    #[serde(default)]
    pub payload: P,
    #[serde(default)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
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
    #[serde(default, deserialize_with = "deserialize_skip_unknown")]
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
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    #[serde(default)]
    pub checked_at: String,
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
    pub thread_id: Option<String>,
    pub thread_title: Option<String>,
    pub label: String,
    #[serde(default)]
    pub command_line: String,
    pub cwd: Option<String>,
    #[serde(default)]
    pub ports: Vec<u16>,
    pub memory_mb: Option<f64>,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub status: String, // "running" | "orphan" | "detached"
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
    pub active_url: Option<String>,
    #[serde(default)]
    pub status: String, // "online" | "offline" | "connecting"
    pub version: Option<String>,
    pub last_seen_at: Option<String>,
    pub tunnel_hostname: Option<String>,
    #[serde(default)]
    pub tunnel_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileSummary {
    pub path: String,
    pub status: String, // "added" | "modified" | "deleted" | "renamed" | "untracked"
    #[serde(default)]
    pub added: i64,
    #[serde(default)]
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
    #[serde(default)]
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
    #[serde(default)]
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
#[serde(rename_all = "camelCase", default)]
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
    pub last_compacted_at: Option<String>,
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

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            environment_name: "Workstation".into(),
            appearance: "light".into(),
            active_theme_id: "default".into(),
            auto_start_daemon: false,
            close_to_tray: true,
            notifications_enabled: true,
            only_notify_when_needs_you: true,
            default_editor: "vscode".into(),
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
pub struct ToolInfo {
    pub id: String,
    pub label: String,
    pub status: String,
    pub version: Option<String>,
    pub path: Option<String>,
    #[serde(default)]
    pub managed: bool,
    pub percent: Option<u8>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeemedPairing {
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
pub struct CreateThreadInput {
    /// Chosen by the client so it can show the conversation before the reply arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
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
    pub isolation: Option<String>, // "shared" | "worktree"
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_pull: Option<bool>,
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
    /// Chosen by the client. Sending the same id twice sends the message once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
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
    pub mode: Option<String>, // "queue" | "steer"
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
pub struct ApprovalDecisionInput {
    pub request_id: String,
    pub decision: String, // "approve" | "approve_always" | "deny" | "deny_always"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSnapshot {
    pub environment: EnvironmentPeer,
    #[serde(default)]
    pub peers: Vec<EnvironmentPeer>,
    #[serde(default)]
    pub settings: AppSettings,
    #[serde(default, deserialize_with = "deserialize_skip_unknown")]
    pub instances: Vec<ProviderInstance>,
    #[serde(default, deserialize_with = "deserialize_skip_unknown")]
    pub runtimes: Vec<AcpRuntimeInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<Project>>,
    #[serde(default, deserialize_with = "deserialize_skip_unknown")]
    pub threads: Vec<Thread>,
    #[serde(default, deserialize_with = "deserialize_skip_unknown")]
    pub usage: Vec<ProviderUsageSnapshot>,
    #[serde(default)]
    pub processes: Vec<TrackedProcess>,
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
#[serde(
    tag = "type",
    rename_all = "snake_case",
    bound(deserialize = "P: Deserialize<'de> + Default")
)]
pub enum WsServerMessage<P = Value> {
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
        /// The start of the final reply, when the conversation has just finished.
        #[serde(skip_serializing_if = "Option::is_none")]
        reply: Option<String>,
    },
    ThreadDeleted {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    ThreadEvent {
        event: ThreadEvent<P>,
    },
    ThreadResync {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    /// A question in a conversation the client does not follow, so it can still announce it.
    FormRequested {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    InstancesUpdated {
        #[serde(default, deserialize_with = "deserialize_skip_unknown")]
        instances: Vec<ProviderInstance>,
    },
    RuntimesUpdated {
        #[serde(default, deserialize_with = "deserialize_skip_unknown")]
        runtimes: Vec<AcpRuntimeInfo>,
    },
    UsageUpdated {
        #[serde(default, deserialize_with = "deserialize_skip_unknown")]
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn driver_kind_roundtrip_and_capabilities() {
        for d in DriverKind::ALL {
            assert_eq!(DriverKind::from_str_opt(d.as_str()), Some(d));
            let wire = serde_json::to_value(d).unwrap();
            assert_eq!(wire, json!(d.as_str()));
            assert_eq!(serde_json::from_value::<DriverKind>(wire).unwrap(), d);
            assert!(!d.label().is_empty());
            assert!(!d.default_badge().is_empty());
        }
        assert_eq!(DriverKind::from_str_opt("unknown"), None);
        assert!(DriverKind::Claude.supports_usage());
        assert!(DriverKind::Codex.supports_usage());
        assert!(DriverKind::Antigravity.supports_usage());
        assert!(!DriverKind::Opencode.supports_usage());
        assert!(!DriverKind::Pi.supports_usage());
        assert!(!DriverKind::Grok.supports_usage());
        assert!(!DriverKind::Antigravity.installable_via_npm());
        assert!(DriverKind::Opencode.installable_via_npm());
        assert!(DriverKind::Pi.installable_via_npm());
        assert!(DriverKind::Grok.installable_via_npm());
        assert!(!DriverKind::Pi.supports_runtime_mode());
        assert_eq!(DriverKind::Pi.resolve_runtime_mode(None), Ok(RuntimeMode::FullAccess));
        assert_eq!(DriverKind::Pi.resolve_runtime_mode(Some(RuntimeMode::FullAccess)), Ok(RuntimeMode::FullAccess));
        for mode in [RuntimeMode::ApprovalRequired, RuntimeMode::AutoAcceptEdits, RuntimeMode::Auto] {
            assert!(DriverKind::Pi.resolve_runtime_mode(Some(mode)).is_err());
            assert_eq!(DriverKind::Opencode.resolve_runtime_mode(Some(mode)), Ok(mode));
        }
        assert_eq!(DriverKind::Claude.resolve_runtime_mode(None), Ok(RuntimeMode::Auto));
        assert!(DriverKind::Opencode.supports_runtime_mode());
        assert!(DriverKind::Grok.supports_runtime_mode());
    }

    #[test]
    fn bootstrap_and_ws_lists_skip_unknown_drivers() {
        let snap: BootstrapSnapshot = serde_json::from_value(json!({
            "environment": { "id": "env_1", "name": "Host", "isLocal": false, "urls": [], "status": "online", "tunnelRunning": false },
            "instances": [
                { "id": "i1", "name": "oc", "displayName": "OpenCode", "badge": "OC", "driver": "opencode", "configMode": "shared" },
                { "id": "i2", "name": "future", "displayName": "Future", "badge": "FU", "driver": "future_agent", "configMode": "shared" }
            ],
            "runtimes": [
                { "driver": "grok", "label": "Grok Build ACP", "packageName": "@xai-official/grok", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null },
                { "driver": "future_agent", "label": "Future ACP", "packageName": "future-acp", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null }
            ],
            "threads": [
                { "id": "t1", "environmentId": "env_1", "projectId": null, "projectName": null, "projectMonogram": null, "parentThreadId": null, "title": "Pi chat", "providerInstanceId": "i1", "providerDriver": "pi", "acpSessionId": null, "autoResume": null, "worktreePath": null, "branch": null },
                { "id": "t2", "environmentId": "env_1", "projectId": null, "projectName": null, "projectMonogram": null, "parentThreadId": null, "title": "Future chat", "providerInstanceId": "i2", "providerDriver": "future_agent", "acpSessionId": null, "autoResume": null, "worktreePath": null, "branch": null }
            ],
            "usage": [
                { "environmentId": "env_1", "environmentName": "Host", "providerInstanceId": "i1", "providerInstanceName": "claude", "driver": "claude", "displayName": "Claude" },
                { "environmentId": "env_1", "environmentName": "Host", "providerInstanceId": "i2", "providerInstanceName": "future", "driver": "future_agent", "displayName": "Future" }
            ]
        })).unwrap();
        assert_eq!(snap.instances.len(), 1);
        assert_eq!(snap.instances[0].driver, DriverKind::Opencode);
        assert_eq!(snap.runtimes.len(), 1);
        assert_eq!(snap.runtimes[0].driver, DriverKind::Grok);
        assert_eq!(snap.threads.len(), 1);
        assert_eq!(snap.threads[0].provider_driver, DriverKind::Pi);
        assert_eq!(snap.usage.len(), 1);
        assert_eq!(snap.usage[0].driver, DriverKind::Claude);

        let ws: WsServerMessage = serde_json::from_value(json!({
            "type": "runtimes_updated",
            "runtimes": [
                { "driver": "pi", "label": "Pi ACP", "packageName": "pi-acp", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null },
                { "driver": "future_agent", "label": "Future", "packageName": "x", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null }
            ]
        })).unwrap();
        match ws {
            WsServerMessage::RuntimesUpdated { runtimes } => {
                assert_eq!(runtimes.len(), 1);
                assert_eq!(runtimes[0].driver, DriverKind::Pi);
            }
            _ => panic!("expected RuntimesUpdated"),
        }

        let report: TokenUsageReport = serde_json::from_value(json!({
            "environmentId": "env_1",
            "environmentName": "Host",
            "today": "2027-01-02",
            "rows": [
                { "day": "2027-01-02", "driver": "claude", "source": "s", "account": "a", "model": "m", "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0, "cost": null },
                { "day": "2027-01-02", "driver": "future_agent", "source": "s", "account": "a", "model": "m", "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0, "cost": null }
            ]
        })).unwrap();
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].driver, DriverKind::Claude);
    }
}
