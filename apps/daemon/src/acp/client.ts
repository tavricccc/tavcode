import type { ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import readline from "node:readline";
import { APP_VERSION } from "@tavcode/shared";
import { killProcessTree, spawnCmdAware } from "../util/exec.js";

export interface AcpMcpServerStdio {
  name: string;
  command: string;
  args: string[];
  env: Array<{ name: string; value: string }>;
}

export interface AcpMcpServerHttp {
  type: "http" | "sse";
  name: string;
  url: string;
  headers: Array<{ name: string; value: string }>;
}

export type AcpMcpServerConfig = AcpMcpServerStdio | AcpMcpServerHttp;

export interface AcpAgentCapabilities {
  loadSession?: boolean;
  promptCapabilities?: {
    image?: boolean;
    audio?: boolean;
    embeddedContext?: boolean;
  };
  mcpCapabilities?: {
    http?: boolean;
    sse?: boolean;
  };
  sessionCapabilities?: {
    close?: Record<string, unknown> | boolean;
  };
}

export class AcpRpcError extends Error {
  readonly code: number;
  readonly data?: unknown;

  constructor(code: number, message: string, data?: unknown) {
    const extra =
      typeof data === "string"
        ? data.trim()
        : data && typeof data === "object"
          ? extractErrorDataSummary(data as Record<string, unknown>)
          : "";
    super([message || `ACP error (${code})`, extra].filter(Boolean).join(" · "));
    this.name = "AcpRpcError";
    this.code = code;
    this.data = data;
  }
}

function extractErrorDataSummary(data: Record<string, unknown>): string {
  for (const key of ["details", "message", "detail", "reason", "error"]) {
    const val = data[key];
    if (typeof val === "string" && val.trim()) return val.trim();
    if (val && typeof val === "object") {
      const nested = (val as Record<string, unknown>).message;
      if (typeof nested === "string" && nested.trim()) return nested.trim();
    }
  }
  return "";
}

export interface AcpPermissionRequest {
  requestId: string;
  rpcId: number | string;
  params: Record<string, unknown>;
}

export interface AcpClientOptions {
  command: string;
  args?: string[];
  cwd: string;
  env?: NodeJS.ProcessEnv;
  sessionMeta?: Record<string, unknown>;
  requestTimeoutMs?: number;
}

interface PendingRpc {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer?: NodeJS.Timeout;
}

/**
 * Pure ACP (Agent Client Protocol) JSON-RPC 2.0 client over stdio.
 * Emits:
 *  - "update": (params: Record<string, unknown>)
 *  - "permission_request": (req: AcpPermissionRequest)
 *  - "stderr": (text: string)
 *  - "exit": (code: number | null, signal: NodeJS.Signals | null)
 *  - "error": (err: Error)
 */
export class AcpClient extends EventEmitter {
  private child: ChildProcess | null = null;
  private rl: readline.Interface | null = null;
  private nextId = 1;
  private readonly pending = new Map<number | string, PendingRpc>();
  private readonly requestTimeoutMs: number;
  private disposed = false;

  constructor(private readonly options: AcpClientOptions) {
    super();
    this.requestTimeoutMs = options.requestTimeoutMs ?? 120_000;
  }

  get pid(): number | null {
    return this.child?.pid ?? null;
  }

  get isRunning(): boolean {
    return Boolean(this.child?.stdin?.writable && !this.disposed &&
      this.child.exitCode === null && this.child.signalCode === null);
  }

  start(): void {
    if (this.child) return;
    const child = spawnCmdAware(this.options.command, this.options.args ?? [], {
      cwd: this.options.cwd,
      env: this.options.env ?? process.env,
      stdio: ["pipe", "pipe", "pipe"],
      windowsHide: true,
    });
    this.child = child;
    // Stdio can fail asynchronously even when write() succeeded.
    const pipeError = (error: Error) => {
      this.rejectAllPending(error);
      if (!this.disposed) void this.dispose();
    };
    child.stdin?.on("error", pipeError);
    child.stderr?.on("error", pipeError);

    if (child.stdout) {
      this.rl = readline.createInterface({ input: child.stdout, crlfDelay: Infinity });
      this.rl.on("error", pipeError);
      this.rl.on("line", (line) => this.handleLine(line));
    }
    if (child.stderr) {
      child.stderr.setEncoding("utf8");
      child.stderr.on("data", (chunk: string) => {
        this.emit("stderr", chunk);
      });
    }
    child.on("error", (err) => {
      this.rejectAllPending(err);
    });
    child.on("close", (code, signal) => {
      this.rejectAllPending(new Error(`ACP process exited (code=${code}, signal=${signal})`));
      this.emit("exit", code, signal);
    });
  }

  async initialize(): Promise<Record<string, unknown>> {
    const res = await this.request("initialize", {
      protocolVersion: 1,
      clientCapabilities: {
        fs: { readTextFile: false, writeTextFile: false },
        terminal: false,
        ...(this.listenerCount("form_request") ? { elicitation: { form: {} } } : {}),
      },
      clientInfo: {
        name: "tavcode-daemon",
        version: APP_VERSION,
      },
    });
    return (res as Record<string, unknown>) ?? {};
  }

  async sessionNew(params: {
    cwd: string;
    mcpServers?: AcpMcpServerConfig[];
  }): Promise<{ sessionId: string; raw: Record<string, unknown> }> {
    const raw = (await this.request("session/new", {
      cwd: params.cwd,
      mcpServers: params.mcpServers ?? [],
      _meta: this.options.sessionMeta,
    })) as Record<string, unknown>;
    const sessionId = typeof raw?.sessionId === "string" ? raw.sessionId : "";
    if (!sessionId) {
      throw new Error("ACP session/new did not return a sessionId");
    }
    return { sessionId, raw };
  }

  async sessionLoad(params: {
    sessionId: string;
    cwd: string;
    mcpServers?: AcpMcpServerConfig[];
  }): Promise<Record<string, unknown>> {
    const res = await this.request("session/load", {
      sessionId: params.sessionId,
      cwd: params.cwd,
      mcpServers: params.mcpServers ?? [],
      _meta: this.options.sessionMeta,
    });
    return (res as Record<string, unknown>) ?? {};
  }

  async sessionSetModel(sessionId: string, modelId: string): Promise<void> {
    await this.request("session/set_model", { sessionId, modelId }, 15_000);
  }

  async sessionPrompt(params: {
    sessionId: string;
    prompt: Array<Record<string, unknown>>;
    timeoutMs?: number;
  }): Promise<Record<string, unknown>> {
    const res = await this.request(
      "session/prompt",
      {
        sessionId: params.sessionId,
        prompt: params.prompt,
      },
      params.timeoutMs ?? 0,
    );
    return (res as Record<string, unknown>) ?? {};
  }

  sessionCancel(sessionId: string): void {
    this.notify("session/cancel", { sessionId });
  }

  async sessionClose(sessionId: string): Promise<void> {
    await this.request("session/close", { sessionId }, 5_000);
  }

  respondForm(
    id: number | string,
    result: { action: "accept" | "decline" | "cancel"; content?: Record<string, string | number | boolean> },
  ) {
    this.writeJson({ jsonrpc: "2.0", id, result });
  }

  respondPermission(rpcId: number | string, outcome: Record<string, unknown>): void {
    if (!this.isRunning) return;
    this.writeJson({
      jsonrpc: "2.0",
      id: rpcId,
      result: { outcome },
    });
  }

  async dispose(): Promise<void> {
    if (this.disposed) return;
    this.disposed = true;
    this.rejectAllPending(new Error("ACP client disposed"));
    if (this.rl) {
      this.rl.close();
      this.rl = null;
    }
    if (this.child?.pid && this.child.exitCode === null && this.child.signalCode === null) {
      const pid = this.child.pid;
      try {
        this.child.stdin?.end();
      } catch {
        // ignore
      }
      await killProcessTree(pid);
    }
    this.child = null;
  }

  request(
    method: string,
    params: Record<string, unknown>,
    timeoutMs = this.requestTimeoutMs,
  ): Promise<unknown> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer =
        timeoutMs > 0
          ? setTimeout(() => {
              this.pending.delete(id);
              reject(new Error(`ACP request timeout: ${method} (${timeoutMs}ms)`));
            }, timeoutMs)
          : undefined;
      timer?.unref();
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.writeJson({ jsonrpc: "2.0", id, method, params });
      } catch (err) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  }

  notify(method: string, params: Record<string, unknown>): void {
    try {
      this.writeJson({ jsonrpc: "2.0", method, params });
    } catch {
      // ignore closed pipe
    }
  }

  private writeJson(payload: unknown): void {
    const stdin = this.child?.stdin;
    if (this.disposed || !stdin || stdin.destroyed || !stdin.writable) {
      throw new Error("ACP stdin is not writable");
    }
    stdin.write(`${JSON.stringify(payload)}\n`, "utf8");
  }

  private handleLine(line: string): void {
    const trimmed = line.trim();
    if (!trimmed) return;
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(trimmed) as Record<string, unknown>;
    } catch {
      // Non-JSON diagnostic line printed to stdout
      this.emit("stderr", `${trimmed}\n`);
      return;
    }

    if (!msg || typeof msg !== "object" || Array.isArray(msg) || this.disposed) return;
    const hasIdProp = Object.hasOwn(msg, "id") && msg.id !== undefined;
    const hasValidId = hasIdProp && msg.id !== null;
    const hasMethod = typeof msg.method === "string";

    // ACP rejects JSON-RPC requests with id: null (-32600 Invalid Request).
    if (hasIdProp && msg.id === null && hasMethod) {
      if (this.isRunning) {
        this.writeJson({
          jsonrpc: "2.0",
          id: null,
          error: { code: -32600, message: "Invalid Request: id must not be null" },
        });
      }
      return;
    }

    // Server -> Client response
    if (hasValidId && !hasMethod) {
      const id = msg.id as number | string;
      const pending = this.pending.get(id);
      if (!pending) return;
      this.pending.delete(id);
      clearTimeout(pending.timer);
      if (msg.error && typeof msg.error === "object") {
        const errObj = msg.error as { message?: string; code?: number; data?: unknown };
        const code = typeof errObj.code === "number" ? errObj.code : -1;
        pending.reject(new AcpRpcError(code, errObj.message || `ACP error (${code})`, errObj.data));
      } else {
        pending.resolve(msg.result);
      }
      return;
    }

    // Server -> Client notification
    if (!hasIdProp && hasMethod) {
      if (msg.method === "$/cancel_request") {
        this.emit("form_cancel", (msg.params as { requestId?: unknown })?.requestId);
      }
      if (msg.method === "session/update") {
        this.emit("update", (msg.params as Record<string, unknown>) ?? {});
      }
      return;
    }

    // Server -> Client request
    if (hasValidId && hasMethod) {
      const rpcId = msg.id as number | string;
      const params = (msg.params as Record<string, unknown>) ?? {};
      if (msg.method === "elicitation/create") {
        if (!this.emit("form_request", rpcId, params)) this.respondForm(rpcId, { action: "cancel" });
      } else if (msg.method === "session/request_permission") {
        const requestId = `perm_${rpcId}_${Date.now().toString(36)}`;
        if (!this.emit("permission_request", { requestId, rpcId, params } satisfies AcpPermissionRequest)) {
          this.respondPermission(rpcId, { outcome: "cancelled" });
        }
      } else if (this.isRunning) {
        this.writeJson({
          jsonrpc: "2.0",
          id: rpcId,
          error: { code: -32601, message: `Method not implemented by tavcode client: ${msg.method}` },
        });
      }
    }
  }

  private rejectAllPending(err: Error): void {
    for (const [, p] of this.pending.entries()) {
      clearTimeout(p.timer);
      p.reject(err);
    }
    this.pending.clear();
  }
}
