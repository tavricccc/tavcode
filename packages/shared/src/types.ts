export type DriverKind = "claude" | "codex" | "antigravity";

export type ConfigMode = "shared" | "isolated";

export type RuntimeMode =
  | "approval-required"
  | "auto-accept-edits"
  | "auto"
  | "full-access";

export type ThinkingLevel = "low" | "medium" | "high" | "xhigh" | "max";

export interface ProviderModelInfo {
  id: string;
  label: string;
  thinkingLevels?: ThinkingLevel[];
  defaultThinkingLevel?: ThinkingLevel;
  favorite?: boolean;
}

export interface ProviderInstance {
  id: string;
  /** Unique human-friendly alias used by users & MCP delegate_task (e.g. "shared", "nice", "codex-work"). */
  name: string;
  /** UI display label (defaults to name). */
  displayName: string;
  /** Short 2-3 char badge shown on icons/sidebar rows (e.g. "SH", "NI", "CD"). */
  badge: string;
  driver: DriverKind;
  enabled: boolean;
  showInUsage: boolean;
  /** "shared" uses host default config (~/.claude, ~/.codex, default AGY); "isolated" uses dedicated instance dir. */
  configMode: ConfigMode;
  /** When isolated, hard-link/junction host global rules, skills, plugins, and settings (never auth/sessions). */
  shareHostConfig?: boolean;
  /** Optional custom config folder override. */
  configDir?: string;
  /** Optional separate account folder when isolated. */
  accountDir?: string;
  /** Optional command override (defaults to managed ACP runtime binary). */
  command?: string;
  launchArgs?: string[];
  env?: Record<string, string>;
  defaultModel?: string;
  models?: ProviderModelInfo[];
  accountEmail?: string;
  planLabel?: string;
  cliVersion?: string;
  signedIn?: boolean;
  createdAt: string;
  updatedAt: string;
}

/** A program on the device that the agents need or can use, such as Node.js. */
export interface ToolInfo {
  id: string;
  label: string;
  status: "installed" | "missing" | "installing" | "error";
  version?: string | null;
  path?: string | null;
  /** True when tavcode installed this copy itself. */
  managed: boolean;
  /** Download progress; absent while preparing or unpacking. */
  percent?: number | null;
  error?: string | null;
}

/** A folder an account reads its settings from or keeps its sign-in in. */
export interface StorageLocation {
  kind: "all" | "config" | "account";
  path: string;
  exists: boolean;
}

export interface AcpRuntimeInfo {
  driver: DriverKind;
  label: string;
  packageName: string;
  installedVersion: string | null;
  latestVersion: string | null;
  binaryPath: string | null;
  customBinaryPath: string | null;
  status: "installed" | "missing" | "updating" | "error";
  error?: string;
  lastCheckedAt: string | null;
}

export interface Project {
  repoKey?: string;
  /** The folder no longer exists on its device. */
  missing?: boolean;
  id: string;
  environmentId: string;
  name: string;
  monogram: string;
  path: string;
  createdAt: string;
  updatedAt: string;
}

export type ThreadStatus =
  | "idle"
  | "running"
  | "waiting_subagent"
  | "needs_approval"
  | "error"
  | "stopped";

export interface AutoResumeItem {
  id: string;
  /** Already attempted, unlike messages added while waiting for the reset. */
  attempted?: boolean;
  content: string;
  attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
  createdAt: string;
}

export interface ThreadAutoResume {
  resumeAt: string;
  reason: "limit_reached" | "quota_exhausted" | "manual";
  detail?: string;
  providerInstanceId: string;
  items: AutoResumeItem[];
  retryCount?: number;
  createdAt: string;
  updatedAt: string;
}

export interface Thread {
  id: string;
  environmentId: string;
  environmentName: string;
  projectId: string | null;
  projectName: string | null;
  projectMonogram: string | null;
  parentThreadId: string | null;
  title: string;
  cwd: string;
  worktreePath: string | null;
  branch: string | null;
  baseCommit?: string | null;
  providerInstanceId: string;
  providerInstanceName: string;
  providerDriver: DriverKind;
  providerBadge: string;
  model: string;
  thinkingLevel: ThinkingLevel;
  runtimeMode: RuntimeMode;
  acpSessionId: string | null;
  status: ThreadStatus;
  settled: boolean;
  unread: boolean;
  autoResume?: ThreadAutoResume | null;
  diffAdded: number;
  diffRemoved: number;
  activeSubagents: number;
  totalSubagents: number;
  contextUsed: number;
  contextMax: number;
  createdAt: string;
  updatedAt: string;
  lastMessageAt: string;
}

export type ThreadEventKind =
  | "user_message"
  | "assistant_delta"
  | "assistant_message"
  | "thinking_delta"
  | "plan"
  | "tool_call"
  | "tool_update"
  | "approval_request"
  | "approval_resolved"
  | "form_request"
  | "form_resolved"
  | "secret_request"
  | "secret_resolved"
  | "status_change"
  | "subagent_spawned"
  | "subagent_completed"
  | "context_compacted"
  | "html_render"
  | "error"
  | "system_notice";

export interface ThreadEvent {
  seq: number;
  id: string;
  threadId: string;
  kind: ThreadEventKind;
  payload: Record<string, unknown>;
  createdAt: string;
}

export interface UsageWindow {
  id: string;
  kind: "session" | "weekly" | "monthly" | "scoped";
  label: string;
  usedPercent: number;
  resetsAt?: string;
  /** Set when the quota covers one model only, so other models can keep running. */
  model?: string;
}

export interface ProviderUsageSnapshot {
  environmentId: string;
  environmentName: string;
  providerInstanceId: string;
  providerInstanceName: string;
  driver: DriverKind;
  displayName: string;
  badge: string;
  available: boolean;
  reason?: string;
  message?: string;
  windows: UsageWindow[];
  checkedAt: string;
}

export interface TokenUsageRow {
  day: string;
  driver: DriverKind;
  source: string;
  account: string;
  model: string;
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  /** Estimated dollars at public API prices. Null for a model without one. */
  cost: number | null;
}

/** One device's tokens per day, account and model. */
export interface TokenUsageReport {
  environmentId: string;
  environmentName: string;
  today: string;
  rows: TokenUsageRow[];
}

export interface TrackedProcess {
  id: string;
  environmentId: string;
  environmentName: string;
  pid: number;
  creationTime: string;
  threadId: string | null;
  threadTitle: string | null;
  label: string;
  commandLine: string;
  cwd: string | null;
  ports: number[];
  memoryMb: number | null;
  startedAt: string;
  status: "running" | "orphan" | "detached";
}

export interface EnvironmentPeer {
  id: string;
  name: string;
  isLocal: boolean;
  urls: string[];
  activeUrl: string | null;
  status: "online" | "offline" | "connecting";
  version: string | null;
  lastSeenAt: string | null;
  tunnelHostname: string | null;
  tunnelRunning: boolean;
}

export interface DiffFileSummary {
  path: string;
  status: "added" | "modified" | "deleted" | "renamed" | "untracked";
  added: number;
  removed: number;
  oldPath?: string;
}

export interface FileEntry {
  name: string;
  path: string;
  isDirectory: boolean;
  size?: number;
}

export interface ThreadEntryItem {
  name: string;
  /** Relative path from the anchor directory (used as `subpath` for drill-down). */
  subpath: string;
  /** Canonical path on the owning device. */
  path: string;
  isDirectory: boolean;
  size?: number;
  mimeType?: string;
  isImage?: boolean;
}

export interface ThreadEntryResponse {
  kind: "file" | "directory";
  name: string;
  /** Canonical path of this entry on the owning device. */
  path: string;
  /** Canonical anchor path (the mentioned path or workspace root). */
  rootPath: string;
  /** Current relative subpath from rootPath ("" when at rootPath). */
  subpath: string;
  /** Parent relative subpath if not at rootPath, else null. */
  parentSubpath: string | null;
  size?: number;
  mimeType?: string;
  isImage?: boolean;
  entries?: ThreadEntryItem[];
}

/** Compatible with T3 Code Theme JSON v1. */
export interface ThemeJsonV1 {
  version: 1;
  name: string;
  appearance: "light" | "dark";
  canvas?: string;
  accent?: string;
  colors: Record<string, string>;
  variants?: {
    light?: Record<string, string>;
    dark?: Record<string, string>;
  };
  css?: string;
}

export type VoiceRecordMode = "unlimited" | "chunked" | "limit";

export interface AppSettings {
  environmentName: string;
  appearance: "light" | "dark" | "system";
  activeThemeId: string;
  autoStartDaemon: boolean;
  closeToTray: boolean;
  notificationsEnabled: boolean;
  onlyNotifyWhenNeedsYou: boolean;
  defaultEditor: string;
  autoCompactIdleMinutes: number;
  autoCompactMinTokens: number;
  autoResumeEnabled: boolean;
  autoCleanMergedWorktrees: boolean;
  autoCleanWorktreeDays: number;
  agentIdleShutdownMinutes: number;
  compactCompletedTurns: boolean;
  autoCleanTempUploadsHours: number;
  voiceBaseUrl: string;
  voiceModel: string;
  voiceThinkingLevel: "off" | "minimal" | "low" | "medium" | "high";
  voicePrompt: string;
  voiceRecordMode: VoiceRecordMode;
  voiceSegmentSeconds: number;
  hasVoiceApiKey: boolean;
  tunnelEnabled: boolean;
  tunnelHostname: string;
  hasTunnelToken: boolean;
  remoteAuthEnabled: boolean;
  /** Missing on background services that cannot listen on the network themselves. */
  lanEnabled?: boolean;
}

export interface CustomMcpServerConfig {
  name: string;
  type: "http" | "sse" | "stdio";
  url?: string;
  headers?: Array<{ name: string; value: string }>;
  command?: string;
  args?: string[];
  env?: Array<{ name: string; value: string }>;
  enabled?: boolean;
}

export interface ScheduledTaskRecord {
  id: string;
  threadId: string;
  prompt: string;
  runAt: string;
  cron?: string | null;
  maxRuns?: number | null;
  runs: number;
  active: boolean;
  createdAt: string;
  lastRunAt?: string | null;
}

export interface SecretSubmissionInput {
  requestId: string;
  value?: string;
  cancelled?: boolean;
}

export interface FormField {
  id: string;
  title: string;
  description?: string;
  type?: "string" | "boolean" | "number" | "integer";
  required: boolean;
  defaultValue?: string | number | boolean;
  minimum?: number;
  maximum?: number;
  options: { value: string; label: string; description?: string }[];
}
export type FormFieldValue = string | number | boolean;
export interface FormReply {
  requestId: string;
  action: "accept" | "decline" | "cancel";
  content?: Record<string, FormFieldValue>;
}

export interface MaintenanceStats {
  dbBytes: number;
  walBytes: number;
  eventCount: number;
  tempUploadsBytes: number;
  tempUploadsCount: number;
  worktreesCount: number;
  activeAgentSessions: number;
  idleAgentSessions: number;
  daemonMemoryMb: number;
  lastCompactedAt: string | null;
  dbCompactionVersion: string | null;
}

export interface MaintenanceCleanupResult {
  beforeDbBytes: number;
  afterDbBytes: number;
  reclaimedBytes: number;
  eventsRemoved: number;
  eventsCompacted: number;
  imagesStripped: number;
  tempFilesRemoved: number;
  tempBytesReclaimed: number;
  idleSessionsClosed: number;
  stats: MaintenanceStats;
}

export type UpdateState = {
  version: string;
  automatic: boolean;
  stage: "disabled" | "idle" | "checking" | "current" | "downloading" | "ready" | "installing" | "error";
  next?: string;
  percent?: number;
  message?: string;
};
