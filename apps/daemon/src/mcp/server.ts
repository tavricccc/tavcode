import type { Request, Response } from "express";
import type { RuntimeMode, ThinkingLevel, ThreadStatus } from "@tavcode/shared";
import type { SessionManager } from "../acp/sessionManager.js";
import type { DaemonStore } from "../db/store.js";
import type { GitService } from "../git/service.js";
import type { InstanceManager } from "../instances/manager.js";
import type { PeerManager } from "../peers/manager.js";
import type { ProcessTracker } from "../processes/tracker.js";
import type { UsageProbeService } from "../usage/probes.js";
import { loadAndPrepareHtml, previewHtml } from "./htmlPreview.js";

interface JsonRpcRequest {
  jsonrpc?: string;
  id?: number | string | null;
  method?: string;
  params?: Record<string, unknown>;
}

const MCP_TOOLS = [
  {
    name: "list_instances",
    description:
      "List configured provider instances with name, driver, enabled state, models, and latest cached usage limits.",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
  },
  {
    name: "thread_list",
    description: "List threads filtered by project, environment, or status.",
    inputSchema: {
      type: "object",
      properties: {
        projectId: { type: "string" },
        environmentId: { type: "string" },
        status: {
          type: "string",
          enum: ["idle", "running", "waiting_subagent", "needs_approval", "error", "stopped"],
        },
        limit: { type: "number" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_read",
    description:
      "Read a thread by ID (e.g. thr_xxxxxxxx). Supports mode 'overview' (title, cwd, branch, changed files, subagent lineage, last turns) or 'range' (paginated events). Forwards automatically to a peer daemon when environmentId is remote.",
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: {
        threadId: { type: "string" },
        environmentId: { type: "string" },
        mode: { type: "string", enum: ["overview", "range"] },
        afterSeq: { type: "number" },
        offset: { type: "number" },
        limit: { type: "number" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "thread_search",
    description: "Keyword search inside a thread's persisted event history.",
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
    description: "Send a prompt message to another thread or wake a finished subagent thread.",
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
    name: "delegate_task",
    description:
      "Spawn a child subagent thread on any named provider instance, model, thinking level, and isolation mode ('shared' or 'worktree'). Notifies the caller parent thread when done.",
    inputSchema: {
      type: "object",
      required: ["instance", "task"],
      properties: {
        instance: { type: "string", description: "Provider instance id or unique name slug." },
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
        environment: { type: "string", description: "Optional remote peer environmentId or name." },
      },
      additionalProperties: false,
    },
  },
  {
    name: "task_status",
    description: "Check the status, latest output, and diff stats of a delegated child thread.",
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: {
        threadId: { type: "string" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "task_cancel",
    description: "Stop and cancel a delegated child thread and its process tree.",
    inputSchema: {
      type: "object",
      required: ["threadId"],
      properties: {
        threadId: { type: "string" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "register_background_process",
    description:
      "Register an intentionally detached long-running background process (such as a dev server) so it is attributed and visible in the Processes panel.",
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
  {
    name: "html_preview",
    description:
      "Check self-contained HTML before calling html_render. Returns PNG screenshot, contentHeight, and console output. Inline <style> and <script>; local absolute image paths are automatically inlined as data URIs. Avoid vh/vb/vmax units; let content determine height.",
    inputSchema: {
      type: "object",
      properties: {
        path: { type: "string", description: "Absolute path to a full HTML document." },
        html: { type: "string", description: "Self-contained HTML document." },
        width: { type: "number", description: "CSS pixels, 240 to 1600. Default 728." },
        appearance: { type: "string", enum: ["light", "dark"] },
      },
      additionalProperties: false,
    },
  },
  {
    name: "html_render",
    description:
      "Show a finished HTML page (chart, diagram, mockup) inline in the current thread conversation. Frame fits content height and inherits live theme CSS variables (--background, --foreground, --muted, --card, --border, --primary, --accent, --destructive, --warning, --success, --chart-1..--chart-6, --radius, --font-sans, --font-mono).",
    inputSchema: {
      type: "object",
      required: ["title", "height"],
      properties: {
        path: { type: "string", description: "Absolute path to a full HTML document." },
        html: { type: "string", description: "Self-contained HTML document." },
        title: { type: "string", description: "Short title for the rendered preview." },
        height: { type: "number", description: "Initial frame height in CSS pixels, 80 to 2000." },
      },
      additionalProperties: false,
    },
  },
];

function toolResult(data: unknown, isError = false) {
  return {
    content: [
      {
        type: "text",
        text: typeof data === "string" ? data : JSON.stringify(data, null, 2),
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
    const remoteToken = this.store.getRemoteAuthToken();
    if (remoteToken && token === remoteToken) {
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
          version: "0.1.0",
        },
      };
    }

    if (method === "ping") {
      return {};
    }

    if (method === "tools/list") {
      return { tools: MCP_TOOLS };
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
        case "list_instances":
          return this.handleListInstances();
        case "thread_list":
          return this.handleThreadList(args);
        case "thread_read":
          return await this.handleThreadRead(args);
        case "thread_search":
          return this.handleThreadSearch(args);
        case "thread_send":
          return await this.handleThreadSend(args);
        case "delegate_task":
          return await this.handleDelegateTask(args, callerThreadId);
        case "task_status":
          return this.handleTaskStatus(args);
        case "task_cancel":
          return await this.handleTaskCancel(args);
        case "register_background_process":
          return this.handleRegisterBackgroundProcess(args, callerThreadId);
        case "html_preview":
          return await this.handleHtmlPreview(args);
        case "html_render":
          return this.handleHtmlRender(args, callerThreadId);
        default:
          return toolResult({ error: `Unknown tool: ${name}` }, true);
      }
    } catch (err) {
      return toolResult({ error: err instanceof Error ? err.message : String(err) }, true);
    }
  }

  private handleListInstances() {
    const usageById = new Map(this.usage.listCached().map((u) => [u.providerInstanceId, u]));
    const data = this.instances.list().map((inst) => ({
      id: inst.id,
      name: inst.name,
      displayName: inst.displayName,
      badge: inst.badge,
      driver: inst.driver,
      enabled: inst.enabled,
      configMode: inst.configMode,
      defaultModel: inst.defaultModel,
      models: inst.models ?? [],
      usage: usageById.get(inst.id) ?? null,
    }));
    return toolResult({ instances: data });
  }

  private handleThreadList(args: Record<string, unknown>) {
    const threads = this.store.listThreads({
      projectId: typeof args.projectId === "string" ? args.projectId : undefined,
      environmentId: typeof args.environmentId === "string" ? args.environmentId : undefined,
      status: typeof args.status === "string" ? (args.status as ThreadStatus) : undefined,
      limit: typeof args.limit === "number" ? args.limit : 50,
    });
    return toolResult({
      threads: threads.map((t) => ({
        id: t.id,
        title: t.title,
        status: t.status,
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

    const mode = args.mode === "range" ? "range" : "overview";
    const stats = this.store.getThreadSummaryStats(thread.id);
    const children = this.store.listChildThreads(thread.id).map((c) => ({
      id: c.id,
      title: c.title,
      status: c.status,
      providerInstanceName: c.providerInstanceName,
      model: c.model,
      updatedAt: c.updatedAt,
    }));

    if (mode === "range") {
      const events = this.store.getThreadEvents(thread.id, {
        afterSeq: typeof args.afterSeq === "number" ? args.afterSeq : 0,
        offset: typeof args.offset === "number" ? args.offset : 0,
        limit: typeof args.limit === "number" ? Math.min(200, args.limit) : 50,
      });
      return toolResult({
        mode: "range",
        threadId: thread.id,
        title: thread.title,
        totalEvents: stats.totalEvents,
        events,
      });
    }

    const effectiveCwd = thread.worktreePath || thread.cwd;
    const diff = await this.git.getDiffSummary(effectiveCwd).catch(() => ({
      branch: thread.branch,
      added: thread.diffAdded,
      removed: thread.diffRemoved,
      files: [],
    }));
    const recentEvents = this.store.getRecentThreadEvents(thread.id, 12).map((e) => ({
      seq: e.seq,
      kind: e.kind,
      payload:
        e.kind === "assistant_message" || e.kind === "user_message"
          ? {
              content:
                typeof e.payload.content === "string"
                  ? e.payload.content.slice(0, 800)
                  : e.payload.content,
            }
          : e.payload,
      createdAt: e.createdAt,
    }));

    return toolResult({
      mode: "overview",
      thread: {
        id: thread.id,
        title: thread.title,
        status: thread.status,
        cwd: thread.cwd,
        worktreePath: thread.worktreePath,
        branch: diff.branch ?? thread.branch,
        parentThreadId: thread.parentThreadId,
        providerInstanceName: thread.providerInstanceName,
        providerDriver: thread.providerDriver,
        model: thread.model,
        thinkingLevel: thread.thinkingLevel,
        runtimeMode: thread.runtimeMode,
      },
      diffSummary: {
        added: diff.added,
        removed: diff.removed,
        changedFiles: diff.files.map((f) => ({
          path: f.path,
          status: f.status,
          added: f.added,
          removed: f.removed,
        })),
      },
      stats,
      subagents: children,
      recentEvents,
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
    const recent = this.store.getRecentThreadEvents(threadId, 10);
    const lastAssistant = [...recent].reverse().find((e) => e.kind === "assistant_message");
    return toolResult({
      threadId: thread.id,
      title: thread.title,
      status: thread.status,
      providerInstanceName: thread.providerInstanceName,
      model: thread.model,
      diffAdded: thread.diffAdded,
      diffRemoved: thread.diffRemoved,
      lastMessage: lastAssistant ? lastAssistant.payload.content : null,
      updatedAt: thread.updatedAt,
    });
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
        text: JSON.stringify(
          {
            ok: true,
            contentHeight: result.contentHeight,
            width: result.width,
            console: result.console,
            ...(result.note ? { note: result.note } : {}),
          },
          null,
          2,
        ),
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
}
