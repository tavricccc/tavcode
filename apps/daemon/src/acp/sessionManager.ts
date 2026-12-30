import { SessionForms } from "./sessionForms.js";
import { KeyedQueue } from "../util/keyedQueue.js";
import { identifyProject, pullIfClean, serializeStart } from "../git/project.js";
import bashScript from "../bashScript.cjs";
import { applyConfigOptions, configure, sessionOptions } from "./options.js";
import { extractContextUsage } from "./contextUsage.js";
import { computeNextCronRun } from "../mcp/scheduler.js";
import {
  boundUncompactedToolPayload,
  clipHeadTail,
  createToolCompactState,
  foldIntoToolCompactState,
  isGenericToolTitle,
  type ToolCompactState,
} from "../db/compaction.js";
import { getTempUploadsDir } from "../util/maintenance.js";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import {
  detectRateLimitFromError,
  hasRecoveredQuota,
  isQuotaExhaustedInUsage,
  resolveResumeAt,
  resolveResumeAtFromUsage,
} from "./limitDetect.js";
import type {
  ApprovalDecisionInput,
  FormReply,
  AutoResumeItem,
  CreateThreadInput,
  ProviderUsageSnapshot,
  SecretSubmissionInput,
  SendMessageInput,
  ThinkingLevel,
  Thread,
  ThreadAutoResume,
  ThreadEvent,
} from "@tavcode/shared";
import { stripAgentNotices } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import { resolvePersistedDiffCounts, type GitService } from "../git/service.js";
import type { InstanceManager } from "../instances/manager.js";
import type { DaemonPaths } from "../paths.js";
import type { ProcessTracker } from "../processes/tracker.js";
import type { RuntimeManager } from "../runtimes/manager.js";
import {
  AcpClient,
  AcpRpcError,
  type AcpAgentCapabilities,
  type AcpMcpServerConfig,
  type AcpPermissionRequest,
} from "./client.js";

function buildFirstTurnIntro(thread: Thread): string {
  return `<runtime_info>tavcode · ${thread.providerInstanceName}/${thread.model} (${thread.thinkingLevel}) · cwd=${thread.worktreePath || thread.cwd}
Deferred MCP (tool_search/tool_call): thread_create/read/list/search/send/organize, html_preview/html_render, request_secret, schedule_task/list/cancel, mcp_server_update.
Rules:
- prepare_bash (deferred): before running long (>6000 bytes) or double-backslash Git Bash scripts on Windows, pass the original script as command and run the returned command in Bash through normal approvals. Never include secrets.
- delegate_task: use when user asks; only poll delegate_status when user asks (default returns final report only; pass includeProcess=true for text-only process, or includeTools=true for tool calls/thinking).
- thread_create: only when user asks to open/hand off to a new independent thread; after handing off the whole task, you may settle this thread via thread_organize(settle).
- thread_read: read thr_... refs before answering (mode="status" for progress; "overview" omits git diff unless includeDiff=true; "range" paginates via afterSeq/nextSeq and compacts text/tools; pass full=true with includeTools=true for raw tool events).
- html_preview→html_render: for charts, comparisons, visuals, or visual/UI demos (never start a server for it).
- request_secret: for any login, token, PIN, pairing code, or sudo password only the user can give (never ask in chat; use delivery="file" for sudo -S).
- schedule_task: when only asked to schedule, set the schedule without running the prompt immediately.
- mcp_server_update: when user asks to add or change MCP servers for agents (never edit config files manually).
- Link files as [name:line](file:///abs/path), images as ![alt](/abs/path).</runtime_info>`;
}

function buildTurnContextBlock(input: SendMessageInput, store: DaemonStore): string {
  const parts: string[] = [];
  const refMatches = Array.from(new Set(input.content.match(/\bthr_[a-zA-Z0-9]{6,}\b/g) ?? []));
  for (const refId of refMatches) {
    const ref = store.getThread(refId);
    parts.push(
      ref
        ? `<thread id="${ref.id}" env="${ref.environmentId}" title="${ref.title.replace(/"/g, "'")}" />`
        : `<thread id="${refId}" />`,
    );
  }
  return parts.length ? `<tavcode_context>${parts.join("")}</tavcode_context>\n` : "";
}

function isEmbeddableTextMime(mime: string): boolean {
  const base = mime.split(";")[0].trim().toLowerCase();
  if (!base || base === "application/octet-stream") return true;
  if (base.startsWith("text/")) return true;
  if (base.endsWith("+json") || base.endsWith("+xml")) return true;
  return [
    "application/json",
    "application/xml",
    "application/javascript",
    "application/typescript",
    "application/x-javascript",
    "application/x-typescript",
    "application/yaml",
    "application/x-yaml",
    "application/toml",
    "application/sql",
    "application/x-sh",
    "application/x-shellscript",
    "application/xhtml+xml",
  ].includes(base);
}

const MAX_INLINE_TEXT_ATTACHMENT_BYTES = 256 * 1024;
const MAX_LIVE_TOOL_OUTPUT_CHARS = 65_536;
const MAX_UNCOMPACTED_TOOL_OUTPUT_CHARS = 65_536;

function isPlainRecord(v: unknown): v is Record<string, unknown> {
  return Boolean(v && typeof v === "object" && !Array.isArray(v));
}

function mergeToolPayload(target: Record<string, unknown>, update: Record<string, unknown>): void {
  for (const [k, v] of Object.entries(update)) {
    if (v === undefined || v === null) {
      if (!(k in target)) target[k] = v;
      continue;
    }
    if (k === "rawInput" && isPlainRecord(v) && Object.keys(v).length === 0 && isPlainRecord(target.rawInput) && Object.keys(target.rawInput).length > 0) {
      continue;
    }
    if ((k === "content" || k === "locations") && Array.isArray(v) && v.length === 0 && Array.isArray(target[k]) && (target[k] as unknown[]).length > 0) {
      continue;
    }
    if (k === "title" && typeof v === "string") {
      const nextTitle = v.trim();
      const prevTitle = typeof target.title === "string" ? target.title.trim() : "";
      if (!nextTitle) continue;
      if (prevTitle && !isGenericToolTitle(prevTitle) && isGenericToolTitle(nextTitle)) continue;
    }
    target[k] = v;
  }
}

function saveAttachmentToTemp(name: string, data: Buffer): string {
  const dir = path.join(getTempUploadsDir(), crypto.randomBytes(6).toString("hex"));
  fs.mkdirSync(dir, { recursive: true });
  const base = path.basename(name || "attachment").replace(/[<>:"/\\|?*\x00-\x1f]/g, "_") || "attachment";
  const target = path.join(dir, base);
  fs.writeFileSync(target, data);
  return target;
}

/**
 * Materializes any legacy inline dataUrl attachments into OS temp uploads and strips dataUrl
 * so neither SQLite events nor auto_resume_json ever store multi-MB Base64 payloads.
 */
function materializeAttachments(
  attachments: SendMessageInput["attachments"],
): NonNullable<SendMessageInput["attachments"]> {
  if (!attachments?.length) return [];
  return attachments.map((att) => {
    let filePath = att.path && fs.existsSync(att.path) ? att.path : undefined;
    if (!filePath && att.dataUrl) {
      try {
        const commaIdx = att.dataUrl.indexOf(",");
        const base64 = commaIdx >= 0 ? att.dataUrl.slice(commaIdx + 1) : att.dataUrl;
        const buf = Buffer.from(base64, "base64");
        filePath = saveAttachmentToTemp(att.name || "attachment", buf);
      } catch {
        // ignore malformed dataUrl
      }
    }
    return {
      name: att.name,
      mimeType: att.mimeType,
      ...(filePath ? { path: filePath } : {}),
    };
  });
}

function sanitizeAttachmentsForEvent(
  attachments: SendMessageInput["attachments"],
): NonNullable<SendMessageInput["attachments"]> {
  if (!attachments?.length) return [];
  return attachments.map((att) => ({
    name: att.name,
    mimeType: att.mimeType,
    ...(att.path ? { path: att.path } : {}),
  }));
}

interface PendingSecret {
  requestId: string;
  threadId: string;
  delivery: "value" | "file";
  timer: NodeJS.Timeout;
  resolve: (res: { ok: boolean; delivery: "value" | "file"; value?: string; filePath?: string; status: string }) => void;
}

interface PendingPermission {
  requestId: string;
  rpcId: number | string;
  options: Array<{ optionId?: string; kind?: string; name?: string }>;
}

interface SessionStart {
  queue: (SendMessageInput & { queuedId?: string })[];
  cancelled: boolean;
}

interface LiveToolState {
  eventId: string;
  seq: number;
  compact: ToolCompactState;
  liveOutput: string;
  latestPayload: Record<string, unknown>;
}

interface ActiveSession extends SessionStart {
  threadId: string;
  client: AcpClient;
  sessionId: string;
  mcpToken: string;
  capabilities: AcpAgentCapabilities;
  availableCommands: Set<string> | null;
  running: boolean;
  runtimeMode: Thread["runtimeMode"];
  pendingId?: string;
  assistantBuffer: string;
  assistantStreamId?: string;
  thinkingBuffer: string;
  thinkingStreamId?: string;
  turnTools: Map<string, LiveToolState>;
  lastToolKey?: string;
  lastChunk?: { id: string; text: string };
  forms: SessionForms;
  pendingPermissions: Map<string, PendingPermission>;
  firstPromptSent: boolean;
  options: ReturnType<typeof sessionOptions>;
  lastTurnCompletedAt: number;
  hasUserActivitySinceCompact: boolean;
  turnStartedAt: number;
  parentNotified: boolean;
}

export interface SessionManagerEvents {
  onThreadUpsert?: (thread: Thread) => void;
  onThreadDeleted?: (threadId: string) => void;
  onThreadEvent?: (event: ThreadEvent) => void;
}

const MAX_AUTO_RESUME_RETRIES = 3;
const AUTO_RESUME_RETRY_DELAY_MS = 60_000;

export class SessionManager {
  private readonly mutations = new KeyedQueue();
  private readonly starting = new Map<string, SessionStart>();
  private readonly sessions = new Map<string, ActiveSession>();
  private readonly pendingSecrets = new Map<string, PendingSecret>();
  private readonly pendingAutoAttempts = new Map<
    string,
    { retryCount: number; items: AutoResumeItem[]; detail?: string }
  >();
  private readonly mcpTokens = new Map<string, string>(); // token -> threadId
  private mcpEndpointUrl = "http://127.0.0.1:4380/mcp";
  private usageRefresh?: (id: string) => Promise<ProviderUsageSnapshot | null>;

  constructor(
    private readonly store: DaemonStore,
    private readonly paths: DaemonPaths,
    private readonly instances: InstanceManager,
    private readonly runtimes: RuntimeManager,
    private readonly git: GitService,
    private readonly tracker: ProcessTracker,
    private readonly events: SessionManagerEvents = {},
  ) {}

  setMcpEndpointUrl(url: string): void {
    this.mcpEndpointUrl = url;
  }

  setUsageRefresh(fn: (id: string) => Promise<ProviderUsageSnapshot | null>): void {
    this.usageRefresh = fn;
  }

  resolveCallerThreadId(bearerToken: string): string | null {
    return this.mcpTokens.get(bearerToken) ?? null;
  }

  mintMcpToken(threadId: string): string {
    const token = `mcp_${crypto.randomBytes(18).toString("base64url")}`;
    this.mcpTokens.set(token, threadId);
    return token;
  }

  async discoverModels(id: string, cwd: string) {
    const instance = this.instances.get(id);
    if (!instance?.enabled) throw new Error("找不到可用的服務");
    const executable = await this.runtimes.resolveExecutable(instance.driver, instance.command);
    if (!executable) throw new Error("請先在設定安裝 ACP 執行環境");
    const client = new AcpClient({
      command: executable.command,
      args: [...executable.args, ...(instance.launchArgs ?? [])],
      cwd,
      env: this.instances.buildEnv(instance),
      requestTimeoutMs: 20000,
    });
    try {
      client.start();
      const init = await client.initialize();
      const capabilities = (init.agentCapabilities as AcpAgentCapabilities | undefined) ?? {};
      const { sessionId, raw } = await client.sessionNew({ cwd });
      const options = sessionOptions(raw);
      this.instances.recordModels(id, options.models, options.current);
      if (instance.signedIn !== true) {
        this.store.updateProviderInstance(id, { signedIn: true });
      }
      if (capabilities.sessionCapabilities?.close && client.isRunning) {
        await client.sessionClose(sessionId).catch(() => {});
      }
      return options.models;
    } finally {
      await client.dispose();
    }
  }

  async createThread(input: CreateThreadInput): Promise<Thread> {
    return serializeStart(input.cwd, () => this.startThread(input));
  }

  private async startThread(input: CreateThreadInput): Promise<Thread> {
    const instance = this.instances.get(input.providerInstanceId);
    if (!instance) {
      throw new Error(`Provider instance "${input.providerInstanceId}" not found`);
    }

    const envId = this.store.getEnvironmentId();
    const envName = this.store.getAppSettings().environmentName;
    const project = input.projectId
      ? this.store.getProject(input.projectId)
      : this.store.ensureProjectForCwd(envId, input.cwd);

    const repo = await identifyProject(input.cwd);
    const busy = this.store.listThreads().some((t) =>
      ["running", "needs_approval", "waiting_subagent"].includes(t.status) &&
      path.relative(t.worktreePath || t.cwd, input.cwd) === "");
    const notice = input.autoPull !== false && !input.parentThreadId && !busy &&
      (input.initialPrompt?.trim() || input.attachments?.length) ? await pullIfClean(input.cwd) : undefined;
    let effectiveCwd = input.cwd;
    let worktreePath: string | null = null;
    const [initialBranch, baseCommit] = await Promise.all([
      this.git.getCurrentBranch(input.cwd),
      this.git.getHeadCommit(input.cwd),
    ]);
    let branch = initialBranch;

    const tempId = undefined;
    const model = input.model || instance.defaultModel || instance.models?.[0]?.id || "default";
    const thinkingLevel = input.thinkingLevel || "medium";
    const runtimeMode = input.runtimeMode || "full-access";
    const title = (input.title || input.initialPrompt?.slice(0, 60) || "New thread").trim();

    let thread = this.store.createThread({
      id: tempId,
      environmentId: envId,
      environmentName: envName,
      projectId: project?.id ?? null,
      projectName: repo?.name ?? project?.name ?? null,
      projectMonogram: project?.monogram ?? null,
      parentThreadId: input.parentThreadId ?? null,
      title,
      cwd: effectiveCwd,
      worktreePath,
      branch,
      baseCommit,
      providerInstanceId: instance.id,
      providerInstanceName: instance.name,
      providerDriver: instance.driver,
      providerBadge: instance.badge,
      model,
      thinkingLevel,
      runtimeMode,
      status: "idle",
    });

    if (input.isolation === "worktree") {
      try {
        const wt = await this.git.createWorktree(input.cwd, this.paths.worktreesDir, thread.id);
        worktreePath = wt.worktreePath;
        branch = wt.branch;
        effectiveCwd = wt.worktreePath;
        thread = this.store.updateThread(thread.id, { worktreePath, branch }) ?? thread;
      } catch (err) {
        this.emitEvent(thread.id, "system_notice", {
          message: `Worktree creation skipped: ${err instanceof Error ? err.message : String(err)}`,
        });
      }
    }

    this.events.onThreadUpsert?.(thread);

    if (thread.parentThreadId) {
      this.emitEvent(thread.parentThreadId, "subagent_spawned", {
        childThreadId: thread.id,
        title: thread.title,
        providerInstanceName: thread.providerInstanceName,
        providerDriver: thread.providerDriver,
        providerBadge: thread.providerBadge,
        model: thread.model,
      });
      const parent = this.store.recomputeSubagentCounts(thread.parentThreadId);
      if (parent) this.events.onThreadUpsert?.(parent);
    }

    if (notice) this.emitEvent(thread.id, "system_notice", { message: notice });
    if (input.initialPrompt?.trim() || input.attachments?.length) {
      thread = (
        await this.sendMessage(thread.id, {
          content: input.initialPrompt ?? "",
          attachments: input.attachments,
          model,
          thinkingLevel,
          runtimeMode,
        })
      ).thread;
    }

    return thread;
  }

  deleteThread(threadId: string): Promise<boolean> {
    return this.mutations.run(threadId, () => this.deleteLocked(threadId));
  }

  private async deleteLocked(threadId: string): Promise<boolean> {
    await this.stopLocked(threadId);
    const thread = this.store.getThread(threadId);
    if (!thread) return false;
    const deleted = this.store.deleteThread(threadId);
    if (deleted) {
      if (thread.worktreePath) {
        await this.git.cleanupWorktree(thread.cwd, thread.worktreePath, thread.branch).catch(() => {});
      }
      this.events.onThreadDeleted?.(threadId);
      if (thread.parentThreadId) {
        const parent = this.store.getThread(thread.parentThreadId);
        if (parent) this.events.onThreadUpsert?.(parent);
      }
    }
    return deleted;
  }

  patchThread(threadId: string, patch: Parameters<DaemonStore["updateThread"]>[1]) {
    return this.mutations.run(threadId, async () => {
      const instance = patch.providerInstanceId && this.instances.get(patch.providerInstanceId);
      if (instance && this.store.getThread(threadId)?.providerInstanceId !== instance.id) {
        await this.stopLocked(threadId);
        Object.assign(patch, {
          providerInstanceName: instance.displayName, providerDriver: instance.driver,
          providerBadge: instance.badge, acpSessionId: null, status: "idle",
        });
      } else {
        delete patch.providerInstanceId;
      }
      const updated = this.store.updateThread(threadId, patch);
      if (updated) this.events.onThreadUpsert?.(updated);
      return updated;
    });
  }

  sendMessage(
    threadId: string,
    input: SendMessageInput,
    meta?: { source?: "subagent" },
  ) {
    return this.mutations.run(threadId, () => this.sendLocked(threadId, input, meta));
  }

  private async sendLocked(
    threadId: string,
    input: SendMessageInput,
    meta?: { source?: "subagent" },
  ): Promise<{ queued: boolean; thread: Thread }> {
    let thread = this.store.getThread(threadId);
    if (!thread) throw new Error(`Thread "${threadId}" not found`);

    const expected = input.expectedSelection;
    if (expected && (expected.providerInstanceId !== thread.providerInstanceId ||
        expected.runtimeMode !== thread.runtimeMode || expected.model !== thread.model ||
        expected.thinkingLevel !== thread.thinkingLevel)) {
      this.events.onThreadUpsert?.(thread);
      throw new Error("對話的模型或權限已變更，請確認後再送出");
    }

    // Allow changing model/thinking/mode/provider before or between turns
    const patch: Parameters<DaemonStore["updateThread"]>[1] = {};
    if (input.model && input.model !== thread.model) patch.model = input.model;
    if (input.thinkingLevel && input.thinkingLevel !== thread.thinkingLevel) patch.thinkingLevel = input.thinkingLevel;
    if (input.runtimeMode && input.runtimeMode !== thread.runtimeMode) patch.runtimeMode = input.runtimeMode;
    if (input.providerInstanceId && input.providerInstanceId !== thread.providerInstanceId) {
      const nextInst = this.instances.get(input.providerInstanceId);
      if (nextInst) {
        await this.stopLocked(threadId);
        patch.acpSessionId = null;
        patch.model = input.model || nextInst.defaultModel || "default";
        patch.providerInstanceId = nextInst.id;
        patch.providerInstanceName = nextInst.name;
        patch.providerDriver = nextInst.driver;
        patch.providerBadge = nextInst.badge;
      }
    }
    if (Object.keys(patch).length > 0) {
      thread = this.store.updateThread(threadId, patch) ?? thread;
      this.events.onThreadUpsert?.(thread);
    }

    const normalizedAttachments = input.attachments?.length ? materializeAttachments(input.attachments) : undefined;
    const normalizedInput: SendMessageInput = normalizedAttachments
      ? { ...input, attachments: normalizedAttachments }
      : input;

    const active = this.sessions.get(threadId);
    const busy = active?.running ? active : this.starting.get(threadId);
    if (busy) {
      const queued = this.emitEvent(threadId, "user_message", {
        content: normalizedInput.content,
        attachments: sanitizeAttachmentsForEvent(normalizedInput.attachments),
        queued: true,
        pending: true,
        mode: normalizedInput.mode ?? "queue",
        ...(meta?.source ? { source: meta.source } : {}),
      });
      const item = { ...normalizedInput, ...expected, queuedId: queued.id };
      if (normalizedInput.mode === "steer" && active?.sessionId) {
        active.queue.unshift(item);
        active.client.sessionCancel(active.sessionId);
      } else busy.queue.push(item);
      return { queued: true, thread };
    }

    this.emitEvent(threadId, "user_message", {
      content: normalizedInput.content,
      attachments: sanitizeAttachmentsForEvent(normalizedInput.attachments),
      ...(meta?.source ? { source: meta.source } : {}),
    });

    const runningThread =
      this.store.updateThread(threadId, { status: "running", unread: false, settled: false }) ?? thread;
    this.events.onThreadUpsert?.(runningThread);
    if (runningThread.parentThreadId) {
      const parent = this.store.recomputeSubagentCounts(runningThread.parentThreadId);
      if (parent) this.events.onThreadUpsert?.(parent);
    }

    const isManualCompact = normalizedInput.content.trim().toLowerCase().startsWith("/compact");
    void this.runTurn(threadId, normalizedInput, { isCompact: isManualCompact });
    return { queued: false, thread: runningThread };
  }

  withdrawQueuedMessage(
    threadId: string,
    eventId: string,
  ): { content: string; attachments?: SendMessageInput["attachments"] } | null {
    const active = this.sessions.get(threadId) ?? this.starting.get(threadId);
    if (!active) return null;
    const idx = active.queue.findIndex((item) => item.queuedId === eventId);
    if (idx < 0) return null;
    const [removed] = active.queue.splice(idx, 1);
    this.emitEvent(threadId, "status_change", { messageId: eventId, status: "withdrawn" });
    return { content: removed.content, attachments: removed.attachments };
  }

  stopSession(threadId: string, opts?: { notifyParent?: boolean; reason?: string }) {
    return this.mutations.run(threadId, () => this.stopLocked(threadId, opts));
  }

  private async stopLocked(
    threadId: string,
    opts?: { notifyParent?: boolean; reason?: string },
  ): Promise<Thread | null> {
    const existing = this.store.getThread(threadId);
    const active = this.sessions.get(threadId);
    const wasActive = Boolean(
      active?.running ||
        existing?.status === "running" ||
        existing?.status === "needs_approval" ||
        existing?.status === "waiting_subagent",
    );
    const durationMs = active?.turnStartedAt ? Math.max(0, Date.now() - active.turnStartedAt) : undefined;
    const alreadyNotified = Boolean(active?.parentNotified);
    const start = this.starting.get(threadId);
    if (start) {
      start.cancelled = true;
      this.starting.delete(threadId);
    }
    this.pendingAutoAttempts.delete(threadId);
    this.cancelRequests(threadId, active);

    if (active) {
      this.finishTurnPersistence(active);
      active.cancelled = true;
      active.parentNotified = true;
      active.queue.length = 0;
      active.running = false;
      if (active.sessionId) {
        if (active.capabilities.sessionCapabilities?.close && active.client.isRunning) {
          await active.client.sessionClose(active.sessionId).catch(() => {
            active.client.sessionCancel(active.sessionId);
          });
        } else {
          active.client.sessionCancel(active.sessionId);
        }
      }
      this.mcpTokens.delete(active.mcpToken);
      const pid = active.client.pid;
      await active.client.dispose();
      if (pid) {
        this.tracker.unregisterRoot(pid);
      }
      this.sessions.delete(threadId);
    }

    const thread = this.store.updateThread(threadId, { status: "stopped" });
    if (thread) {
      this.emitEvent(threadId, "status_change", { status: "stopped" });
      this.events.onThreadUpsert?.(thread);
      if (thread.parentThreadId) {
        this.refreshParentAfterChildChange(thread.parentThreadId);
        if (opts?.notifyParent && wasActive && !alreadyNotified) {
          this.notifyParentThread(thread, "stopped", opts.reason || "子代理已停止", durationMs);
        }
      }
    }
    return thread;
  }

  private cancelRequests(threadId: string, session?: ActiveSession, keepAsyncForms = false) {
    session?.forms.cancel(keepAsyncForms);
    if (session) {
      for (const { requestId, rpcId } of session.pendingPermissions.values()) {
        if (session.client.isRunning) session.client.respondPermission(rpcId, { outcome: "cancelled" });
        this.emitEvent(threadId, "approval_resolved", { requestId, decision: "deny" });
      }
      session.pendingPermissions.clear();
    }
    for (const [requestId, pending] of this.pendingSecrets) {
      if (pending.threadId !== threadId) continue;
      this.pendingSecrets.delete(requestId);
      clearTimeout(pending.timer);
      this.emitEvent(threadId, "secret_resolved", { requestId, status: "cancelled" });
      pending.resolve({ ok: false, delivery: pending.delivery, status: "cancelled" });
    }
  }

  private restoreRequestStatus(threadId: string) {
    const active = this.sessions.get(threadId);
    if (active?.pendingPermissions.size) return;
    for (const pending of this.pendingSecrets.values()) if (pending.threadId === threadId) return;
    if (this.store.getThread(threadId)?.status !== "needs_approval") return;
    const thread = this.store.updateThread(threadId, { status: active?.running ? "running" : "idle" });
    if (thread) this.events.onThreadUpsert?.(thread);
  }

  answerForm(threadId: string, reply: FormReply) {
    return this.sessions.get(threadId)?.forms.answer(reply) ?? false;
  }

  approve(threadId: string, decision: ApprovalDecisionInput): boolean {
    const active = this.sessions.get(threadId);
    if (!active) return false;
    const pending = active.pendingPermissions.get(decision.requestId);
    if (!pending) return false;

    const chosen = decision.optionId
      ? pending.options.find((o) => o.optionId === decision.optionId)
      : this.pickPermissionOption(pending.options, decision.decision);
    const isDeny = decision.decision === "deny" || decision.decision === "deny_always";
    if (!chosen?.optionId && !isDeny) return false;
    active.pendingPermissions.delete(decision.requestId);
    active.client.respondPermission(pending.rpcId, chosen?.optionId
      ? { outcome: "selected", optionId: chosen.optionId }
      : { outcome: "cancelled" });

    const resolvedDecision =
      chosen?.kind === "allow_always"
        ? "approve_always"
        : chosen?.kind === "reject_always"
          ? "deny_always"
          : chosen?.kind === "reject_once"
            ? "deny"
            : chosen?.kind === "allow_once"
              ? "approve"
              : decision.decision;
    this.emitEvent(threadId, "approval_resolved", {
      requestId: decision.requestId,
      decision: resolvedDecision,
      ...(chosen?.optionId ? { optionId: chosen.optionId } : {}),
    });

    this.restoreRequestStatus(threadId);
    return true;
  }

  async shutdownAll(): Promise<void> {
    const ids = [...new Set([...this.sessions.keys(), ...this.starting.keys(),
      ...Array.from(this.pendingSecrets.values(), p => p.threadId)])];
    await Promise.all(
      ids.map(async (id) => {
        const session = this.sessions.get(id);
        if (!session || session.running || this.starting.has(id)) await this.stopSession(id);
        else {
          if (session.sessionId && session.capabilities.sessionCapabilities?.close && session.client.isRunning) {
            await session.client.sessionClose(session.sessionId).catch(() => {});
          }
          await session.client.dispose();
        }
      }),
    );
  }

  async checkAutoCompact(nowMs = Date.now()): Promise<string[]> {
    const appSettings = this.store.getAppSettings();
    const idleMinutes = appSettings.autoCompactIdleMinutes ?? 45;
    const minTokens = appSettings.autoCompactMinTokens ?? 30_000;
    if (!Number.isFinite(idleMinutes) || idleMinutes <= 0) return [];
    const thresholdMs = idleMinutes * 60_000;
    const triggered: string[] = [];

    for (const [threadId, session] of this.sessions.entries()) {
      if (session.cancelled || !session.client.isRunning) continue;
      if (!session.hasUserActivitySinceCompact || !session.lastTurnCompletedAt) continue;
      if (nowMs - session.lastTurnCompletedAt < thresholdMs) continue;
      // Only send /compact when the agent advertises it via ACP available_commands_update.
      if (session.availableCommands !== null && !session.availableCommands.has("compact")) continue;

      const thread = this.store.getThread(threadId);
      if (!thread) continue;
      if (thread.status !== "idle" && thread.status !== "waiting_subagent" && thread.status !== "running") {
        continue;
      }
      if (minTokens > 0 && (thread.contextUsed ?? 0) < minTokens) continue;

      session.hasUserActivitySinceCompact = false;
      triggered.push(threadId);
      this.emitEvent(threadId, "system_notice", {
        message: `對話已達 ${idleMinutes} 分鐘，快取過期前自動壓縮上下文…`,
      });
      if (session.running) {
        if (!session.queue.some((q) => q.content.trim().toLowerCase().startsWith("/compact"))) {
          session.queue.push({ content: "/compact" });
        }
        continue;
      }
      const running = this.store.updateThread(threadId, { status: "running" });
      if (running) this.events.onThreadUpsert?.(running);
      void this.runTurn(threadId, { content: "/compact" }, { silent: true, isCompact: true });
    }
    return triggered;
  }

  private applyContextUsage(threadId: string, payload: unknown): void {
    const extracted = extractContextUsage(payload);
    if (!extracted) return;
    const patch: Parameters<DaemonStore["updateThread"]>[1] = {};
    const current = this.store.getThread(threadId);
    if (!current) return;
    if (extracted.used !== undefined && extracted.used !== current.contextUsed) patch.contextUsed = extracted.used;
    if (extracted.max !== undefined && extracted.max !== current.contextMax) patch.contextMax = extracted.max;
    if (Object.keys(patch).length === 0) return;
    const updated = this.store.updateThread(threadId, patch);
    if (updated) this.events.onThreadUpsert?.(updated);
  }

  private async runTurn(
    threadId: string,
    input: SendMessageInput & { queuedId?: string },
    opts: { silent?: boolean; isCompact?: boolean } = {},
  ): Promise<void> {
    const thread = this.store.getThread(threadId);
    if (!thread) return;

    let session = this.sessions.get(threadId);
    let start: SessionStart | undefined;
    try {
      if (!session || !session.client.isRunning) {
        // Reserve the queue before the first await, including executable discovery.
        start = { queue: [], cancelled: false };
        this.starting.set(threadId, start);
        try {
          session = await this.ensureSession(thread, start);
        } finally {
          if (this.starting.get(threadId) === start) this.starting.delete(threadId);
        }
      }
      if (session.cancelled) return;
      // Compact previous completed turns right when the next real user turn begins,
      // so the turn that just finished remains fully inspectable until the user moves on.
      if (!opts.silent && !opts.isCompact && this.store.getAppSettings().compactCompletedTurns !== false) {
        const previousEndSeq = this.store.getLatestEventSeq(threadId);
        if (previousEndSeq > 0) {
          try {
            this.store.compactThreadEventsBefore(threadId, previousEndSeq + 1, true);
          } catch {
            // best-effort compaction should never block starting a turn
          }
        }
      }
      session.runtimeMode = input.runtimeMode ?? thread.runtimeMode;
      session.running = true;
      session.assistantBuffer = "";
      session.assistantStreamId = undefined;
      session.thinkingBuffer = "";
      session.thinkingStreamId = undefined;
      session.turnTools.clear();
      session.lastToolKey = undefined;
      session.turnStartedAt = Date.now();
      session.parentNotified = false;

      await configure(
        session.client,
        session.sessionId,
        session.options,
        input.model || thread.model,
        input.thinkingLevel ?? thread.thinkingLevel,
        session.runtimeMode,
      );
      if (session.cancelled) return;
      this.instances.recordModels(thread.providerInstanceId, session.options.models, session.options.current);
      if (thread.model === "default" && session.options.current && this.store.getThread(threadId)?.model === "default") {
        const updated = this.store.updateThread(thread.id, { model: session.options.current });
        if (updated) this.events.onThreadUpsert?.(updated);
      }

      const intro = !session.firstPromptSent ? `${buildFirstTurnIntro(thread)}\n\n` : "";
      const ctxBlock = buildTurnContextBlock(input, this.store);
      // ACP adapters parse slash commands from the very first character.
      const command = /^\/[\w.:-]+(?:\s|$)/u.test(input.content);
      const contentText = command ? input.content : intro + ctxBlock + input.content;
      if (!command) session.firstPromptSent = true;

      const promptBlocks: Array<Record<string, unknown>> = [{ type: "text", text: contentText }];
      if (input.attachments?.length) {
        promptBlocks.push(
          ...this.buildAttachmentBlocks(thread.id, input.attachments, session.capabilities.promptCapabilities),
        );
      }

      if (session.cancelled) return;
      session.pendingId = input.queuedId;
      const result = await session.client.sessionPrompt({
        sessionId: session.sessionId,
        prompt: promptBlocks,
      });

      if (session.cancelled) return;
      this.cancelRequests(threadId, session, true);
      const stopReason = String(result?.stopReason ?? "end_turn");
      this.finishPending(session, stopReason === "cancelled" ? "cancelled" : "started");
      // Prompt usage can sum multiple model calls within one turn.
      this.applyContextUsage(threadId, result);

      this.flushThinkingToDb(session);
      const lastAssistantText = session.assistantBuffer.trim();
      if (lastAssistantText) {
        this.emitEvent(threadId, "assistant_message", {
          content: session.assistantBuffer,
          stopReason,
        });
        session.assistantBuffer = "";
        session.assistantStreamId = undefined;
      }
      this.persistSessionToolsInDb(session);

      if (stopReason === "max_tokens" || stopReason === "max_turn_requests") {
        this.emitEvent(threadId, "system_notice", { message: "本回合已達上限", reason: stopReason });
      } else if (stopReason === "refusal") {
        this.emitEvent(threadId, "system_notice", { message: "模型拒絕繼續回應", reason: "refusal" });
      }
      this.pendingAutoAttempts.delete(threadId);
      // Refresh git diff stats (best effort)
      const effectiveCwd = thread.worktreePath || thread.cwd;
      const diff = await this.git.getDiffSummary(effectiveCwd, thread.baseCommit).catch(() => null);
      if (session.cancelled) return;
      session.running = false;
      session.lastTurnCompletedAt = Date.now();
      session.hasUserActivitySinceCompact = !opts.isCompact;
      const activeChildren = this.store
        .listChildThreads(threadId)
        .some((c) => c.status === "running" || c.status === "needs_approval" || c.status === "waiting_subagent");
      const nextStatus = session.queue.length > 0 ? "running" : activeChildren ? "waiting_subagent" : "idle";
      const nextDiff = resolvePersistedDiffCounts(thread, diff);
      const updated = this.store.updateThread(threadId, {
        status: nextStatus,
        ...(opts.silent ? {} : { unread: true }),
        diffAdded: nextDiff.diffAdded,
        diffRemoved: nextDiff.diffRemoved,
        branch: diff?.branch ?? thread.branch,
      });
      if (updated) this.events.onThreadUpsert?.(updated);

      if (session.queue.length > 0) {
        const nextInput = session.queue.shift()!;
        const isManualCompact = nextInput.content.trim().toLowerCase().startsWith("/compact");
        void this.runTurn(threadId, nextInput, { isCompact: isManualCompact });
        return;
      }

      if (updated?.parentThreadId && !session.parentNotified) {
        session.parentNotified = true;
        const durationMs = session.turnStartedAt ? Math.max(0, Date.now() - session.turnStartedAt) : undefined;
        this.notifyParentThread(updated, "completed", this.getLatestAssistantSummary(threadId), durationMs);
      }
    } catch (err) {
      if (start?.cancelled || session?.cancelled || this.store.getThread(threadId)?.status === "stopped") return;
      this.cancelRequests(threadId, session);
      const queuedExtras = (start ?? session)?.queue.splice(0) ?? [];
      if (session) this.finishPending(session, "cancelled");
      const message = err instanceof Error ? err.message : String(err);
      const hadOutput = Boolean(session?.assistantBuffer.trim() || session?.turnTools.size);
      if (session) {
        this.finishTurnPersistence(session);
        session.running = false;
      }
      const snapshots = this.store.listUsageSnapshots();
      const now = Date.now();
      const limitHit = detectRateLimitFromError(err, thread.providerDriver, now,
        isQuotaExhaustedInUsage(snapshots, thread.providerInstanceId, now, thread.model));
      const isRateLimit = limitHit.isLimitReached;
      const resetAt = isRateLimit ? resolveResumeAt(limitHit.resumeAt, snapshots, thread.providerInstanceId, now, thread.model) : null;
      const latest = this.markThreadError(threadId, message, {
        reason: isRateLimit ? "rate_limit" : undefined,
        errorCode: err instanceof AcpRpcError ? err.code : undefined,
      });
      // Publish only the final state so clients don't flash an error or notify
      // failure before a known quota schedule is visible.
      let scheduled: Thread | null = null;
      const attempt = this.pendingAutoAttempts.get(threadId);
      if (attempt) {
        this.pendingAutoAttempts.delete(threadId);
        if (isRateLimit && hadOutput) {
          attempt.items = [{ id: `ar_${crypto.randomBytes(5).toString("hex")}`, content: "請繼續未完成的工作", createdAt: new Date().toISOString() }];
        }
        scheduled = this.scheduleAutoResumeRetry(threadId, attempt, message.slice(0, 160), queuedExtras, resetAt);
      } else if (latest && isRateLimit) {
        const retryItems: Array<{ content: string; attachments?: SendMessageInput["attachments"] }> = [];
        if (hadOutput) {
          retryItems.push({ content: "請繼續未完成的工作" });
        } else if (input.content.trim() || input.attachments?.length) {
          retryItems.push({ content: input.content, attachments: input.attachments });
        } else {
          retryItems.push({ content: "請繼續未完成的工作" });
        }
        for (const q of queuedExtras) {
          retryItems.push({ content: q.content, attachments: q.attachments });
        }
        scheduled = this.scheduleAutoResumeFromLimit(
          threadId,
          resetAt,
          limitHit.detail || "已達使用額度上限",
          retryItems,
        );
      }
      if (latest && !scheduled) this.events.onThreadUpsert?.(latest);
      if (latest?.parentThreadId && !session?.parentNotified) {
        if (session) session.parentNotified = true;
        const durationMs = session?.turnStartedAt ? Math.max(0, Date.now() - session.turnStartedAt) : undefined;
        this.notifyParentThread(latest, "error", message, durationMs);
      }
    }
  }

  private async ensureSession(thread: Thread, start: SessionStart): Promise<ActiveSession> {
    const instance = this.instances.get(thread.providerInstanceId);
    if (!instance) {
      throw new Error(`Provider instance "${thread.providerInstanceName}" no longer exists`);
    }

    const executable = await this.runtimes.resolveExecutable(instance.driver, instance.command);
    if (start.cancelled) throw new Error("已停止");
    if (!executable) {
      throw new Error(
        `No ACP runtime found for driver "${instance.driver}". Install it in Settings → Providers → ACP Runtimes.`,
      );
    }

    const args = [...executable.args, ...(instance.launchArgs ?? [])];
    const effectiveCwd = thread.worktreePath || thread.cwd;
    const env = this.instances.buildEnv(instance);
    const mcpToken = this.mintMcpToken(thread.id);

    const client = new AcpClient({
      command: executable.command,
      args,
      cwd: effectiveCwd,
      env,
      sessionMeta: instance.driver === "claude" && process.platform === "win32"
        ? bashScript.claudeSessionMeta() : undefined,
    });
    try {
      client.start();
    } catch (error) {
      this.mcpTokens.delete(mcpToken);
      throw error;
    }

    if (client.pid) {
      this.tracker.registerRoot({
        pid: client.pid,
        threadId: thread.id,
        threadTitle: thread.title,
        label: `${instance.name} (${instance.driver})`,
        cwd: effectiveCwd,
      });
    }

    const session: ActiveSession = {
      threadId: thread.id,
      client,
      sessionId: "",
      mcpToken,
      capabilities: {},
      availableCommands: null,
      running: true,
      runtimeMode: thread.runtimeMode,
      queue: start.queue,
      assistantBuffer: "",
      thinkingBuffer: "",
      turnTools: new Map(),
      forms: new SessionForms(client, () => session.sessionId, (kind, payload) => {
        // Codex ACP emits a complete fallback message immediately before async elicitation.
        const chunk = session.lastChunk;
        if (kind === "form_request" && payload.async && chunk && session.assistantBuffer.endsWith(chunk.text) &&
            Array.isArray(payload.fields) && payload.fields.some(field => chunk.text.includes(field.title))) {
          payload.replacesChunk = chunk.id;
          session.assistantBuffer = session.assistantBuffer.slice(0, -chunk.text.length);
          session.lastChunk = undefined;
          if (session.assistantBuffer) {
            this.emitEvent(thread.id, "assistant_message", { content: session.assistantBuffer });
            session.assistantBuffer = "";
            session.assistantStreamId = undefined;
          }
        }
        this.emitEvent(thread.id, kind, payload);
      }),
      pendingPermissions: new Map(),
      firstPromptSent: false,
      options: sessionOptions({}),
      cancelled: false,
      lastTurnCompletedAt: 0,
      hasUserActivitySinceCompact: false,
      turnStartedAt: Date.now(),
      parentNotified: false,
    };

    client.on("update", (params: Record<string, unknown>) => this.handleAcpUpdate(session, params));
    client.on("permission_request", (req: AcpPermissionRequest) =>
      this.handlePermissionRequest(session, req),
    );
    client.on("exit", (code: number | null, signal: NodeJS.Signals | null) => {
      if (client.pid) this.tracker.unregisterRoot(client.pid);
      this.mcpTokens.delete(mcpToken);
      if (this.sessions.get(thread.id) !== session) return;
      this.sessions.delete(thread.id);
      if (!session.cancelled && session.running && session.sessionId) {
        this.finishTurnPersistence(session);
        session.cancelled = true;
        this.cancelRequests(thread.id, session);
        this.pendingAutoAttempts.delete(thread.id);
        session.running = false;
        const reason = `子代理程序異常中止${code != null ? ` (code ${code})` : signal ? ` (${signal})` : ""}`;
        const stopped = this.store.updateThread(thread.id, { status: "stopped", unread: true });
        if (stopped) {
          this.emitEvent(thread.id, "status_change", { status: "stopped", reason });
          this.events.onThreadUpsert?.(stopped);
          if (stopped.parentThreadId && !session.parentNotified) {
            session.parentNotified = true;
            const durationMs = session.turnStartedAt ? Math.max(0, Date.now() - session.turnStartedAt) : undefined;
            this.notifyParentThread(stopped, "stopped", reason, durationMs);
          }
        }
      }
    });

    this.sessions.set(thread.id, session);
    try {
      const cleared = this.store.updateThread(thread.id, { contextUsed: -1, contextMax: 0 });
      if (cleared) this.events.onThreadUpsert?.(cleared);
      const init = await client.initialize();
      const capabilities = (init.agentCapabilities as AcpAgentCapabilities | undefined) ?? {};
      session.capabilities = capabilities;
      let raw: Record<string, unknown> | undefined;

      const mcpServers = this.buildAcpMcpServers(mcpToken, capabilities);

      if (thread.acpSessionId && capabilities.loadSession !== false) {
        try {
          // session/load replays history. Enable live updates only after it finishes.
          raw = await client.sessionLoad({
            sessionId: thread.acpSessionId,
            cwd: effectiveCwd,
            mcpServers,
          });
          session.sessionId = thread.acpSessionId;
        } catch (error) {
          if (session.cancelled || !client.isRunning) throw error;
        }
      }
      if (!raw) {
        const created = await client.sessionNew({ cwd: effectiveCwd, mcpServers });
        if (thread.acpSessionId && !session.cancelled) {
          this.emitEvent(thread.id, "system_notice", {
            message: "無法還原上次的 ACP 工作階段，已開啟新階段。先前訊息仍保留在此對話中。",
          });
        }
        raw = created.raw;
        session.sessionId = created.sessionId;
      }

      if (session.cancelled || start.cancelled) throw new Error("已停止");
      const updated = this.store.updateThread(thread.id, { acpSessionId: session.sessionId });
      if (updated) this.events.onThreadUpsert?.(updated);
      this.applyContextUsage(thread.id, raw);

      if (Array.isArray(raw.availableCommands)) {
        this.handleAcpUpdate(session, { sessionUpdate: "available_commands_update", availableCommands: raw.availableCommands });
      }
      session.options = sessionOptions(raw);
      return session;
    } catch (error) {
      session.cancelled = true;
      this.cancelRequests(thread.id, session);
      this.mcpTokens.delete(mcpToken);
      if (this.sessions.get(thread.id) === session) this.sessions.delete(thread.id);
      await client.dispose();
      throw error;
    }
  }

  private buildAcpMcpServers(mcpToken: string, capabilities: AcpAgentCapabilities): AcpMcpServerConfig[] {
    const mcpCaps = capabilities.mcpCapabilities;
    const allowHttp = mcpCaps?.http !== false;
    const allowSse = mcpCaps?.sse !== false;
    const servers: AcpMcpServerConfig[] = [];

    if (allowHttp) {
      servers.push({
        type: "http",
        name: "tavcode",
        url: this.mcpEndpointUrl,
        headers: [{ name: "Authorization", value: `Bearer ${mcpToken}` }],
      });
    }

    for (const s of this.store.getCustomMcpServers()) {
      if (s.enabled === false) continue;
      if (s.type === "stdio") {
        if (!s.command) continue;
        // Standard ACP McpServerStdio omits `type` and requires `args` & `env` arrays.
        servers.push({
          name: s.name,
          command: s.command,
          args: Array.isArray(s.args) ? s.args : [],
          env: Array.isArray(s.env) ? s.env : [],
        });
      } else if (s.type === "http") {
        if (!allowHttp || !s.url) continue;
        servers.push({
          type: "http",
          name: s.name,
          url: s.url,
          headers: Array.isArray(s.headers) ? s.headers : [],
        });
      } else if (s.type === "sse") {
        if (!allowSse || !s.url) continue;
        servers.push({
          type: "sse",
          name: s.name,
          url: s.url,
          headers: Array.isArray(s.headers) ? s.headers : [],
        });
      }
    }
    return servers;
  }

  private buildAttachmentBlocks(
    threadId: string,
    attachments: NonNullable<SendMessageInput["attachments"]>,
    promptCaps?: AcpAgentCapabilities["promptCapabilities"],
  ): Array<Record<string, unknown>> {
    const blocks: Array<Record<string, unknown>> = [];
    // When promptCapabilities is omitted (e.g. minimal fixtures), allow image; respect explicit false.
    const supportsImage = promptCaps ? Boolean(promptCaps.image) : true;
    const supportsAudio = Boolean(promptCaps?.audio);
    const supportsEmbedded = Boolean(promptCaps?.embeddedContext);

    for (const att of attachments) {
      const mime = att.mimeType || "application/octet-stream";

      if (mime.startsWith("image/") && supportsImage) {
        let base64 = att.dataUrl ? (att.dataUrl.split(",")[1] ?? "") : "";
        if (!base64 && att.path && fs.existsSync(att.path)) {
          try {
            base64 = fs.readFileSync(att.path).toString("base64");
          } catch {
            // ignore unreadable path
          }
        }
        if (base64) {
          blocks.push({ type: "image", mimeType: mime, data: base64 });
          continue;
        }
      }

      if (mime.startsWith("audio/") && supportsAudio) {
        let base64 = att.dataUrl ? (att.dataUrl.split(",")[1] ?? "") : "";
        if (!base64 && att.path && fs.existsSync(att.path)) {
          try {
            base64 = fs.readFileSync(att.path).toString("base64");
          } catch {
            // ignore unreadable path
          }
        }
        if (base64) {
          blocks.push({ type: "audio", mimeType: mime, data: base64 });
          continue;
        }
      }

      // Resolve a concrete file path (saving inline dataUrl attachments to disk when needed)
      let filePath = att.path && fs.existsSync(att.path) ? att.path : "";
      let data: Buffer | null = null;
      let size: number | undefined;

      if (filePath) {
        try {
          const stat = fs.statSync(filePath);
          if (stat.isFile()) {
            size = stat.size;
            if (supportsEmbedded && stat.size <= MAX_INLINE_TEXT_ATTACHMENT_BYTES) {
              data = fs.readFileSync(filePath);
            }
          }
        } catch {
          filePath = "";
        }
      } else if (att.dataUrl) {
        data = Buffer.from(att.dataUrl.split(",")[1] ?? "", "base64");
        size = data.length;
        filePath = saveAttachmentToTemp(att.name, data);
      }

      if (!filePath) continue;
      const uri = pathToFileURL(filePath).href;

      if (
        supportsEmbedded &&
        isEmbeddableTextMime(mime) &&
        data &&
        data.length <= MAX_INLINE_TEXT_ATTACHMENT_BYTES &&
        !data.includes(0)
      ) {
        blocks.push({
          type: "resource",
          resource: {
            uri,
            mimeType: mime,
            text: data.toString("utf8"),
          },
        });
      } else {
        blocks.push({
          type: "resource_link",
          uri,
          name: att.name || path.basename(filePath),
          mimeType: mime,
          ...(size !== undefined ? { size } : {}),
        });
      }
    }
    return blocks;
  }

  private finishPending(session: ActiveSession, status: "started" | "cancelled") {
    if (!session.pendingId) return;
    this.emitEvent(session.threadId, "status_change", { status, messageId: session.pendingId });
    session.pendingId = undefined;
  }

  private handleAcpUpdate(session: ActiveSession, params: Record<string, unknown>): void {
    if (session.cancelled) return;
    if (session.sessionId && params.sessionId && params.sessionId !== session.sessionId) return;
    const update = (params.update as Record<string, unknown> | undefined) ?? params;
    if (!update || typeof update !== "object") return;
    const kind = String(update.sessionUpdate ?? "");

    // Session-level metadata/state updates are valid before session/new or session/load resolves.
    if (kind === "available_commands_update" && Array.isArray(update.availableCommands)) {
      session.availableCommands = new Set(
        update.availableCommands
          .map((c: unknown) => (c && typeof c === "object" && typeof (c as { name?: unknown }).name === "string"
            ? (c as { name: string }).name
            : ""))
          .filter(Boolean),
      );
      this.emitEvent(session.threadId, "status_change", {
        status: "commands", providerInstanceId: this.store.getThread(session.threadId)?.providerInstanceId,
        commands: update.availableCommands,
      });
      return;
    }
    if (kind === "session_info_update") {
      const rawTitle = typeof update.title === "string" ? update.title : "";
      const nextTitle = rawTitle.replace(/\s+/g, " ").trim().slice(0, 120);
      if (nextTitle && !/^(new thread|new chat|untitled)$/i.test(nextTitle)) {
        const current = this.store.getThread(session.threadId);
        if (current && current.title !== nextTitle) {
          const updated = this.store.updateThread(session.threadId, { title: nextTitle });
          if (updated) this.events.onThreadUpsert?.(updated);
        }
      }
      return;
    }
    if (kind === "config_option_update" && Array.isArray(update.configOptions)) {
      applyConfigOptions(session.options, update.configOptions);
      const thread = this.store.getThread(session.threadId);
      if (thread) {
        this.instances.recordModels(thread.providerInstanceId, session.options.models, session.options.current);
        const patch: Parameters<DaemonStore["updateThread"]>[1] = {};
        if (session.options.current && session.options.current !== thread.model) {
          patch.model = session.options.current;
        }
        const effortVal = session.options.effort?.currentValue;
        if (
          effortVal &&
          ["low", "medium", "high", "xhigh", "max"].includes(effortVal) &&
          effortVal !== thread.thinkingLevel
        ) {
          patch.thinkingLevel = effortVal as ThinkingLevel;
        }
        if (Object.keys(patch).length > 0) {
          const updated = this.store.updateThread(session.threadId, patch);
          if (updated) this.events.onThreadUpsert?.(updated);
        }
      }
      return;
    }
    if (kind === "current_mode_update" && typeof update.currentModeId === "string") {
      if (session.options.modes) session.options.modes.currentModeId = update.currentModeId;
      if (session.options.mode) session.options.mode.currentValue = update.currentModeId;
      return;
    }
    if (kind === "usage_update") {
      this.applyContextUsage(session.threadId, update);
      return;
    }

    // Suppress history replay chunks during session/load until the session is active.
    if (!session.sessionId) return;
    if (["agent_message_chunk", "agent_thought_chunk", "tool_call", "plan"].includes(kind)) {
      this.finishPending(session, "started");
    }

    if (kind === "agent_message_chunk") {
      this.flushThinkingToDb(session);
      const content = update.content as Record<string, unknown> | undefined;
      if (content?.type === "image") {
        let imageMarkdown = "";
        const data = typeof content.data === "string" ? content.data : "";
        const mime = typeof content.mimeType === "string" ? content.mimeType : "image/png";
        if (data) {
          try {
            const ext = (mime.split("/")[1] || "png").replace(/[^a-z0-9]/gi, "").toLowerCase() || "png";
            const tempPath = saveAttachmentToTemp(`agent-image.${ext === "jpeg" ? "jpg" : ext}`, Buffer.from(data, "base64"));
            imageMarkdown = `\n\n![image](${tempPath})`;
          } catch {
            // fallback to inline below if write fails
          }
        }
        const combined = `${session.assistantBuffer}${imageMarkdown}`.trim();
        this.emitEvent(session.threadId, "assistant_message", {
          content: combined || session.assistantBuffer,
          ...(imageMarkdown ? {} : { images: [content] }),
        });
        session.assistantBuffer = "";
        session.assistantStreamId = undefined;
        return;
      }
      const text = this.extractContentBlockText(content);
      // Adapter banners arrive as one complete chunk.
      if (text && stripAgentNotices(text)) {
        if (!session.running) {
          // Out-of-turn updates (e.g. async form confirmations after prompt completion) have no turn end to flush them.
          const chunk = this.emitEvent(session.threadId, "assistant_delta", { text });
          session.lastChunk = { id: chunk.id, text };
          return;
        }
        session.assistantBuffer += text;
        if (!session.assistantStreamId) {
          session.assistantStreamId = `evt_${crypto.randomBytes(6).toString("hex")}`;
        }
        const chunk = this.emitLiveEvent(
          session.threadId,
          "assistant_delta",
          { text },
          session.assistantStreamId,
        );
        session.lastChunk = { id: chunk.id, text };
      }
      return;
    }

    if (kind === "agent_thought_chunk") {
      const content = update.content as Record<string, unknown> | undefined;
      const text = this.extractContentBlockText(content);
      if (text) {
        session.thinkingBuffer += text;
        if (!session.thinkingStreamId) {
          session.thinkingStreamId = `evt_${crypto.randomBytes(6).toString("hex")}`;
        }
        this.emitLiveEvent(session.threadId, "thinking_delta", { text }, session.thinkingStreamId);
      }
      return;
    }

    if (kind === "tool_call" || kind === "plan") {
      this.flushThinkingToDb(session);
      if (session.assistantBuffer) {
        this.emitEvent(session.threadId, "assistant_message", { content: session.assistantBuffer });
        session.assistantBuffer = "";
        session.assistantStreamId = undefined;
      }
      if (kind === "tool_call") {
        const evt = this.emitEvent(session.threadId, "tool_call", update);
        const key = String(update.toolCallId ?? update.callId ?? update.id ?? evt.id);
        session.turnTools.set(key, {
          eventId: evt.id,
          seq: evt.seq,
          compact: createToolCompactState(update),
          liveOutput: "",
          latestPayload: { ...update },
        });
        session.lastToolKey = key;
      } else if (Array.isArray(update.entries)) {
        this.emitEvent(session.threadId, "plan", { entries: update.entries });
      }
      return;
    }

    if (kind === "tool_call_update") {
      const rawKey = update.toolCallId ?? update.callId ?? update.id;
      const key = typeof rawKey === "string" && rawKey ? rawKey : session.lastToolKey;
      let live = key ? session.turnTools.get(key) : undefined;
      if (!live) {
        // Orphan tool_update with no prior tool_call: persist a single anchor tool_call row
        const evt = this.emitEvent(session.threadId, "tool_call", update);
        const nextKey = typeof rawKey === "string" && rawKey ? rawKey : evt.id;
        live = {
          eventId: evt.id,
          seq: evt.seq,
          compact: createToolCompactState(update),
          liveOutput: "",
          latestPayload: { ...update },
        };
        session.turnTools.set(nextKey, live);
        session.lastToolKey = nextKey;
        return;
      }

      const addedLoc = foldIntoToolCompactState(live.compact, update);
      mergeToolPayload(live.latestPayload, update);
      const meta = update._meta as
        | { terminal_output_delta?: { data?: string }; terminal_output?: { data?: string } }
        | undefined;
      const delta = meta?.terminal_output_delta?.data;
      if (typeof delta === "string" && delta) {
        const nextOut = live.liveOutput + delta;
        live.liveOutput =
          nextOut.length > MAX_LIVE_TOOL_OUTPUT_CHARS
            ? clipHeadTail(nextOut, MAX_LIVE_TOOL_OUTPUT_CHARS)
            : nextOut;
      } else if (typeof meta?.terminal_output?.data === "string" && meta.terminal_output.data) {
        live.liveOutput = clipHeadTail(meta.terminal_output.data, MAX_LIVE_TOOL_OUTPUT_CHARS);
      }
      // If a tool_update introduced new image/file paths, mirror locations onto the parent DB row
      // immediately so file preview authorization works live before the turn ends.
      if (addedLoc) {
        const locations = Array.from(live.compact.locations).map((p) => ({ path: p }));
        this.store.updateEventPayload(live.eventId, boundUncompactedToolPayload({ ...live.latestPayload, locations }, MAX_UNCOMPACTED_TOOL_OUTPUT_CHARS));
      }
      this.emitLiveEvent(session.threadId, "tool_update", update, live.eventId);
      return;
    }
  }

  private extractContentBlockText(content: Record<string, unknown> | undefined): string {
    if (!content) return "";
    if (typeof content.text === "string") return content.text;
    if (content.type === "resource_link" && typeof content.uri === "string") {
      const label = typeof content.name === "string" && content.name ? content.name : content.uri;
      return `[${label}](${content.uri})`;
    }
    if (content.type === "resource" && content.resource && typeof content.resource === "object") {
      const res = content.resource as { text?: unknown };
      if (typeof res.text === "string") return res.text;
    }
    return "";
  }

  private handlePermissionRequest(session: ActiveSession, req: AcpPermissionRequest): void {
    if (session.cancelled) return;
    if (session.sessionId && req.params.sessionId && req.params.sessionId !== session.sessionId) {
      session.client.respondPermission(req.rpcId, { outcome: "cancelled" });
      return;
    }
    this.finishPending(session, "started");
    const options = Array.isArray(req.params.options)
      ? req.params.options.filter(o => o && typeof o.optionId === "string")
      : [];

    // Delegate auto mode to the adapter. Explicit permission requests still need a decision.
    if (session.runtimeMode === "full-access") {
      const allowOpt =
        options.find((o) => o.kind === "allow_always") ??
        options.find((o) => o.kind === "allow_once");
      session.client.respondPermission(
        req.rpcId,
        allowOpt?.optionId ? { outcome: "selected", optionId: allowOpt.optionId } : { outcome: "cancelled" },
      );
      return;
    }

    session.pendingPermissions.set(req.requestId, {
      requestId: req.requestId,
      rpcId: req.rpcId,
      options,
    });

    this.emitEvent(session.threadId, "approval_request", {
      requestId: req.requestId,
      toolCall: req.params.toolCall ?? null,
      options,
    });

    const updated = this.store.updateThread(session.threadId, { status: "needs_approval", unread: true });
    if (updated) {
      this.events.onThreadUpsert?.(updated);
      if (updated.parentThreadId) {
        const toolCall = req.params.toolCall as { title?: string } | undefined;
        this.emitEvent(updated.parentThreadId, "subagent_completed", {
          childThreadId: updated.id,
          title: updated.title,
          outcome: "needs_approval",
          summary: String(toolCall?.title || "請求權限核准"),
          providerDriver: updated.providerDriver,
          providerBadge: updated.providerBadge,
          model: updated.model,
        });
      }
    }
  }

  private pickPermissionOption(
    options: Array<{ optionId?: string; kind?: string; name?: string }>,
    decision: ApprovalDecisionInput["decision"],
  ) {
    if (decision === "deny_always") {
      return options.find((o) => o.kind === "reject_always") ?? options.find((o) => o.kind === "reject_once");
    }
    if (decision === "deny") {
      return options.find((o) => o.kind === "reject_once") ?? options.find((o) => o.kind === "reject_always");
    }
    if (decision === "approve_always") {
      return options.find((o) => o.kind === "allow_always");
    }
    return options.find((o) => o.kind === "allow_once") ?? options.find((o) => o.kind === "allow_always");
  }

  private markThreadError(
    threadId: string,
    message: string,
    meta?: { reason?: string; errorCode?: number },
  ): Thread | null {
    this.emitEvent(threadId, "error", {
      message,
      ...(meta?.reason ? { reason: meta.reason } : {}),
      ...(meta?.errorCode !== undefined ? { errorCode: meta.errorCode } : {}),
    });
    return this.store.updateThread(threadId, { status: "error", unread: true });
  }

  private refreshParentAfterChildChange(parentId: string): Thread | null {
    let parent = this.store.recomputeSubagentCounts(parentId);
    if (parent && parent.status === "waiting_subagent") {
      const hasActiveChild = this.store
        .listChildThreads(parentId)
        .some((c) => c.status === "running" || c.status === "needs_approval" || c.status === "waiting_subagent");
      if (!hasActiveChild && !this.sessions.get(parentId)?.running) {
        parent = this.store.updateThread(parentId, { status: "idle" }) ?? parent;
      }
    }
    if (parent) this.events.onThreadUpsert?.(parent);
    return parent;
  }

  private notifyParentThread(
    child: Thread,
    outcome: "completed" | "error" | "stopped",
    summary: string,
    durationMs?: number,
  ): void {
    const parentId = child.parentThreadId;
    if (!parentId) return;
    const parent = this.store.getThread(parentId);
    if (!parent) return;

    this.emitEvent(parentId, "subagent_completed", {
      childThreadId: child.id,
      title: child.title,
      outcome,
      summary: summary.slice(0, 600),
      providerDriver: child.providerDriver,
      providerBadge: child.providerBadge,
      model: child.model,
      ...(durationMs != null ? { durationMs } : {}),
    });
    const refreshed = this.refreshParentAfterChildChange(parentId) ?? parent;

    // Wake or queue onto the parent thread even if the parent is currently idle/silent,
    // so abnormal stops, errors, and completions are always reported back.
    if (refreshed.status !== "stopped" && !refreshed.settled) {
      const label = outcome === "stopped" ? "stopped abnormally" : outcome;
      const note = `[Subagent ${child.id} "${child.title}" ${label}]: ${summary.slice(0, 1000)}`;
      void this.sendMessage(parentId, { content: note, mode: "queue" }, { source: "subagent" }).catch(() => {
        // Parent might be unavailable; event is already recorded.
      });
    }
  }

  private getLatestAssistantSummary(threadId: string): string {
    const events = this.store.getRecentThreadEvents(threadId, 15);
    for (let i = events.length - 1; i >= 0; i -= 1) {
      if (events[i].kind === "assistant_message" && typeof events[i].payload.content === "string") {
        return String(events[i].payload.content);
      }
    }
    return "Finished";
  }

  organizeThread(
    threadId: string,
    input: { action: "settle" | "unsettle" | "rename"; title?: string },
  ): Thread | null {
    const existing = this.store.getThread(threadId);
    if (!existing) return null;
    const patch: Parameters<DaemonStore["updateThread"]>[1] = {};
    if (input.action === "settle") patch.settled = true;
    else if (input.action === "unsettle") patch.settled = false;
    else if (input.action === "rename") {
      const nextTitle = input.title?.trim();
      if (!nextTitle) throw new Error("title is required for rename");
      patch.title = nextTitle;
    } else {
      throw new Error(`Unknown organize action: ${String(input.action)}`);
    }
    const updated = this.store.updateThread(threadId, patch);
    if (updated) {
      this.events.onThreadUpsert?.(updated);
      if (input.action === "settle" || input.action === "unsettle") {
        this.emitEvent(threadId, "system_notice", {
          message: input.action === "settle" ? "已結案收納此對話" : "已重新開啟此對話",
        });
      }
      if (input.action === "settle" && updated.worktreePath) {
        void this.cleanupSettledWorktree(threadId);
      }
    }
    return updated;
  }

  private async cleanupSettledWorktree(threadId: string): Promise<void> {
    await this.mutations.run(threadId, async () => {
      const current = this.store.getThread(threadId);
      if (!current?.settled || !current.worktreePath) return;
      const result = await this.git
        .cleanupWorktree(current.cwd, current.worktreePath, current.branch)
        .catch(() => null);
      if (!result?.worktreeRemoved) return;
      const cleaned = this.store.updateThread(threadId, {
        worktreePath: null,
        ...(result.branchDeleted ? { branch: null } : {}),
      });
      if (cleaned) this.events.onThreadUpsert?.(cleaned);
    });
  }

  async cleanExpiredMergedWorktrees(nowMs = Date.now(), overrideMaxAgeDays?: number): Promise<number> {
    const settings = this.store.getAppSettings();
    if (settings.autoCleanMergedWorktrees === false) return 0;
    const maxAgeDays = overrideMaxAgeDays ?? settings.autoCleanWorktreeDays ?? 7;
    if (!Number.isFinite(maxAgeDays) || maxAgeDays <= 0) return 0;
    const maxAgeMs = maxAgeDays * 24 * 60 * 60 * 1000;
    const candidates = this.store.listThreads().filter((t) => {
      if (!t.worktreePath) return false;
      if (["running", "waiting_subagent", "needs_approval"].includes(t.status)) return false;
      const ts = Date.parse(t.lastMessageAt || t.updatedAt);
      return Number.isFinite(ts) && nowMs - ts >= maxAgeMs;
    });
    let removedCount = 0;
    for (const candidate of candidates) {
      await this.mutations.run(candidate.id, async () => {
        const current = this.store.getThread(candidate.id);
        if (!current?.worktreePath) return;
        if (["running", "waiting_subagent", "needs_approval"].includes(current.status)) return;
        const result = await this.git
          .cleanupWorktree(current.cwd, current.worktreePath, current.branch)
          .catch(() => null);
        if (!result?.worktreeRemoved && !result?.branchDeleted) return;
        removedCount += 1;
        const cleaned = this.store.updateThread(current.id, {
          ...(result.worktreeRemoved ? { worktreePath: null } : {}),
          ...(result.branchDeleted ? { branch: null } : {}),
        });
        if (cleaned) this.events.onThreadUpsert?.(cleaned);
      });
    }
    return removedCount;
  }

  requestSecret(
    threadId: string,
    opts: { label: string; reason?: string; delivery: "value" | "file"; timeoutMs: number },
  ): Promise<{ ok: boolean; delivery: "value" | "file"; value?: string; filePath?: string; status: string }> {
    const requestId = `sec_${crypto.randomBytes(6).toString("hex")}`;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        if (!this.pendingSecrets.delete(requestId)) return;
        this.emitEvent(threadId, "secret_resolved", { requestId, status: "timeout" });
        this.restoreRequestStatus(threadId);
        resolve({ ok: false, delivery: opts.delivery, status: "timeout" });
      }, opts.timeoutMs);
      timer.unref?.();

      this.pendingSecrets.set(requestId, {
        requestId,
        threadId,
        delivery: opts.delivery,
        timer,
        resolve,
      });

      this.emitEvent(threadId, "secret_request", {
        requestId,
        label: opts.label,
        reason: opts.reason ?? "",
        delivery: opts.delivery,
      });
      const updated = this.store.updateThread(threadId, { status: "needs_approval", unread: true });
      if (updated) {
        this.events.onThreadUpsert?.(updated);
        if (updated.parentThreadId) {
          this.emitEvent(updated.parentThreadId, "subagent_completed", {
            childThreadId: updated.id,
            title: updated.title,
            outcome: "needs_approval",
            summary: `請求輸入密鑰：${opts.label}`,
            providerDriver: updated.providerDriver,
            providerBadge: updated.providerBadge,
            model: updated.model,
          });
        }
      }
    });
  }

  submitSecret(threadId: string, input: SecretSubmissionInput): boolean {
    const pending = this.pendingSecrets.get(input.requestId);
    if (!pending || pending.threadId !== threadId) return false;
    this.pendingSecrets.delete(input.requestId);
    clearTimeout(pending.timer);

    this.restoreRequestStatus(threadId);

    if (input.cancelled || !input.value) {
      this.emitEvent(threadId, "secret_resolved", { requestId: input.requestId, status: "cancelled" });
      pending.resolve({ ok: false, delivery: pending.delivery, status: "cancelled" });
      return true;
    }

    this.emitEvent(threadId, "secret_resolved", { requestId: input.requestId, status: "submitted" });
    if (pending.delivery === "file") {
      const filePath = path.join(os.tmpdir(), `tavcode-secret-${input.requestId}.txt`);
      fs.writeFileSync(filePath, input.value, { encoding: "utf8", mode: 0o600 });
      pending.resolve({ ok: true, delivery: "file", filePath, status: "submitted" });
    } else {
      pending.resolve({ ok: true, delivery: "value", value: input.value, status: "submitted" });
    }
    return true;
  }

  private scheduleAutoResumeRetry(
    threadId: string,
    attempt: { retryCount: number; items: AutoResumeItem[]; detail?: string },
    detail?: string,
    queued: SendMessageInput[] = [],
    resetAt?: string | null,
  ): Thread | null {
    if (this.store.getAppSettings().autoResumeEnabled === false) return null;
    const thread = this.store.getThread(threadId);
    if (!thread) return null;
    const nextRetry = attempt.retryCount + 1;
    if (nextRetry > MAX_AUTO_RESUME_RETRIES) {
      this.emitEvent(threadId, "system_notice", {
        message: `自動恢復已重試 ${MAX_AUTO_RESUME_RETRIES} 次仍失敗，已停止重試`,
      });
      return null;
    }
    const nowMs = Date.now();
    const existing = thread.autoResume;
    const resumeAt = new Date(Math.max(nowMs + AUTO_RESUME_RETRY_DELAY_MS, resetAt ? Date.parse(resetAt) : 0,
      existing ? Date.parse(existing.resumeAt) || 0 : 0)).toISOString();
    const nowIso = new Date(nowMs).toISOString();
    const autoResume: ThreadAutoResume = {
      resumeAt,
      reason: "limit_reached",
      detail: detail || attempt.detail,
      providerInstanceId: thread.providerInstanceId,
      items: [
        ...attempt.items.map(item => ({ ...item, attempted: true })),
        ...queued.map(({ content, attachments }) => {
          const cleanAtt = attachments?.length ? materializeAttachments(attachments) : undefined;
          return {
            id: `ar_${crypto.randomBytes(5).toString("hex")}`,
            content,
            attachments: cleanAtt?.length ? cleanAtt : undefined,
            createdAt: nowIso,
          };
        }),
        ...(existing?.items ?? []),
      ],
      retryCount: nextRetry,
      createdAt: nowIso,
      updatedAt: nowIso,
    };
    const updated = this.store.updateThread(threadId, { autoResume, settled: false });
    if (updated) this.events.onThreadUpsert?.(updated);
    this.emitEvent(threadId, "system_notice", {
      message: `自動恢復失敗，已排定第 ${nextRetry}/${MAX_AUTO_RESUME_RETRIES} 次重試`,
      resumeAt,
    });
    return updated;
  }

  private scheduleAutoResumeFromLimit(
    threadId: string,
    resumeAt: string | null,
    detail: string,
    items: Array<{ content: string; attachments?: SendMessageInput["attachments"] }>,
  ): Thread | null {
    if (this.store.getAppSettings().autoResumeEnabled === false) return null;
    const thread = this.store.getThread(threadId);
    if (!thread) return null;
    if (!resumeAt) {
      // Some adapters return only 429. A later probe must never resurrect a
      // cancelled schedule or replay a turn superseded while it was in flight.
      const seq = this.store.getLatestEventSeq(threadId);
      void this.usageRefresh?.(thread.providerInstanceId).then(snapshot => {
        if (!snapshot) return;
        const reset = resolveResumeAtFromUsage([snapshot], thread.providerInstanceId, Date.now(), thread.model);
        if (!reset) return;
        const current = this.store.getThread(threadId);
        if (!current || current.status !== "error" || current.providerInstanceId !== thread.providerInstanceId ||
            current.autoResume?.updatedAt !== thread.autoResume?.updatedAt ||
            this.store.getLatestEventSeq(threadId) !== seq) return;
        this.scheduleAutoResumeFromLimit(threadId, reset, detail, items);
      }).catch(error => console.warn("查詢額度重置時間失敗", error));
      return null;
    }
    const now = new Date().toISOString();
    const existing = thread.autoResume;
    if (existing && existing.providerInstanceId !== thread.providerInstanceId) {
      this.emitEvent(threadId, "system_notice", { message: "已保留原供應商的排程，本次訊息未加入排程" });
      return null;
    }
    const nextItems: AutoResumeItem[] = [];
    for (const item of items) {
      const content = item.content.trim();
      if (!content && !item.attachments?.length) continue;
      const cleanAtt = item.attachments?.length ? materializeAttachments(item.attachments) : undefined;
      nextItems.push({
        attempted: nextItems.length === 0,
        id: `ar_${crypto.randomBytes(5).toString("hex")}`,
        content,
        attachments: cleanAtt?.length ? cleanAtt : undefined,
        createdAt: now,
      });
    }
    const autoResume: ThreadAutoResume = {
      resumeAt,
      reason: "limit_reached",
      detail,
      providerInstanceId: thread.providerInstanceId,
      items: [...nextItems, ...(existing?.items ?? [])],
      createdAt: existing?.createdAt ?? now,
      updatedAt: now,
    };
    const updated = this.store.updateThread(threadId, { autoResume, settled: false });
    if (updated) this.events.onThreadUpsert?.(updated);
    this.emitEvent(threadId, "system_notice", {
      message: `已達額度上限，已排程於重置後自動繼續`,
      resumeAt,
      detail,
    });
    return updated;
  }

  queueAutoResume(
    threadId: string,
    input: {
      content: string;
      attachments?: SendMessageInput["attachments"];
      reason?: ThreadAutoResume["reason"];
      resumeAt?: string;
      detail?: string;
    },
  ): Thread | null {
    const thread = this.store.getThread(threadId);
    if (!thread) return null;
    const content = input.content.trim();
    if (!content && !input.attachments?.length) {
      throw new Error("請輸入要排程送出的訊息內容");
    }
    const existing = thread.autoResume;
    if (existing && existing.providerInstanceId !== thread.providerInstanceId) {
      throw new Error("排程屬於其他供應商，請先切回原供應商或取消排程");
    }
    // Appending must not round a stored deadline again or shorten a retry delay.
    const resumeAt = existing?.resumeAt ??
      resolveResumeAt(input.resumeAt, this.store.listUsageSnapshots(), thread.providerInstanceId, Date.now(), thread.model);
    if (!resumeAt) {
      throw new Error("目前無額度重置時間資料，無法排程自動恢復");
    }
    const now = new Date().toISOString();
    const cleanAtt = input.attachments?.length ? materializeAttachments(input.attachments) : undefined;
    const newItem: AutoResumeItem = {
      id: `ar_${crypto.randomBytes(5).toString("hex")}`,
      content,
      attachments: cleanAtt?.length ? cleanAtt : undefined,
      createdAt: now,
    };
    const autoResume: ThreadAutoResume = {
      resumeAt,
      reason: existing?.reason ?? input.reason ?? "quota_exhausted",
      detail: input.detail ?? existing?.detail,
      providerInstanceId: thread.providerInstanceId,
      items: [...(existing?.items ?? []), newItem],
      retryCount: existing?.retryCount,
      createdAt: existing?.createdAt ?? now,
      updatedAt: now,
    };
    const updated = this.store.updateThread(threadId, { autoResume, settled: false });
    if (updated) this.events.onThreadUpsert?.(updated);
    return updated;
  }

  removeAutoResumeItem(threadId: string, itemId: string): Thread | null {
    const thread = this.store.getThread(threadId);
    if (!thread?.autoResume?.items.some(item => item.id === itemId)) return null;
    const schedule = thread.autoResume;
    const remaining = schedule.items.filter(i => i.id !== itemId);
    const nextAutoResume: ThreadAutoResume | null =
      remaining.length > 0
        ? { ...schedule, items: remaining, updatedAt: new Date().toISOString() }
        : null;
    if (nextAutoResume && schedule.reason === "limit_reached") {
      // Older queues don't mark items. Their interrupted prompt was first.
      const hasAttempt = schedule.items.some(i => i.attempted)
        ? remaining.some(i => i.attempted)
        : schedule.items[0].id !== itemId;
      if (!hasAttempt) {
        nextAutoResume.reason = "quota_exhausted";
        delete nextAutoResume.retryCount;
        delete nextAutoResume.detail;
      }
    }
    const updated = this.store.updateThread(threadId, { autoResume: nextAutoResume });
    if (updated) this.events.onThreadUpsert?.(updated);
    return updated;
  }

  cancelAutoResume(threadId: string): Thread | null {
    const thread = this.store.getThread(threadId);
    if (!thread) return null;
    this.pendingAutoAttempts.delete(threadId);
    const updated = this.store.updateThread(threadId, { autoResume: null });
    if (updated) this.events.onThreadUpsert?.(updated);
    return updated;
  }

  triggerAutoResumeNow(threadId: string, opts: { isAuto?: boolean } = {}) {
    const scheduled = this.store.getThread(threadId)?.autoResume;
    return this.mutations.run(threadId, () => this.resumeLocked(threadId, opts, scheduled?.updatedAt));
  }

  private async resumeLocked(threadId: string, opts: { isAuto?: boolean }, expected?: string): Promise<Thread | null> {
    const thread = this.store.getThread(threadId);
    if (!thread?.autoResume || thread.autoResume.updatedAt !== expected) return thread;
    const ar = thread.autoResume;
    if (thread.providerInstanceId !== ar.providerInstanceId) {
      if (opts.isAuto) return thread;
      throw new Error("排程屬於其他供應商，請先切回原供應商或取消排程");
    }
    if (opts.isAuto && (thread.status === "running" || thread.status === "needs_approval" ||
        (ar.reason !== "manual" && this.store.getAppSettings().autoResumeEnabled === false))) {
      return thread;
    }
    // sendLocked publishes the running state. Avoid briefly exposing the old
    // stopped/error status between clearing the queue and starting the turn.
    const cleared = this.store.updateThread(threadId, { autoResume: null });
    const items = ar.items.length
      ? ar.items
      : [{ id: "auto", content: "請繼續未完成的工作", createdAt: new Date().toISOString() }];
    if (opts.isAuto) {
      this.pendingAutoAttempts.set(threadId, {
        retryCount: ar.retryCount ?? 0,
        items,
        detail: ar.detail,
      });
    } else {
      this.pendingAutoAttempts.delete(threadId);
    }
    const combinedContent = items.map((i) => i.content).filter(Boolean).join("\n\n");
    const combinedAttachments = items.flatMap((i) => i.attachments ?? []);
    this.emitEvent(threadId, "system_notice", {
      message: opts.isAuto ? "自動繼續執行" : "已送出排程訊息",
    });
    try {
      const sent = await this.sendLocked(threadId, {
        content: combinedContent || "請繼續未完成的工作",
        attachments: combinedAttachments.length ? combinedAttachments : undefined,
        mode: "queue",
      });
      if (sent.queued && cleared) this.events.onThreadUpsert?.(cleared);
    } catch (err) {
      if (!opts.isAuto) {
        const restored = this.store.updateThread(threadId, { autoResume: ar });
        if (restored) this.events.onThreadUpsert?.(restored);
      } else {
        const attempt = this.pendingAutoAttempts.get(threadId);
        if (attempt) {
          this.pendingAutoAttempts.delete(threadId);
          const retry = this.scheduleAutoResumeRetry(
            threadId,
            attempt,
            err instanceof Error ? err.message.slice(0, 160) : String(err).slice(0, 160),
          );
          if (!retry && cleared) this.events.onThreadUpsert?.(cleared);
        }
      }
      throw err;
    }
    return this.store.getThread(threadId);
  }

  async runDueAutoResumes(nowMs = Date.now()): Promise<string[]> {
    const triggered: string[] = [];
    const schedules = this.store.listAutoResumeThreads();
    if (!schedules.length) return triggered;
    const globalEnabled = this.store.getAppSettings().autoResumeEnabled !== false;
    for (const thread of schedules) {
      const ar = thread.autoResume;
      if (!ar || ar.providerInstanceId !== thread.providerInstanceId) continue;
      if (!globalEnabled && ar.reason !== "manual") continue;
      if (thread.status === "running" || thread.status === "needs_approval") continue;
      const dueMs = Date.parse(ar.resumeAt);
      if (Number.isFinite(dueMs) && nowMs >= dueMs) {
        triggered.push(thread.id);
        void this.triggerAutoResumeNow(thread.id, { isAuto: true }).catch(() => {});
      }
    }
    return triggered;
  }

  reconcileAutoResumesWithUsage(snapshots: ProviderUsageSnapshot[], nowMs = Date.now()): void {
    const schedules = this.store.listAutoResumeThreads();
    if (!schedules.length) return;
    const globalEnabled = this.store.getAppSettings().autoResumeEnabled !== false;
    for (const thread of schedules) {
      const ar = thread.autoResume;
      if (!ar || ar.providerInstanceId !== thread.providerInstanceId || ar.retryCount) continue;
      if (!globalEnabled && ar.reason !== "manual") continue;
      const snapshot = snapshots.find(s => s.providerInstanceId === thread.providerInstanceId);
      if (!snapshot || !(Date.parse(snapshot.checkedAt) > Date.parse(ar.updatedAt))) continue;
      if (thread.status === "running" || thread.status === "needs_approval") continue;

      // If usage refresh shows quota has already recovered (< 98% across all windows), resume immediately even if resumeAt hasn't arrived yet.
      if (hasRecoveredQuota(snapshots, thread.providerInstanceId)) {
        void this.triggerAutoResumeNow(thread.id, { isAuto: true }).catch(() => {});
        continue;
      }

      const resolved = resolveResumeAtFromUsage(snapshots, thread.providerInstanceId, nowMs, thread.model);
      if (!resolved) continue;
      const currentMs = Date.parse(ar.resumeAt);
      const nextMs = Date.parse(resolved);
      if (!Number.isFinite(nextMs)) continue;
      if (!Number.isFinite(currentMs) || Math.abs(nextMs - currentMs) > 60_000) {
        const updated = this.store.updateThread(thread.id, {
          autoResume: { ...ar, resumeAt: resolved, updatedAt: new Date(nowMs).toISOString() },
        });
        if (updated) this.events.onThreadUpsert?.(updated);
      }
    }
  }

  async runDueScheduledTasks(nowDate = new Date()): Promise<string[]> {
    const due = this.store.listDueScheduledTasks(nowDate.toISOString());
    const triggered: string[] = [];
    for (const task of due) {
      const next = task.cron ? computeNextCronRun(task.cron, nowDate) : null;
      this.store.markScheduledTaskRun(task.id, next ? next.toISOString() : null);
      const thread = this.store.getThread(task.threadId);
      if (!thread) continue;
      triggered.push(task.id);
      this.emitEvent(task.threadId, "system_notice", {
        message: `排程任務觸發：${task.prompt.slice(0, 80)}`,
      });
      void this.sendMessage(task.threadId, { content: task.prompt, mode: "queue" }).catch(() => {});
    }
    return triggered;
  }

  getSessionCounts(): { active: number; idle: number } {
    let active = 0;
    let idle = 0;
    for (const session of this.sessions.values()) {
      if (session.cancelled || !session.client.isRunning) continue;
      if (session.running || session.queue.length > 0 || session.pendingPermissions.size > 0) {
        active += 1;
      } else {
        idle += 1;
      }
    }
    return { active, idle };
  }

  getActiveThreadIds(): Set<string> {
    const ids = new Set<string>(this.starting.keys());
    for (const [threadId, session] of this.sessions.entries()) {
      if (session.running || session.queue.length > 0 || session.pendingPermissions.size > 0) {
        ids.add(threadId);
      }
    }
    return ids;
  }

  /**
   * Returns ephemeral in-flight streaming events (seq: 0) for a currently running turn so
   * clients opening or reconnecting to a thread mid-turn see live progress without persisting
   * hundreds of thousands of intermediate delta/tool_update rows to SQLite.
   */
  getLiveTurnEvents(threadId: string): ThreadEvent[] {
    const session = this.sessions.get(threadId);
    if (!session || !session.running || session.cancelled) return [];
    const now = new Date().toISOString();
    const out: ThreadEvent[] = [];
    for (const live of session.turnTools.values()) {
      const overlay: Record<string, unknown> = { ...live.latestPayload };
      if (live.liveOutput) overlay.terminalOutput = live.liveOutput;
      out.push({
        seq: 0,
        id: live.eventId,
        threadId,
        kind: "tool_update",
        payload: overlay,
        createdAt: now,
      });
    }
    if (session.thinkingBuffer) {
      out.push({
        seq: 0,
        id: session.thinkingStreamId ?? `evt_live_th_${threadId}`,
        threadId,
        kind: "thinking_delta",
        payload: { text: session.thinkingBuffer },
        createdAt: now,
      });
    }
    if (session.assistantBuffer) {
      out.push({
        seq: 0,
        id: session.assistantStreamId ?? `evt_live_as_${threadId}`,
        threadId,
        kind: "assistant_delta",
        payload: { text: session.assistantBuffer },
        createdAt: now,
      });
    }
    return out;
  }

  async checkIdleSessions(nowMs = Date.now()): Promise<number> {
    const idleMinutes = this.store.getAppSettings().agentIdleShutdownMinutes ?? 60;
    if (!Number.isFinite(idleMinutes) || idleMinutes <= 0) return 0;
    const thresholdMs = idleMinutes * 60_000;

    const candidates: Array<{ threadId: string; session: ActiveSession }> = [];
    for (const [threadId, session] of this.sessions.entries()) {
      if (session.cancelled || session.running || session.queue.length > 0 || session.pendingPermissions.size > 0) {
        continue;
      }
      if (!session.client.isRunning) continue;
      const lastActivity = session.lastTurnCompletedAt || session.turnStartedAt;
      if (!lastActivity || nowMs - lastActivity < thresholdMs) continue;
      candidates.push({ threadId, session });
    }

    let closed = 0;
    for (const { threadId, session } of candidates) {
      if (await this.closeIdleSessionLocked(threadId, session)) {
        closed += 1;
      }
    }
    return closed;
  }

  async closeIdleSessionsNow(): Promise<number> {
    const candidates = Array.from(this.sessions.entries())
      .filter(([, s]) => !s.cancelled && !s.running && s.queue.length === 0 && s.pendingPermissions.size === 0)
      .map(([threadId, session]) => ({ threadId, session }));
    let closed = 0;
    for (const { threadId, session } of candidates) {
      if (await this.closeIdleSessionLocked(threadId, session)) {
        closed += 1;
      }
    }
    return closed;
  }

  private closeIdleSessionLocked(threadId: string, expected: ActiveSession): Promise<boolean> {
    return this.mutations.run(threadId, async () => {
      const current = this.sessions.get(threadId);
      if (!current || current !== expected) return false;
      if (current.cancelled || current.running || current.queue.length > 0 || current.pendingPermissions.size > 0) {
        return false;
      }
      for (const pending of this.pendingSecrets.values()) {
        if (pending.threadId === threadId) return false;
      }
      const thread = this.store.getThread(threadId);
      if (!thread || thread.status !== "idle") return false;

      current.cancelled = true;
      this.sessions.delete(threadId);
      this.mcpTokens.delete(current.mcpToken);
      if (current.sessionId && current.capabilities.sessionCapabilities?.close && current.client.isRunning) {
        await current.client.sessionClose(current.sessionId).catch(() => {});
      }
      const pid = current.client.pid;
      await current.client.dispose();
      if (pid) this.tracker.unregisterRoot(pid);
      return true;
    });
  }

  private flushThinkingToDb(session: ActiveSession): void {
    if (!session.thinkingBuffer) return;
    this.store.appendEvent(
      session.threadId,
      "thinking_delta",
      { text: session.thinkingBuffer },
      session.thinkingStreamId,
    );
    session.thinkingBuffer = "";
    session.thinkingStreamId = undefined;
  }

  /**
   * Persists the full consolidated (reasonably bounded) tool payloads for the turn that just ended.
   * Compaction of this turn's verbose details is deferred until the next user turn starts.
   */
  private persistSessionToolsInDb(session: ActiveSession): void {
    if (session.turnTools.size === 0) return;
    for (const live of session.turnTools.values()) {
      const finalPayload: Record<string, unknown> = { ...live.latestPayload };
      if (live.liveOutput) {
        finalPayload.terminalOutput = clipHeadTail(live.liveOutput, MAX_UNCOMPACTED_TOOL_OUTPUT_CHARS);
      }
      if (live.compact.locations.size > 0) {
        finalPayload.locations = Array.from(live.compact.locations).map((p) => ({ path: p }));
      }
      if (finalPayload.status !== "failed") finalPayload.status = "completed";
      this.store.updateEventPayload(
        live.eventId,
        boundUncompactedToolPayload(finalPayload, MAX_UNCOMPACTED_TOOL_OUTPUT_CHARS),
      );
    }
    session.turnTools.clear();
    session.lastToolKey = undefined;
  }

  private finishTurnPersistence(session: ActiveSession): void {
    this.flushThinkingToDb(session);
    if (session.assistantBuffer.trim()) {
      this.emitEvent(session.threadId, "assistant_message", { content: session.assistantBuffer });
      session.assistantBuffer = "";
      session.assistantStreamId = undefined;
    }
    this.persistSessionToolsInDb(session);
  }

  emitCustomEvent(
    threadId: string,
    kind: ThreadEvent["kind"],
    payload: Record<string, unknown>,
  ): ThreadEvent {
    return this.emitEvent(threadId, kind, payload);
  }

  private emitLiveEvent(
    threadId: string,
    kind: ThreadEvent["kind"],
    payload: Record<string, unknown>,
    id?: string,
  ): ThreadEvent {
    const evt: ThreadEvent = {
      seq: 0,
      id: id ?? `evt_${crypto.randomBytes(6).toString("hex")}`,
      threadId,
      kind,
      payload,
      createdAt: new Date().toISOString(),
    };
    this.events.onThreadEvent?.(evt);
    return evt;
  }

  private emitEvent(
    threadId: string,
    kind: ThreadEvent["kind"],
    payload: Record<string, unknown>,
  ): ThreadEvent {
    const evt = this.store.appendEvent(threadId, kind, payload);
    this.events.onThreadEvent?.(evt);
    return evt;
  }
}
