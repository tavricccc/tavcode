import { acceptsToken } from "../auth/middleware.js";
import bashScript from "../bashScript.cjs";
import type { Request, Response } from "express";
import { APP_VERSION, type CustomMcpServerConfig, type RuntimeMode, type ThinkingLevel, type ThreadEvent, type ThreadStatus } from "@tavcode/shared";
import type { SessionManager } from "../acp/sessionManager.js";
import type { DaemonStore } from "../db/store.js";
import { resolvePersistedDiffCounts, type GitService } from "../git/service.js";
import type { InstanceManager } from "../instances/manager.js";
import type { PeerManager } from "../peers/manager.js";
import type { ProcessTracker } from "../processes/tracker.js";
import type { UsageProbeService } from "../usage/probes.js";
import { loadAndPrepareHtml, previewHtml } from "./htmlPreview.js";
import { computeNextCronRun } from "./scheduler.js";

interface JsonRpcRequest {
  jsonrpc?: string;
  id?: number | string | null;
  method?: string;
  params?: Record<string, unknown>;
}

interface McpToolDef {
  name: string;
  description: string;
  keywords?: string[];
  inputSchema: Record<string, unknown>;
}

/**
 * Eager core tools returned in `tools/list`. Kept intentionally compact to minimize per-turn prompt tokens.
 * All other tools live in DEFERRED_MCP_TOOLS and are discovered via `tool_search` and invoked via `tool_call`.
 */
const EAGER_MCP_TOOLS: McpToolDef[] = [
  {
    name: "list_instances",
    description: "List provider instances, models, and cached usage.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "delegate_task",
    description: "Spawn a child subagent on a provider instance (isolation: shared|worktree).",
    inputSchema: {
      type: "object",
      required: ["instance", "task"],
      properties: {
        instance: { type: "string" },
        task: { type: "string" },
        title: { type: "string" },
        cwd: { type: "string" },
        model: { type: "string" },
        thinkingLevel: { type: "string", enum: ["low", "medium", "high", "xhigh", "max"] },
        runtimeMode: {
          type: "string",
          enum: ["approval-required", "auto-accept-edits", "auto", "full-access"],
        },
        isolation: { type: "string", enum: ["shared", "worktree"] },
        environment: { type: "string" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "delegate_status",
    description:
      "Read status and final report of a delegated child thread. Default returns final report only; set includeProcess=true for text-only process or includeTools=true to include tool calls/thinking.",
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: {
        threadId: { type: "string" },
        includeProcess: { type: "boolean", description: "Include intermediate text messages (no tool calls/thinking)." },
        includeTools: { type: "boolean", description: "Also include tool calls and thinking." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "delegate_cancel",
    description: "Stop a delegated child thread and its process tree.",
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: { threadId: { type: "string" } },
      additionalProperties: false,
    },
  },
  {
    name: "tool_search",
    description:
      "Find deferred tavcode tools (thread_*, html_preview/render, prepare_bash, request_secret, schedule_*, mcp_server_update, register_background_process). Exact tool name returns full schema; broad query returns compact candidates.",
    inputSchema: {
      type: "object",
      required: ["query"],
      properties: { query: { type: "string" } },
      additionalProperties: false,
    },
  },
  {
    name: "tool_call",
    description: "Invoke any deferred tavcode tool by exact name (use tool_search first for schema).",
    inputSchema: {
      type: "object",
      required: ["name"],
      properties: {
        name: { type: "string" },
        arguments: { type: "object" },
      },
      additionalProperties: false,
    },
  },
];

const DEFERRED_MCP_TOOLS: McpToolDef[] = [
  {
    name: "prepare_bash",
    description: "Stage a long or backslash-sensitive Git Bash script without executing it. Run the returned command in Bash using normal permissions. No secrets.",
    inputSchema: {
      type: "object", properties: { command: { type: "string" } },
      required: ["command"], additionalProperties: false,
    },
  },
  {
    name: "thread_create",
    description:
      "Create an independent top-level thread (NOT a subagent) for handoff or starting separate work, optionally on another provider/model/worktree/device.",
    keywords: ["thread", "create", "launch", "new", "handoff", "開新對話", "接續"],
    inputSchema: {
      type: "object",
      properties: {
        title: { type: "string" },
        prompt: { type: "string", description: "Optional initial prompt to start immediately." },
        instance: { type: "string", description: "Provider instance name/id; defaults to current thread's." },
        model: { type: "string" },
        thinkingLevel: { type: "string", enum: ["low", "medium", "high", "xhigh", "max"] },
        runtimeMode: {
          type: "string",
          enum: ["approval-required", "auto-accept-edits", "auto", "full-access"],
        },
        cwd: { type: "string", description: "Working directory; defaults to current project root." },
        isolation: { type: "string", enum: ["shared", "worktree"] },
        environment: { type: "string", description: "Optional target device/environment ID." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_list",
    description: "List threads filtered by project, environment, status, or settled state.",
    keywords: ["thread", "list", "settle", "archive"],
    inputSchema: {
      type: "object",
      properties: {
        projectId: { type: "string" },
        environmentId: { type: "string" },
        status: {
          type: "string",
          enum: ["idle", "running", "waiting_subagent", "needs_approval", "error", "stopped"],
        },
        includeSettled: { type: "boolean" },
        limit: { type: "number" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_read",
    description:
      "Read a thread by ID (thr_...). Modes: 'status' (lightweight progress, no git/history), 'overview' (default; omits git changedFiles unless includeDiff=true), 'range' (paginated via afterSeq/nextSeq/hasMore). Default compacts text/tools; set full=true (e.g. afterSeq=seq-1, limit=1) for raw event.",
    keywords: ["thread", "read", "context", "history", "status", "progress"],
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: {
        threadId: { type: "string" },
        environmentId: { type: "string" },
        mode: { type: "string", enum: ["status", "overview", "range"] },
        afterSeq: { type: "number", description: "Exclusive cursor for mode='range' (returns seq > afterSeq)." },
        offset: { type: "number" },
        limit: { type: "number" },
        maxBytes: { type: "number", description: "Optional UTF-8 byte budget for returned events." },
        includeTools: { type: "boolean", description: "Include summarized tool_call/tool_update/plan events (default false)." },
        includeThinking: { type: "boolean", description: "Include thinking events (default false)." },
        includeDiff: { type: "boolean", description: "For mode='overview', run git diff and include changedFiles (default false)." },
        full: { type: "boolean", description: "Return raw uncompacted event payloads instead of compact summaries (default false)." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_search",
    description: "Keyword search inside a thread's persisted events.",
    keywords: ["thread", "search", "grep"],
    inputSchema: {
      type: "object",
      required: ["threadId", "query"],
      properties: {
        threadId: { type: "string" },
        query: { type: "string" },
        limit: { type: "number" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_send",
    description: "Send a prompt to another thread or wake a finished subagent.",
    keywords: ["thread", "send", "message"],
    inputSchema: {
      type: "object",
      required: ["threadId", "message"],
      properties: {
        threadId: { type: "string" },
        message: { type: "string" },
        mode: { type: "string", enum: ["queue", "steer"] },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_organize",
    description:
      "Organize a thread (defaults to current thread): settle (archive/done), unsettle (reopen), or rename.",
    keywords: ["thread", "organize", "settle", "unsettle", "archive", "rename", "結案"],
    inputSchema: {
      type: "object",
      required: ["action"],
      properties: {
        threadId: { type: "string", description: "Target thread ID; omits to target current thread." },
        action: { type: "string", enum: ["settle", "unsettle", "rename"] },
        title: { type: "string", description: "Required when action is 'rename'." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "html_preview",
    description:
      "Preview self-contained HTML before html_render. Returns PNG, contentHeight, console. Inline <style>/<script>; local image paths auto-inline. Avoid vh/vb/vmax.",
    keywords: ["html", "preview", "chart", "visual", "render"],
    inputSchema: {
      type: "object",
      properties: {
        path: { type: "string" },
        html: { type: "string" },
        width: { type: "number", description: "240..1600, default 728" },
        appearance: { type: "string", enum: ["light", "dark"] },
      },
      additionalProperties: false,
    },
  },
  {
    name: "html_render",
    description:
      "Render finished HTML inline in the conversation. Inherits theme CSS vars (--background, --foreground, --muted, --card, --border, --primary, --accent, --chart-1..6, --font-sans, --font-mono).",
    keywords: ["html", "render", "chart", "visual", "preview"],
    inputSchema: {
      type: "object",
      required: ["title", "height"],
      properties: {
        path: { type: "string" },
        html: { type: "string" },
        title: { type: "string" },
        height: { type: "number", description: "80..2000 px" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "request_secret",
    description:
      "Ask the user for a password, token, PIN, or sudo secret via a masked UI prompt (never stored in chat history). delivery='file' writes to a 0600 temp file and returns its path.",
    keywords: ["secret", "password", "token", "sudo", "pin", "auth", "密鑰"],
    inputSchema: {
      type: "object",
      required: ["label"],
      properties: {
        label: { type: "string", description: "Short prompt label, e.g. 'GitHub Token' or 'sudo password'." },
        reason: { type: "string" },
        delivery: { type: "string", enum: ["value", "file"], description: "Default 'value'." },
        timeoutSeconds: { type: "number", description: "Wait timeout, default 300." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "schedule_task",
    description:
      "Schedule a one-shot (delaySeconds) or recurring (5-field cron) prompt that wakes this thread automatically.",
    keywords: ["schedule", "cron", "timer", "remind", "排程"],
    inputSchema: {
      type: "object",
      required: ["prompt"],
      properties: {
        prompt: { type: "string" },
        delaySeconds: { type: "number", description: "One-shot delay in seconds." },
        cron: { type: "string", description: "5-field cron expression, e.g. '0 9 * * *'." },
        maxRuns: { type: "number", description: "Optional max trigger count for cron." },
        threadId: { type: "string", description: "Defaults to current thread." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "schedule_list",
    description: "List active scheduled tasks (optionally filtered by threadId).",
    keywords: ["schedule", "list", "cron", "timer"],
    inputSchema: {
      type: "object",
      properties: {
        threadId: { type: "string" },
        includeInactive: { type: "boolean" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "schedule_cancel",
    description: "Cancel an active scheduled task by ID.",
    keywords: ["schedule", "cancel", "delete", "cron", "timer"],
    inputSchema: {
      type: "object",
      required: ["taskId"],
      properties: { taskId: { type: "string" } },
      additionalProperties: false,
    },
  },
  {
    name: "mcp_server_update",
    description:
      "Manage shared MCP servers injected into tavcode agent sessions: action 'list', 'upsert', or 'remove'.",
    keywords: ["mcp", "server", "plugin", "tool"],
    inputSchema: {
      type: "object",
      required: ["action"],
      properties: {
        action: { type: "string", enum: ["list", "upsert", "remove"] },
        name: { type: "string" },
        type: { type: "string", enum: ["http", "sse", "stdio"] },
        url: { type: "string" },
        headers: {
          type: "array",
          items: {
            type: "object",
            required: ["name", "value"],
            properties: { name: { type: "string" }, value: { type: "string" } },
          },
        },
        command: { type: "string" },
        args: { type: "array", items: { type: "string" } },
        env: {
          type: "array",
          items: {
            type: "object",
            required: ["name", "value"],
            properties: { name: { type: "string" }, value: { type: "string" } },
          },
        },
        enabled: { type: "boolean" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "register_background_process",
    description: "Register a detached background process (e.g. dev server) in the Processes panel.",
    keywords: ["process", "background", "pid", "server"],
    inputSchema: {
      type: "object",
      required: ["pid", "label"],
      properties: {
        pid: { type: "number" },
        label: { type: "string" },
        port: { type: "number" },
        cwd: { type: "string" },
      },
      additionalProperties: false,
    },
  },
];

const DEFAULT_RANGE_LIMIT = 30;
const DEFAULT_OVERVIEW_LIMIT = 6;
const DEFAULT_RANGE_MAX_BYTES = 12_000;
const DEFAULT_FULL_RANGE_MAX_BYTES = 65_536;
const DEFAULT_OVERVIEW_MAX_BYTES = 8_000;
const DEFAULT_DELEGATE_PROCESS_LIMIT = 20;
const DEFAULT_DELEGATE_PROCESS_MAX_BYTES = 12_000;
const STATUS_LAST_MSG_CHARS = 400;
const OVERVIEW_TEXT_CHARS = 600;
const RANGE_TEXT_CHARS = 1200;
const DELEGATE_TEXT_CHARS = 800;
const THINKING_CHARS = 400;
const TOOL_TITLE_CHARS = 140;
const SCALAR_TEXT_CHARS = 400;

const BULKY_TOOL_KEYS = [
  "rawInput",
  "args",
  "input",
  "rawOutput",
  "output",
  "content",
  "_meta",
  "diff",
  "patch",
  "changes",
];

function truncateUnicode(str: string, maxCodePoints: number): { text: string; truncated: boolean } {
  if (maxCodePoints <= 0) return { text: str.length ? "…" : "", truncated: str.length > 0 };
  if (str.length <= maxCodePoints) return { text: str, truncated: false };
  let count = 0;
  let idx = 0;
  while (idx < str.length && count < maxCodePoints) {
    const cp = str.codePointAt(idx)!;
    idx += cp > 0xffff ? 2 : 1;
    count += 1;
  }
  if (idx >= str.length) return { text: str, truncated: false };
  return { text: `${str.slice(0, idx)}…`, truncated: true };
}

function jsonByteLength(value: unknown): number {
  return Buffer.byteLength(JSON.stringify(value), "utf8");
}

function firstNonEmptyString(...values: unknown[]): string | undefined {
  for (const v of values) {
    if (typeof v === "string" && v.trim()) return v.trim();
  }
  return undefined;
}

function compactToolPayload(payload: Record<string, unknown>): {
  payload: Record<string, unknown>;
  truncated: boolean;
} {
  const out: Record<string, unknown> = {};
  let truncated = false;

  const toolCallId = firstNonEmptyString(payload.toolCallId, payload.callId, payload.id);
  if (toolCallId) out.toolCallId = toolCallId;

  const name = firstNonEmptyString(payload.name, payload.toolName, payload.tool, payload.kind);
  if (name) out.name = name;

  if (typeof payload.status === "string" && payload.status) {
    out.status = payload.status;
  }

  if (typeof payload.title === "string" && payload.title) {
    const t = truncateUnicode(payload.title, TOOL_TITLE_CHARS);
    out.title = t.text;
    if (t.truncated) truncated = true;
  }

  if (Array.isArray(payload.locations) && payload.locations.length > 0) {
    const paths: string[] = [];
    for (const loc of payload.locations) {
      if (paths.length >= 3) break;
      const p =
        typeof loc === "string"
          ? loc
          : loc && typeof loc === "object" && typeof (loc as { path?: unknown }).path === "string"
            ? (loc as { path: string }).path
            : "";
      if (p) {
        const tp = truncateUnicode(p, 160);
        paths.push(tp.text);
        if (tp.truncated) truncated = true;
      }
    }
    if (paths.length > 0) out.locations = paths;
    if (payload.locations.length > 3) truncated = true;
  }

  if (!truncated) {
    for (const key of BULKY_TOOL_KEYS) {
      if (payload[key] !== undefined && payload[key] !== null) {
        truncated = true;
        break;
      }
    }
  }

  return { payload: out, truncated };
}

function compactGenericPayload(payload: Record<string, unknown>): {
  payload: Record<string, unknown>;
  truncated: boolean;
} {
  const out: Record<string, unknown> = {};
  let truncated = false;
  for (const [k, v] of Object.entries(payload)) {
    if (v === null || v === undefined) continue;
    if (typeof v === "string") {
      const t = truncateUnicode(v, SCALAR_TEXT_CHARS);
      out[k] = t.text;
      if (t.truncated) truncated = true;
    } else if (typeof v === "number" || typeof v === "boolean") {
      out[k] = v;
    } else {
      truncated = true;
    }
  }
  return { payload: out, truncated };
}

function compactEvent(
  e: ThreadEvent,
  textMaxChars: number,
): { event: Record<string, unknown>; truncated: boolean } {
  let payload: Record<string, unknown>;
  let truncated = false;

  if (e.kind === "user_message" || e.kind === "assistant_message") {
    payload = {};
    if (typeof e.payload.content === "string") {
      const t = truncateUnicode(e.payload.content, textMaxChars);
      payload.content = t.text;
      truncated = t.truncated;
    } else if (e.payload.content !== undefined) {
      payload.content = e.payload.content;
    }
    if (Array.isArray(e.payload.attachments) && e.payload.attachments.length > 0) {
      payload.attachmentsCount = e.payload.attachments.length;
      truncated = true;
    }
  } else if (e.kind === "thinking_delta") {
    payload = {};
    if (typeof e.payload.text === "string") {
      const t = truncateUnicode(e.payload.text, THINKING_CHARS);
      payload.text = t.text;
      truncated = t.truncated;
    }
  } else if (e.kind === "tool_call" || e.kind === "tool_update") {
    const res = compactToolPayload(e.payload);
    payload = res.payload;
    truncated = res.truncated;
  } else if (e.kind === "plan") {
    payload = {};
    if (Array.isArray(e.payload.entries)) {
      const entries = e.payload.entries.slice(0, 8).map((entry) => {
        if (!entry || typeof entry !== "object") return entry;
        const obj = entry as Record<string, unknown>;
        const item: Record<string, unknown> = {};
        if (typeof obj.content === "string") {
          const t = truncateUnicode(obj.content, 100);
          item.content = t.text;
          if (t.truncated) truncated = true;
        }
        if (typeof obj.status === "string") item.status = obj.status;
        return item;
      });
      payload.entries = entries;
      if (e.payload.entries.length > 8) {
        payload.totalEntries = e.payload.entries.length;
        truncated = true;
      }
    }
  } else if (e.kind === "status_change") {
    payload = {};
    if (typeof e.payload.status === "string") payload.status = e.payload.status;
    if (typeof e.payload.reason === "string") {
      const t = truncateUnicode(e.payload.reason, 200);
      payload.reason = t.text;
      if (t.truncated) truncated = true;
    }
    if (typeof e.payload.messageId === "string") payload.messageId = e.payload.messageId;
    if (e.payload.commands !== undefined) truncated = true;
  } else if (e.kind === "html_render") {
    payload = {};
    if (typeof e.payload.title === "string") {
      const t = truncateUnicode(e.payload.title, TOOL_TITLE_CHARS);
      payload.title = t.text;
    }
    if (typeof e.payload.height === "number") payload.height = e.payload.height;
    if (e.payload.html !== undefined) truncated = true;
  } else {
    const res = compactGenericPayload(e.payload);
    payload = res.payload;
    truncated = res.truncated;
  }

  const event: Record<string, unknown> = {
    seq: e.seq,
    kind: e.kind,
    payload,
    createdAt: e.createdAt,
  };
  if (truncated) event.truncated = true;
  return { event, truncated };
}

function takeNewestWithinBytes(
  items: Array<Record<string, unknown>>,
  maxBytes: number,
): { items: Array<Record<string, unknown>>; dropped: boolean } {
  if (items.length === 0) return { items: [], dropped: false };
  const selected: Array<Record<string, unknown>> = [];
  let usedBytes = 2; // []
  for (let i = items.length - 1; i >= 0; i--) {
    const itemBytes = jsonByteLength(items[i]) + (selected.length > 0 ? 1 : 0);
    if (selected.length > 0 && usedBytes + itemBytes > maxBytes) {
      return { items: selected.reverse(), dropped: true };
    }
    selected.push(items[i]);
    usedBytes += itemBytes;
  }
  return { items: selected.reverse(), dropped: false };
}

function toolResult(data: unknown, isError = false) {
  return {
    content: [
      {
        type: "text",
        text: typeof data === "string" ? data : JSON.stringify(data),
      },
    ],
    ...(isError ? { isError: true } : {}),
  };
}

export class McpServer {
  constructor(
    private readonly store: DaemonStore,
    private readonly instances: InstanceManager,
    private readonly sessions: SessionManager,
    private readonly git: GitService,
    private readonly tracker: ProcessTracker,
    private readonly usage: UsageProbeService,
    private readonly peers: PeerManager,
  ) {}

  async handleHttpRequest(req: Request, res: Response): Promise<void> {
    const auth = this.authenticate(req);
    if (!auth.ok) {
      res.status(401).json({
        jsonrpc: "2.0",
        id: null,
        error: { code: -32001, message: "Unauthorized: valid MCP bearer token required" },
      });
      return;
    }

    const body = req.body as JsonRpcRequest | undefined;
    if (!body || typeof body !== "object" || typeof body.method !== "string") {
      res.status(400).json({
        jsonrpc: "2.0",
        id: body?.id ?? null,
        error: { code: -32600, message: "Invalid JSON-RPC request" },
      });
      return;
    }

    // Notifications require no response body
    if (body.id === undefined && body.method.startsWith("notifications/")) {
      res.status(204).end();
      return;
    }

    const id = body.id ?? null;
    try {
      const result = await this.dispatch(body.method, body.params ?? {}, auth.callerThreadId);
      res.json({ jsonrpc: "2.0", id, result });
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      res.json({
        jsonrpc: "2.0",
        id,
        error: { code: -32000, message },
      });
    }
  }

  private authenticate(req: Request): { ok: boolean; callerThreadId: string | null } {
    const header = req.headers.authorization;
    if (!header || !header.toLowerCase().startsWith("bearer ")) {
      return { ok: false, callerThreadId: null };
    }
    const token = header.slice(7).trim();
    if (!token) return { ok: false, callerThreadId: null };

    const callerThreadId = this.sessions.resolveCallerThreadId(token);
    if (callerThreadId) {
      return { ok: true, callerThreadId };
    }

    // Allow peer-to-peer daemon forwarding using the daemon's remote auth token
    if (acceptsToken(this.store, token)) {
      return { ok: true, callerThreadId: null };
    }

    return { ok: false, callerThreadId: null };
  }

  private async dispatch(
    method: string,
    params: Record<string, unknown>,
    callerThreadId: string | null,
  ): Promise<unknown> {
    if (method === "initialize") {
      return {
        protocolVersion: "2024-11-05",
        capabilities: { tools: {} },
        serverInfo: {
          name: "tavcode-mcp",
          version: APP_VERSION,
        },
      };
    }

    if (method === "ping") {
      return {};
    }

    if (method === "tools/list") {
      return {
        tools: EAGER_MCP_TOOLS.map(({ name, description, inputSchema }) => ({
          name,
          description,
          inputSchema,
        })),
      };
    }

    if (method === "tools/call") {
      const name = String(params.name ?? "");
      const args = (params.arguments as Record<string, unknown> | undefined) ?? {};
      return this.callTool(name, args, callerThreadId);
    }

    throw new Error(`Unsupported MCP method: ${method}`);
  }

  private async callTool(
    name: string,
    args: Record<string, unknown>,
    callerThreadId: string | null,
  ): Promise<unknown> {
    try {
      switch (name) {
        case "tool_search":
          return this.handleToolSearch(args);
        case "tool_call": {
          const targetName = String(args.name ?? "").trim();
          if (!targetName || targetName === "tool_call") {
            return toolResult({ error: "Valid target tool name is required" }, true);
          }
          const targetArgs = (args.arguments as Record<string, unknown> | undefined) ?? {};
          return await this.callTool(targetName, targetArgs, callerThreadId);
        }
        case "list_instances":
          return this.handleListInstances();
        case "prepare_bash":
          return toolResult(bashScript.prepareBash(args.command));
        case "thread_create":
          return await this.handleThreadCreate(args, callerThreadId);
        case "thread_list":
          return this.handleThreadList(args);
        case "thread_read":
          return await this.handleThreadRead(args);
        case "thread_search":
          return this.handleThreadSearch(args);
        case "thread_send":
          return await this.handleThreadSend(args);
        case "thread_organize":
          return this.handleThreadOrganize(args, callerThreadId);
        case "delegate_task":
          return await this.handleDelegateTask(args, callerThreadId);
        case "delegate_status":
        case "task_status":
          return this.handleTaskStatus(args);
        case "delegate_cancel":
        case "task_cancel":
          return await this.handleTaskCancel(args);
        case "register_background_process":
          return this.handleRegisterBackgroundProcess(args, callerThreadId);
        case "html_preview":
          return await this.handleHtmlPreview(args);
        case "html_render":
          return this.handleHtmlRender(args, callerThreadId);
        case "request_secret":
          return await this.handleRequestSecret(args, callerThreadId);
        case "schedule_task":
          return this.handleScheduleTask(args, callerThreadId);
        case "schedule_list":
          return this.handleScheduleList(args, callerThreadId);
        case "schedule_cancel":
          return this.handleScheduleCancel(args);
        case "mcp_server_update":
          return this.handleMcpServerUpdate(args);
        default:
          return toolResult({ error: `Unknown tool: ${name}` }, true);
      }
    } catch (err) {
      return toolResult({ error: err instanceof Error ? err.message : String(err) }, true);
    }
  }

  private handleToolSearch(args: Record<string, unknown>) {
    const q = String(args.query ?? "").trim().toLowerCase();
    const byName = new Map(DEFERRED_MCP_TOOLS.map((t) => [t.name.toLowerCase(), t]));
    const exactSingle = byName.get(q);
    if (exactSingle) {
      return toolResult({
        tools: [
          {
            name: exactSingle.name,
            description: exactSingle.description,
            inputSchema: exactSingle.inputSchema,
          },
        ],
      });
    }

    const terms = q.split(/\s+/).filter(Boolean);
    if (terms.length > 0 && terms.length <= 3 && terms.every((t) => byName.has(t))) {
      const seen = new Set<string>();
      const exactTools: Array<{ name: string; description: string; inputSchema: Record<string, unknown> }> = [];
      for (const term of terms) {
        if (seen.has(term)) continue;
        seen.add(term);
        const t = byName.get(term)!;
        exactTools.push({ name: t.name, description: t.description, inputSchema: t.inputSchema });
      }
      return toolResult({ tools: exactTools });
    }

    const matches = DEFERRED_MCP_TOOLS.filter((tool) => {
      if (!terms.length) return true;
      const hay = `${tool.name} ${tool.description} ${(tool.keywords ?? []).join(" ")}`.toLowerCase();
      return terms.some((t) => hay.includes(t));
    });

    if (matches.length === 1) {
      const t = matches[0];
      return toolResult({
        tools: [{ name: t.name, description: t.description, inputSchema: t.inputSchema }],
      });
    }

    return toolResult({
      tools: matches.map(({ name, description }) => ({ name, description })),
      ...(matches.length > 1
        ? { hint: "Call tool_search with an exact tool name to get its inputSchema." }
        : {}),
    });
  }

  private handleListInstances() {
    const usageById = new Map(this.usage.listCached().map((u) => [u.providerInstanceId, u]));
    const data = this.instances.list().map((inst) => {
      const cached = usageById.get(inst.id);
      const compactUsage = cached
        ? {
            available: cached.available,
            ...(cached.reason ? { reason: cached.reason } : {}),
            ...(cached.message ? { message: cached.message } : {}),
            windows: cached.windows.map((w) => ({
              kind: w.kind,
              label: w.label,
              usedPercent: w.usedPercent,
              ...(w.resetsAt ? { resetsAt: w.resetsAt } : {}),
            })),
            checkedAt: cached.checkedAt,
          }
        : null;
      const compactModels = (inst.models ?? []).map((m) => ({
        id: m.id,
        ...(m.label && m.label !== m.id ? { label: m.label } : {}),
        ...(m.thinkingLevels?.length ? { thinkingLevels: m.thinkingLevels } : {}),
        ...(m.defaultThinkingLevel ? { defaultThinkingLevel: m.defaultThinkingLevel } : {}),
        ...(m.favorite ? { favorite: true } : {}),
      }));
      return {
        id: inst.id,
        name: inst.name,
        displayName: inst.displayName,
        badge: inst.badge,
        driver: inst.driver,
        enabled: inst.enabled,
        configMode: inst.configMode,
        ...(inst.defaultModel ? { defaultModel: inst.defaultModel } : {}),
        models: compactModels,
        usage: compactUsage,
      };
    });
    return toolResult({ instances: data });
  }

  private handleThreadList(args: Record<string, unknown>) {
    const includeSettled = Boolean(args.includeSettled);
    const threads = this.store
      .listThreads({
        projectId: typeof args.projectId === "string" ? args.projectId : undefined,
        environmentId: typeof args.environmentId === "string" ? args.environmentId : undefined,
        status: typeof args.status === "string" ? (args.status as ThreadStatus) : undefined,
        limit: typeof args.limit === "number" ? args.limit : 50,
      })
      .filter((t) => includeSettled || !t.settled);
    return toolResult({
      threads: threads.map((t) => ({
        id: t.id,
        title: t.title,
        status: t.status,
        settled: t.settled,
        environmentId: t.environmentId,
        environmentName: t.environmentName,
        projectId: t.projectId,
        projectName: t.projectName,
        parentThreadId: t.parentThreadId,
        providerInstanceName: t.providerInstanceName,
        model: t.model,
        branch: t.branch,
        diffAdded: t.diffAdded,
        diffRemoved: t.diffRemoved,
        activeSubagents: t.activeSubagents,
        totalSubagents: t.totalSubagents,
        updatedAt: t.updatedAt,
      })),
    });
  }

  private async handleThreadRead(args: Record<string, unknown>) {
    const threadId = String(args.threadId ?? "").trim();
    if (!threadId) throw new Error("threadId is required");

    const localEnvId = this.store.getEnvironmentId();
    const requestedEnv = typeof args.environmentId === "string" ? args.environmentId.trim() : "";
    if (requestedEnv && requestedEnv !== localEnvId) {
      return await this.peers.forwardMcpToolCall(requestedEnv, "thread_read", {
        ...args,
        environmentId: undefined,
      });
    }

    const thread = this.store.getThread(threadId);
    if (!thread) {
      return toolResult({ error: `Thread "${threadId}" not found` }, true);
    }

    const rawMode = typeof args.mode === "string" ? args.mode.trim().toLowerCase() : "overview";
    const mode =
      rawMode === "status" || rawMode === "progress"
        ? "status"
        : rawMode === "range"
          ? "range"
          : "overview";
    const includeTools = Boolean(args.includeTools);
    const includeThinking = Boolean(args.includeThinking);
    const full = Boolean(args.full);
    const stats = this.store.getThreadSummaryStats(thread.id);

    if (mode === "status") {
      const latest = this.store.getLatestThreadEventByKinds(thread.id, [
        "assistant_message",
        "user_message",
        "error",
      ]);
      let lastMessage: Record<string, unknown> | null = null;
      if (latest) {
        const rawText =
          typeof latest.payload.content === "string"
            ? latest.payload.content
            : typeof latest.payload.message === "string"
              ? latest.payload.message
              : "";
        const t = truncateUnicode(rawText, STATUS_LAST_MSG_CHARS);
        lastMessage = {
          seq: latest.seq,
          kind: latest.kind,
          content: t.text,
          createdAt: latest.createdAt,
          ...(t.truncated ? { truncated: true } : {}),
        };
      }
      return toolResult({
        mode: "status",
        threadId: thread.id,
        title: thread.title,
        status: thread.status,
        updatedAt: thread.updatedAt,
        lastSeq: stats.lastSeq,
        totalEvents: stats.totalEvents,
        userMessages: stats.userMessages,
        assistantMessages: stats.assistantMessages,
        toolCalls: stats.toolCalls,
        diffAdded: thread.diffAdded,
        diffRemoved: thread.diffRemoved,
        activeSubagents: thread.activeSubagents,
        lastMessage,
      });
    }

    if (mode === "range") {
      const afterSeq =
        typeof args.afterSeq === "number" && Number.isFinite(args.afterSeq)
          ? Math.floor(args.afterSeq)
          : 0;
      const offset =
        typeof args.offset === "number" && Number.isFinite(args.offset) && args.offset > 0
          ? Math.floor(args.offset)
          : 0;
      const limit =
        typeof args.limit === "number" && Number.isFinite(args.limit)
          ? Math.max(1, Math.min(200, Math.floor(args.limit)))
          : DEFAULT_RANGE_LIMIT;
      const defaultBudget = full ? DEFAULT_FULL_RANGE_MAX_BYTES : DEFAULT_RANGE_MAX_BYTES;
      const maxBytes =
        typeof args.maxBytes === "number" && Number.isFinite(args.maxBytes)
          ? Math.max(512, Math.min(256_000, Math.floor(args.maxBytes)))
          : defaultBudget;

      const fetched = this.store.getFilteredThreadEvents(thread.id, {
        afterSeq,
        offset,
        limit: limit + 1,
        includeTools,
        includeThinking,
        includeCommands: full,
      });
      const dbHasMore = fetched.length > limit;
      const candidates = fetched.slice(0, limit);

      const outEvents: Array<Record<string, unknown>> = [];
      let usedBytes = 2; // []
      let stoppedByBytes = false;
      let anyEventTruncated = false;

      for (const ev of candidates) {
        let formatted: Record<string, unknown>;
        let evTruncated = false;
        if (full) {
          formatted = ev as unknown as Record<string, unknown>;
        } else {
          const c = compactEvent(ev, RANGE_TEXT_CHARS);
          formatted = c.event;
          evTruncated = c.truncated;
        }
        const evBytes = jsonByteLength(formatted) + (outEvents.length > 0 ? 1 : 0);
        if (outEvents.length > 0 && usedBytes + evBytes > maxBytes) {
          stoppedByBytes = true;
          break;
        }
        outEvents.push(formatted);
        usedBytes += evBytes;
        if (evTruncated) anyEventTruncated = true;
      }

      const hasMore = dbHasMore || stoppedByBytes;
      const lastReturnedSeq =
        outEvents.length > 0 ? Number(outEvents[outEvents.length - 1].seq) : afterSeq;
      const nextSeq = hasMore
        ? lastReturnedSeq
        : Math.max(lastReturnedSeq, stats.lastSeq, afterSeq);
      const truncated = stoppedByBytes || anyEventTruncated;

      return toolResult({
        mode: "range",
        threadId: thread.id,
        title: thread.title,
        totalEvents: stats.totalEvents,
        lastSeq: stats.lastSeq,
        afterSeq,
        nextSeq,
        hasMore,
        includeTools,
        includeThinking,
        full,
        ...(truncated ? { truncated: true } : {}),
        ...(stoppedByBytes ? { truncatedByBytes: true } : {}),
        events: outEvents,
      });
    }

    const includeDiff = Boolean(args.includeDiff);
    const overviewLimit =
      typeof args.limit === "number" && Number.isFinite(args.limit)
        ? Math.max(1, Math.min(50, Math.floor(args.limit)))
        : DEFAULT_OVERVIEW_LIMIT;
    const overviewMaxBytes =
      typeof args.maxBytes === "number" && Number.isFinite(args.maxBytes)
        ? Math.max(512, Math.min(256_000, Math.floor(args.maxBytes)))
        : full
          ? DEFAULT_FULL_RANGE_MAX_BYTES
          : DEFAULT_OVERVIEW_MAX_BYTES;

    const children = this.store.listChildThreads(thread.id).map((c) => ({
      id: c.id,
      title: c.title,
      status: c.status,
      providerInstanceName: c.providerInstanceName,
      model: c.model,
      updatedAt: c.updatedAt,
    }));

    let branch = thread.branch;
    let diffSummary: Record<string, unknown> = {
      added: thread.diffAdded,
      removed: thread.diffRemoved,
    };
    if (includeDiff) {
      const effectiveCwd = thread.worktreePath || thread.cwd;
      const diff = await this.git.getDiffSummary(effectiveCwd, thread.baseCommit).catch(() => null);
      const persistedDiff = resolvePersistedDiffCounts(thread, diff);
      branch = diff?.branch ?? thread.branch;
      diffSummary = {
        added: persistedDiff.diffAdded,
        removed: persistedDiff.diffRemoved,
        changedFiles: (diff?.files ?? []).map((f) => ({
          path: f.path,
          status: f.status,
          added: f.added,
          removed: f.removed,
        })),
      };
    }

    const rawRecent = this.store.getRecentFilteredThreadEvents(thread.id, {
      limit: overviewLimit,
      includeTools,
      includeThinking,
      includeCommands: full,
    });

    let anyTruncated = false;
    const formattedRecent = rawRecent.map((e) => {
      if (full) return e as unknown as Record<string, unknown>;
      const c = compactEvent(e, OVERVIEW_TEXT_CHARS);
      if (c.truncated) anyTruncated = true;
      return c.event;
    });
    const bounded = takeNewestWithinBytes(formattedRecent, overviewMaxBytes);
    if (bounded.dropped) anyTruncated = true;

    return toolResult({
      mode: "overview",
      thread: {
        id: thread.id,
        title: thread.title,
        status: thread.status,
        cwd: thread.cwd,
        worktreePath: thread.worktreePath,
        branch,
        parentThreadId: thread.parentThreadId,
        providerInstanceName: thread.providerInstanceName,
        providerDriver: thread.providerDriver,
        model: thread.model,
        thinkingLevel: thread.thinkingLevel,
        runtimeMode: thread.runtimeMode,
      },
      diffSummary,
      stats,
      subagents: children,
      ...(anyTruncated ? { truncated: true } : {}),
      recentEvents: bounded.items,
    });
  }

  private handleThreadSearch(args: Record<string, unknown>) {
    const threadId = String(args.threadId ?? "").trim();
    const query = String(args.query ?? "").trim();
    if (!threadId || !query) throw new Error("threadId and query are required");
    const matches = this.store.searchThreadEvents(
      threadId,
      query,
      typeof args.limit === "number" ? args.limit : 25,
    );
    return toolResult({ threadId, query, count: matches.length, matches });
  }

  private async handleThreadSend(args: Record<string, unknown>) {
    const threadId = String(args.threadId ?? "").trim();
    const message = String(args.message ?? "");
    if (!threadId || !message.trim()) throw new Error("threadId and message are required");
    const mode = args.mode === "steer" ? "steer" : "queue";
    const res = await this.sessions.sendMessage(threadId, { content: message, mode });
    return toolResult({ ok: true, threadId: res.thread.id, status: res.thread.status, queued: res.queued });
  }

  private async handleThreadCreate(args: Record<string, unknown>, callerThreadId: string | null) {
    const localEnvId = this.store.getEnvironmentId();
    const requestedEnv = typeof args.environment === "string" ? args.environment.trim() : "";
    if (requestedEnv && requestedEnv !== localEnvId) {
      return await this.peers.forwardMcpToolCall(requestedEnv, "thread_create", {
        ...args,
        environment: undefined,
      });
    }

    const callerThread = callerThreadId ? this.store.getThread(callerThreadId) : null;
    const requestedInstance = typeof args.instance === "string" ? args.instance.trim() : "";
    const instance = requestedInstance
      ? this.instances.get(requestedInstance)
      : (callerThread ? this.instances.get(callerThread.providerInstanceId) : null) ??
        this.instances.list().find((i) => i.enabled) ??
        this.instances.list()[0];
    if (!instance) {
      throw new Error(
        requestedInstance
          ? `Provider instance "${requestedInstance}" not found`
          : "No provider instance available",
      );
    }

    const prompt = typeof args.prompt === "string" ? args.prompt.trim() : "";
    const cwd =
      typeof args.cwd === "string" && args.cwd.trim()
        ? args.cwd.trim()
        : callerThread?.cwd || process.cwd();

    const created = await this.sessions.createThread({
      parentThreadId: null,
      projectId: callerThread?.projectId ?? null,
      title:
        typeof args.title === "string" && args.title.trim()
          ? args.title.trim()
          : prompt
            ? prompt.slice(0, 64)
            : "新對話",
      cwd,
      isolation: args.isolation === "worktree" ? "worktree" : "shared",
      providerInstanceId: instance.id,
      model: typeof args.model === "string" ? args.model : undefined,
      thinkingLevel:
        typeof args.thinkingLevel === "string"
          ? (args.thinkingLevel as ThinkingLevel)
          : undefined,
      runtimeMode:
        typeof args.runtimeMode === "string"
          ? (args.runtimeMode as RuntimeMode)
          : undefined,
      initialPrompt: prompt || undefined,
    });

    return toolResult({
      ok: true,
      threadId: created.id,
      parentThreadId: created.parentThreadId,
      title: created.title,
      providerInstanceName: created.providerInstanceName,
      model: created.model,
      cwd: created.cwd,
      worktreePath: created.worktreePath,
      branch: created.branch,
      status: created.status,
    });
  }

  private async handleDelegateTask(args: Record<string, unknown>, callerThreadId: string | null) {
    const localEnvId = this.store.getEnvironmentId();
    const requestedEnv = typeof args.environment === "string" ? args.environment.trim() : "";
    if (requestedEnv && requestedEnv !== localEnvId) {
      return await this.peers.forwardMcpToolCall(requestedEnv, "delegate_task", {
        ...args,
        environment: undefined,
      });
    }

    const instanceRef = String(args.instance ?? "").trim();
    const task = String(args.task ?? "").trim();
    if (!instanceRef || !task) throw new Error("instance and task are required");

    const instance = this.instances.get(instanceRef);
    if (!instance) {
      throw new Error(`Provider instance "${instanceRef}" not found`);
    }

    const callerThread = callerThreadId ? this.store.getThread(callerThreadId) : null;
    const cwd =
      typeof args.cwd === "string" && args.cwd.trim()
        ? args.cwd.trim()
        : callerThread?.worktreePath || callerThread?.cwd || process.cwd();

    const child = await this.sessions.createThread({
      parentThreadId: callerThreadId,
      projectId: callerThread?.projectId ?? null,
      title:
        typeof args.title === "string" && args.title.trim()
          ? args.title.trim()
          : task.slice(0, 64),
      cwd,
      isolation: args.isolation === "worktree" ? "worktree" : "shared",
      providerInstanceId: instance.id,
      model: typeof args.model === "string" ? args.model : undefined,
      thinkingLevel:
        typeof args.thinkingLevel === "string"
          ? (args.thinkingLevel as ThinkingLevel)
          : undefined,
      runtimeMode:
        typeof args.runtimeMode === "string"
          ? (args.runtimeMode as RuntimeMode)
          : undefined,
      initialPrompt: task,
    });

    return toolResult({
      ok: true,
      childThreadId: child.id,
      parentThreadId: child.parentThreadId,
      providerInstanceName: child.providerInstanceName,
      model: child.model,
      cwd: child.cwd,
      worktreePath: child.worktreePath,
      branch: child.branch,
      status: child.status,
    });
  }

  private handleTaskStatus(args: Record<string, unknown>) {
    const threadId = String(args.threadId ?? "").trim();
    if (!threadId) throw new Error("threadId is required");
    const thread = this.store.getThread(threadId);
    if (!thread) return toolResult({ error: `Thread "${threadId}" not found` }, true);

    const includeProcess = Boolean(args.includeProcess);
    const includeTools = Boolean(args.includeTools);
    const stats = this.store.getThreadSummaryStats(threadId);
    const lastAssistant = this.store.getLatestThreadEventByKinds(threadId, ["assistant_message"]);

    const base: Record<string, unknown> = {
      threadId: thread.id,
      title: thread.title,
      status: thread.status,
      providerInstanceName: thread.providerInstanceName,
      model: thread.model,
      diffAdded: thread.diffAdded,
      diffRemoved: thread.diffRemoved,
      lastSeq: stats.lastSeq,
      toolCalls: stats.toolCalls,
      lastMessage: lastAssistant ? (lastAssistant.payload.content ?? null) : null,
      updatedAt: thread.updatedAt,
    };

    if (includeProcess || includeTools) {
      const recent = this.store.getRecentFilteredThreadEvents(threadId, {
        limit: DEFAULT_DELEGATE_PROCESS_LIMIT,
        includeTools,
        includeThinking: includeTools,
        includeCommands: false,
      });
      const lastAssistantContent =
        lastAssistant && typeof lastAssistant.payload.content === "string"
          ? lastAssistant.payload.content
          : "";
      let processTruncated = false;
      const formatted = recent.map((e) => {
        if (lastAssistant && e.seq === lastAssistant.seq && lastAssistantContent.length > 120) {
          return {
            seq: e.seq,
            kind: e.kind,
            payload: { sameAsLastMessage: true },
            createdAt: e.createdAt,
          };
        }
        const c = compactEvent(e, DELEGATE_TEXT_CHARS);
        if (c.truncated) processTruncated = true;
        return c.event;
      });
      const bounded = takeNewestWithinBytes(formatted, DEFAULT_DELEGATE_PROCESS_MAX_BYTES);
      if (bounded.dropped) processTruncated = true;
      base.process = bounded.items;
      if (processTruncated) base.processTruncated = true;
    }

    return toolResult(base);
  }

  private async handleTaskCancel(args: Record<string, unknown>) {
    const threadId = String(args.threadId ?? "").trim();
    if (!threadId) throw new Error("threadId is required");
    const thread = await this.sessions.stopSession(threadId);
    if (!thread) return toolResult({ error: `Thread "${threadId}" not found` }, true);
    return toolResult({ ok: true, threadId: thread.id, status: thread.status });
  }

  private handleRegisterBackgroundProcess(
    args: Record<string, unknown>,
    callerThreadId: string | null,
  ) {
    const pid = Number(args.pid);
    const label = String(args.label ?? "").trim();
    if (!Number.isInteger(pid) || pid <= 0 || !label) {
      throw new Error("Valid integer pid and non-empty label are required");
    }
    const callerThread = callerThreadId ? this.store.getThread(callerThreadId) : null;
    const proc = this.tracker.registerDetached({
      pid,
      label,
      port: typeof args.port === "number" ? args.port : undefined,
      cwd: typeof args.cwd === "string" ? args.cwd : callerThread?.cwd ?? null,
      threadId: callerThreadId,
      threadTitle: callerThread?.title ?? null,
    });
    return toolResult({ ok: true, process: proc });
  }

  private async handleHtmlPreview(args: Record<string, unknown>) {
    const result = await previewHtml({
      path: typeof args.path === "string" ? args.path : undefined,
      html: typeof args.html === "string" ? args.html : undefined,
      width: typeof args.width === "number" ? args.width : undefined,
      appearance: args.appearance === "dark" ? "dark" : "light",
    });
    const content: Array<Record<string, unknown>> = [
      {
        type: "text",
        text: JSON.stringify({
          ok: true,
          contentHeight: result.contentHeight,
          width: result.width,
          console: result.console,
          ...(result.note ? { note: result.note } : {}),
        }),
      },
    ];
    if (result.pngBase64) {
      content.push({
        type: "image",
        data: result.pngBase64,
        mimeType: "image/png",
      });
    }
    return { content };
  }

  private handleHtmlRender(args: Record<string, unknown>, callerThreadId: string | null) {
    const title = String(args.title ?? "").trim();
    const height = Math.max(80, Math.min(2000, Math.round(Number(args.height ?? 420))));
    if (!title) throw new Error("title is required");
    const html = loadAndPrepareHtml({
      path: typeof args.path === "string" ? args.path : undefined,
      html: typeof args.html === "string" ? args.html : undefined,
    });
    if (!callerThreadId) {
      throw new Error("html_render must be called from an active thread session");
    }
    const event = this.sessions.emitCustomEvent(callerThreadId, "html_render", {
      title,
      height,
      html,
    });
    return toolResult({ ok: true, eventId: event.id, threadId: callerThreadId, title, height });
  }

  private handleThreadOrganize(args: Record<string, unknown>, callerThreadId: string | null) {
    const action = String(args.action ?? "").trim();
    const threadId =
      typeof args.threadId === "string" && args.threadId.trim()
        ? args.threadId.trim()
        : callerThreadId;
    if (!threadId) throw new Error("threadId is required");

    const updated = this.sessions.organizeThread(threadId, {
      action: action as "settle" | "unsettle" | "rename",
      title: typeof args.title === "string" ? args.title : undefined,
    });
    if (!updated) return toolResult({ error: `Thread "${threadId}" not found` }, true);
    return toolResult({
      ok: true,
      threadId: updated.id,
      title: updated.title,
      settled: updated.settled,
    });
  }

  private async handleRequestSecret(args: Record<string, unknown>, callerThreadId: string | null) {
    if (!callerThreadId) {
      throw new Error("request_secret must be called from an active thread session");
    }
    const label = String(args.label ?? "").trim();
    if (!label) throw new Error("label is required");
    const reason = typeof args.reason === "string" ? args.reason.trim() : undefined;
    const delivery = args.delivery === "file" ? "file" : "value";
    const timeoutMs = Math.max(15, Math.min(900, Number(args.timeoutSeconds ?? 300))) * 1000;
    const res = await this.sessions.requestSecret(callerThreadId, {
      label,
      reason,
      delivery,
      timeoutMs,
    });
    return toolResult(res);
  }

  private handleScheduleTask(args: Record<string, unknown>, callerThreadId: string | null) {
    const threadId =
      typeof args.threadId === "string" && args.threadId.trim()
        ? args.threadId.trim()
        : callerThreadId;
    if (!threadId) throw new Error("threadId is required");
    const prompt = String(args.prompt ?? "").trim();
    if (!prompt) throw new Error("prompt is required");

    const delaySeconds =
      typeof args.delaySeconds === "number" && Number.isFinite(args.delaySeconds)
        ? args.delaySeconds
        : undefined;
    const cron = typeof args.cron === "string" && args.cron.trim() ? args.cron.trim() : undefined;
    if (delaySeconds !== undefined && cron) {
      throw new Error("Specify either delaySeconds or cron, not both");
    }
    if (delaySeconds === undefined && !cron) {
      throw new Error("Either delaySeconds or cron is required");
    }

    let runAt: string;
    if (cron) {
      const next = computeNextCronRun(cron);
      if (!next) throw new Error(`Invalid 5-field cron expression: ${cron}`);
      runAt = next.toISOString();
    } else {
      const clamped = Math.max(5, Math.min(30 * 86400, delaySeconds!));
      runAt = new Date(Date.now() + clamped * 1000).toISOString();
    }

    const maxRuns =
      typeof args.maxRuns === "number" && Number.isInteger(args.maxRuns) && args.maxRuns > 0
        ? args.maxRuns
        : cron
          ? null
          : 1;

    const task = this.store.createScheduledTask({
      threadId,
      prompt,
      runAt,
      cron: cron ?? null,
      maxRuns,
    });
    return toolResult({ ok: true, task });
  }

  private handleScheduleList(args: Record<string, unknown>, callerThreadId: string | null) {
    const threadId =
      typeof args.threadId === "string" && args.threadId.trim()
        ? args.threadId.trim()
        : callerThreadId ?? undefined;
    const tasks = this.store.listScheduledTasks(threadId, !args.includeInactive);
    return toolResult({ tasks });
  }

  private handleScheduleCancel(args: Record<string, unknown>) {
    const taskId = String(args.taskId ?? "").trim();
    if (!taskId) throw new Error("taskId is required");
    const ok = this.store.cancelScheduledTask(taskId);
    return toolResult({ ok, taskId });
  }

  private handleMcpServerUpdate(args: Record<string, unknown>) {
    const action = String(args.action ?? "").trim();
    if (action === "list") {
      return toolResult({ servers: this.store.getCustomMcpServers() });
    }
    const name = String(args.name ?? "").trim();
    if (!name) throw new Error("name is required");
    if (action === "remove") {
      const servers = this.store.removeCustomMcpServer(name);
      return toolResult({ ok: true, removed: name, servers });
    }
    if (action === "upsert") {
      const type = args.type === "sse" || args.type === "stdio" ? args.type : "http";
      const cfg: CustomMcpServerConfig = {
        name,
        type,
        url: typeof args.url === "string" ? args.url.trim() : undefined,
        headers: Array.isArray(args.headers) ? (args.headers as Array<{ name: string; value: string }>) : undefined,
        command: typeof args.command === "string" ? args.command.trim() : undefined,
        args: Array.isArray(args.args) ? args.args.map(String) : undefined,
        env: Array.isArray(args.env) ? (args.env as Array<{ name: string; value: string }>) : undefined,
        enabled: args.enabled !== false,
      };
      if ((type === "http" || type === "sse") && !cfg.url) {
        throw new Error("url is required for http/sse MCP server");
      }
      if (type === "stdio" && !cfg.command) {
        throw new Error("command is required for stdio MCP server");
      }
      const servers = this.store.upsertCustomMcpServer(cfg);
      return toolResult({ ok: true, server: cfg, servers });
    }
    throw new Error(`Unsupported action: ${action}`);
  }
}
