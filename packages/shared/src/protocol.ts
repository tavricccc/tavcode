import type {
  AcpRuntimeInfo,
  AppSettings,
  ConfigMode,
  DriverKind,
  EnvironmentPeer,
  Project,
  ProviderInstance,
  ProviderUsageSnapshot,
  RuntimeMode,
  ThinkingLevel,
  Thread,
  ThreadEvent,
  TrackedProcess,
} from "./types.js";

export const APP_VERSION = "0.5.3";
export const DEFAULT_DAEMON_PORT = 4380;

export interface CreateThreadInput {
  environmentId?: string;
  projectId?: string | null;
  parentThreadId?: string | null;
  title?: string;
  cwd: string;
  isolation?: "shared" | "worktree";
  providerInstanceId: string;
  model?: string;
  thinkingLevel?: ThinkingLevel;
  runtimeMode?: RuntimeMode;
  initialPrompt?: string;
  attachments?: SendMessageInput["attachments"];
  autoPull?: boolean;
}

export interface SendMessageInput {
  content: string;
  /** Reject a stale composer without changing the thread or cancelling a running provider. */
  expectedSelection?: Pick<Thread, "providerInstanceId" | "runtimeMode" | "model" | "thinkingLevel">;
  attachments?: Array<{
    name: string;
    mimeType: string;
    dataUrl?: string;
    path?: string;
  }>;
  model?: string;
  thinkingLevel?: ThinkingLevel;
  runtimeMode?: RuntimeMode;
  providerInstanceId?: string;
  mode?: "queue" | "steer";
}

export interface CreateInstanceInput {
  name: string;
  displayName?: string;
  badge?: string;
  driver: DriverKind;
  configMode: ConfigMode;
  shareHostConfig?: boolean;
  configDir?: string;
  accountDir?: string;
  command?: string;
  launchArgs?: string[];
  env?: Record<string, string>;
  defaultModel?: string;
  showInUsage?: boolean;
}

export interface UpdateInstanceInput {
  name?: string;
  displayName?: string;
  badge?: string;
  enabled?: boolean;
  showInUsage?: boolean;
  configMode?: ConfigMode;
  shareHostConfig?: boolean;
  configDir?: string;
  accountDir?: string;
  command?: string;
  launchArgs?: string[];
  env?: Record<string, string>;
  defaultModel?: string;
}

export interface ApprovalDecisionInput {
  requestId: string;
  decision: "approve" | "approve_always" | "deny" | "deny_always";
  optionId?: string;
}

export interface PairingBundle {
  environmentId: string;
  environmentName: string;
  urls: string[];
  pairingCode: string;
  expiresAt: string;
}

export interface BootstrapSnapshot {
  environment: EnvironmentPeer;
  peers: EnvironmentPeer[];
  settings: AppSettings;
  instances: ProviderInstance[];
  runtimes: AcpRuntimeInfo[];
  projects?: Project[];
  threads: Thread[];
  usage: ProviderUsageSnapshot[];
  processes: TrackedProcess[];
}

export type WsClientMessage =
  | { type: "subscribe_thread"; threadId: string; afterSeq?: number }
  | { type: "unsubscribe_thread"; threadId: string }
  | { type: "ping" };

export type WsServerMessage =
  | { type: "hello"; environmentId: string; environmentName: string; version: string; supportsThreadResync?: boolean }
  | { type: "pong" }
  /** `reply` is the start of the final reply, sent when a conversation finishes. */
  | { type: "thread_upsert"; thread: Thread; reply?: string }
  | { type: "thread_deleted"; threadId: string }
  | { type: "thread_event"; event: ThreadEvent }
  | { type: "thread_resync"; threadId: string }
  | { type: "form_requested"; threadId: string; requestId: string }
  | { type: "instances_updated"; instances: ProviderInstance[] }
  | { type: "runtimes_updated"; runtimes: AcpRuntimeInfo[] }
  | { type: "usage_updated"; usage: ProviderUsageSnapshot[] }
  | { type: "processes_updated"; processes: TrackedProcess[] }
  | { type: "peers_updated"; peers: EnvironmentPeer[] }
  | { type: "settings_updated"; settings: AppSettings };

export function makeShortThreadId(): string {
  const alphabet = "abcdefghjkmnpqrstuvwxyz23456789";
  let out = "thr_";
  for (let i = 0; i < 8; i += 1) {
    out += alphabet[Math.floor(Math.random() * alphabet.length)];
  }
  return out;
}

export function normalizeInstanceName(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
}

export function deriveBadge(name: string): string {
  const clean = name.replace(/[^a-zA-Z0-9]/g, "").toUpperCase();
  return clean.slice(0, 2) || "AG";
}
