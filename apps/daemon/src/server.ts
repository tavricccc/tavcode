import { gzip } from "node:zlib";
import { WebNotifications, validSubscription } from "./webNotifications.js";
import { inspectThreadEntry, resolveThreadTarget } from "./messageFile.js";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { pipeline } from "node:stream";
import { fileURLToPath } from "node:url";
import cors from "cors";
import express, { type Request, type Response } from "express";
import { WebSocket, WebSocketServer } from "ws";
import {
  DEFAULT_DAEMON_PORT,
  type ApprovalDecisionInput,
  type BootstrapSnapshot,
  type CreateInstanceInput,
  type CreateThreadInput,
  type DriverKind,
  type MaintenanceCleanupResult,
  type MaintenanceStats,
  type SecretSubmissionInput,
  type SendMessageInput,
  type ThreadEvent,
  type ThreadStatus,
  type UpdateInstanceInput,
  type WsClientMessage,
  type WsServerMessage,
} from "@tavcode/shared";
import { SessionManager } from "./acp/sessionManager.js";
import { clientGrant, createAuthMiddleware, isAuthorizedRequest, isDirectLocalRequest, SESSION_COOKIE_NAME } from "./auth/middleware.js";
import { DaemonStore } from "./db/store.js";
import { identifyProject } from "./git/project.js";
import { GitService, isSensitiveRelativePath, resolveSafePath } from "./git/service.js";
import { InstanceManager } from "./instances/manager.js";
import { McpServer } from "./mcp/server.js";
import { getImageMimeType, normalizeLocalFilePath } from "./mcp/htmlPreview.js";
import { ensureDaemonDirs, resolveDaemonPaths, type DaemonPaths } from "./paths.js";
import { DAEMON_VERSION, PeerManager } from "./peers/manager.js";
import { ProcessTracker } from "./processes/tracker.js";
import { RuntimeManager } from "./runtimes/manager.js";
import { ThemeManager } from "./themes/manager.js";
import { TunnelManager } from "./tunnel/manager.js";
import { transcribeAudioWithGemini } from "./voice/transcribe.js";
import { UsageProbeService } from "./usage/probes.js";
import { mimeTypeForPath, readLocalClipboardFiles } from "./util/clipboardFiles.js";
import {
  cleanExpiredTempUploads,
  countWorktreeDirs,
  getTempUploadsStats,
} from "./util/maintenance.js";

const VALID_DRIVERS = new Set<DriverKind>(["claude", "codex", "antigravity"]);

async function sendLocalFile(file: string, res: Response) {
  const target = await fs.promises.realpath(file).catch(() => null);
  if (!target) return void res.sendStatus(404);
  if (isSensitiveRelativePath(file) || isSensitiveRelativePath(target)) return void res.sendStatus(403);
  const stat = await fs.promises.stat(target).catch(() => null);
  if (!stat?.isFile()) return void res.sendStatus(404);
  res.setHeader("X-Content-Type-Options", "nosniff");
  res.setHeader("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox");
  res.setHeader("Cache-Control", "private, no-store");
  const mime = getImageMimeType(file);
  if (mime) res.type(mime);
  else res.attachment(path.basename(file)).type("application/octet-stream");
  res.setHeader("Content-Length", stat.size);
  if (res.req.method === "HEAD" || !stat.size) return void res.end();
  // Stop reading on disconnect and never stream beyond the advertised size.
  pipeline(fs.createReadStream(target, { end: stat.size - 1 }), res, error => {
    if (error && error.code !== "ERR_STREAM_PREMATURE_CLOSE" && error.code !== "ECONNRESET") {
      console.warn("檔案傳輸失敗", error.code);
    }
  });
}

function isDriverKind(value: string): value is DriverKind {
  return VALID_DRIVERS.has(value as DriverKind);
}

interface WsClientState {
  socket: WebSocket;
  subscribedThreads: Set<string>;
  explicitSubscriptions: boolean;
}

export interface DaemonServerOptions {
  appDataDir?: string;
  host?: string;
  port?: number;
  webDistDir?: string;
  extraThemeDirs?: string[];
  enableBackgroundTimers?: boolean;
}

export class DaemonServer {
  public readonly paths: DaemonPaths;
  private readonly notifications: WebNotifications;
  public readonly store: DaemonStore;
  public readonly instances: InstanceManager;
  public readonly runtimes: RuntimeManager;
  public readonly git: GitService;
  public readonly tracker: ProcessTracker;
  public readonly themes: ThemeManager;
  public readonly usage: UsageProbeService;
  public readonly tunnel: TunnelManager;
  public readonly peers: PeerManager;
  public readonly sessions: SessionManager;
  public readonly mcp: McpServer;
  public readonly app: express.Express;
  public readonly httpServer: http.Server;
  public readonly wss: WebSocketServer;

  private readonly clients = new Set<WsClientState>();
  private readonly host: string;
  private port: number;
  private readonly webDistDir: string;
  private readonly enableBackgroundTimers: boolean;
  private peerHealthTimer: NodeJS.Timeout | null = null;
  private usageRefreshTimer: NodeJS.Timeout | null = null;
  private autoCompactTimer: NodeJS.Timeout | null = null;
  private schedulerTimer: NodeJS.Timeout | null = null;
  private worktreeCleanupTimer: NodeJS.Timeout | null = null;
  private stopping = false;
  private pendingWrites = 0;

  constructor(options: DaemonServerOptions = {}) {
    this.host =
      options.host ??
      process.env.TAVCODE_DAEMON_HOST ??
      process.env.HOST ??
      "127.0.0.1";
    this.port =
      options.port ??
      Number(
        process.env.TAVCODE_DAEMON_PORT ??
          process.env.TAVCODE_PORT ??
          process.env.PORT ??
          DEFAULT_DAEMON_PORT,
      );
    this.enableBackgroundTimers = options.enableBackgroundTimers ?? true;

    const currentDir =
      typeof __dirname === "string"
        ? __dirname
        : path.dirname(fileURLToPath(import.meta.url));
    this.webDistDir =
      options.webDistDir ??
      process.env.TAVCODE_WEB_DIST_DIR ??
      path.resolve(currentDir, "../../web/dist");

    this.paths = resolveDaemonPaths(options.appDataDir);
    ensureDaemonDirs(this.paths);

    this.store = new DaemonStore(this.paths.dbPath);
    this.notifications = new WebNotifications(this.store);

    this.instances = new InstanceManager(this.store, this.paths, {
      onInstancesUpdated: (instances) => this.broadcast({ type: "instances_updated", instances }),
    });
    this.runtimes = new RuntimeManager(this.store, this.paths, {
      onRuntimesUpdated: (runtimes) => this.broadcast({ type: "runtimes_updated", runtimes }),
    });
    this.git = new GitService();
    this.tracker = new ProcessTracker(this.store, {
      onProcessesUpdated: (processes) => this.broadcast({ type: "processes_updated", processes }),
    });
    this.themes = new ThemeManager(this.paths.themesDir, options.extraThemeDirs);
    this.usage = new UsageProbeService(this.store, this.instances, {
      onUsageUpdated: (usage) => {
        this.broadcast({ type: "usage_updated", usage });
        this.sessions?.reconcileAutoResumesWithUsage(usage);
      },
      onInstancesUpdated: (instances) => this.broadcast({ type: "instances_updated", instances }),
    });
    this.tunnel = new TunnelManager(this.store);
    this.peers = new PeerManager(this.store, this.tunnel, {
      onPeersUpdated: (peers) => this.broadcast({ type: "peers_updated", peers }),
    });
    this.sessions = new SessionManager(
      this.store,
      this.paths,
      this.instances,
      this.runtimes,
      this.git,
      this.tracker,
      {
        onThreadUpsert: (thread) => this.broadcast({ type: "thread_upsert", thread }),
        onThreadDeleted: (threadId) => this.broadcast({ type: "thread_deleted", threadId }),
        onThreadEvent: (event) => this.broadcastThreadEvent(event),
      },
    );
    this.sessions.setUsageRefresh(id => this.usage.refreshInstance(id));
    this.mcp = new McpServer(
      this.store,
      this.instances,
      this.sessions,
      this.git,
      this.tracker,
      this.usage,
      this.peers,
    );

    this.app = express();
    this.httpServer = http.createServer(this.app);
    this.wss = new WebSocketServer({ server: this.httpServer, path: "/ws" });

    this.configureRoutes();
    this.configureWebSocket();
  }

  async start(): Promise<{ host: string; port: number; url: string }> {
    await new Promise<void>((resolve, reject) => {
      this.httpServer.once("error", reject);
      this.httpServer.listen(this.port, this.host, () => {
        this.httpServer.off("error", reject);
        resolve();
      });
    });

    const address = this.httpServer.address();
    if (address && typeof address === "object") {
      this.port = address.port;
    }
    // Only after binding the port do we own this daemon's interrupted turns.
    for (const status of ["running", "needs_approval", "waiting_subagent"] as const) {
      for (const thread of this.store.listThreads({ status })) {
        this.store.updateThread(thread.id, { status: "stopped", unread: true });
        this.store.appendEvent(thread.id, "status_change", {
          status: "stopped", reason: "背景服務重新啟動，上次的工作已中斷",
        });
      }
    }
    // One-time version-detected DB compaction (skipped instantaneously if installer already migrated).
    try {
      const migrated = this.store.runVersionMigrationIfNeeded();
      if (migrated.ran && migrated.report) {
        const mb = (b: number) => `${(b / (1024 * 1024)).toFixed(2)} MB`;
        console.log(
          `[tavcode-daemon] upgraded DB compaction: ${mb(migrated.report.beforeDbBytes)} -> ${mb(migrated.report.afterDbBytes)} ` +
            `(removed ${migrated.report.eventsRemoved}, compacted ${migrated.report.eventsCompacted}, stripped ${migrated.report.imagesStripped})`,
        );
      }
    } catch (err) {
      console.warn("[tavcode-daemon] startup DB migration skipped:", err);
    }
    this.peers.setPort(this.port);
    const localHost = this.host === "0.0.0.0" || this.host === "::" ? "127.0.0.1" : this.host;
    this.sessions.setMcpEndpointUrl(`http://${localHost}:${this.port}/mcp`);

    if (this.enableBackgroundTimers) {
      this.tracker.start(15_000);
      void this.runtimes.checkAll().catch(() => {});
      void this.usage.refreshAll().catch(() => {});
      void this.tunnel.startIfConfigured().catch(() => {});
      this.usageRefreshTimer = setInterval(() => {
        void this.usage.refreshAll().catch(() => {});
      }, 180_000);
      this.usageRefreshTimer.unref();
      this.autoCompactTimer = setInterval(() => {
        this.runBackgroundWork(() => this.sessions.checkAutoCompact());
        this.runBackgroundWork(() => this.sessions.checkIdleSessions());
      }, 60_000);
      this.autoCompactTimer.unref();
      this.schedulerTimer = setInterval(() => {
        this.runBackgroundWork(() => this.sessions.runDueScheduledTasks());
        this.runBackgroundWork(() => this.sessions.runDueAutoResumes());
      }, 15_000);
      this.schedulerTimer.unref();
      const runPeriodicCleanup = async () => {
        await this.sessions.cleanExpiredMergedWorktrees();
        const tempHours = this.store.getAppSettings().autoCleanTempUploadsHours ?? 72;
        cleanExpiredTempUploads(tempHours);
        if (this.sessions.getActiveThreadIds().size === 0) {
          this.store.vacuumIfFragmented();
        }
      };
      this.runBackgroundWork(runPeriodicCleanup);
      this.worktreeCleanupTimer = setInterval(() => {
        this.runBackgroundWork(runPeriodicCleanup);
      }, 3_600_000);
      this.worktreeCleanupTimer.unref();
      this.peerHealthTimer = setInterval(() => {
        const stored = this.store.listPeers();
        if (stored.length === 0) return;
        void Promise.all(stored.map(p => this.peers.racePeerHealth(p))).then(() => {
          if (this.peerHealthTimer) this.broadcast({ type: "peers_updated", peers: this.peers.listPeers() });
        }).catch(error => console.warn("裝置狀態更新失敗", error));
      }, 30_000);
      this.peerHealthTimer.unref();
    }

    return {
      host: this.host,
      port: this.port,
      url: `http://${localHost}:${this.port}`,
    };
  }

  private runBackgroundWork(work: () => Promise<unknown>) {
    if (this.stopping) return;
    this.pendingWrites++;
    void work().catch(error => console.warn("背景工作失敗", error))
      .finally(() => this.pendingWrites--);
  }

  async close(): Promise<void> {
    this.stopping = true;
    if (this.peerHealthTimer) {
      clearInterval(this.peerHealthTimer);
      this.peerHealthTimer = null;
    }
    this.usage.stopWatchers();
    if (this.usageRefreshTimer) {
      clearInterval(this.usageRefreshTimer);
      this.usageRefreshTimer = null;
    }
    if (this.autoCompactTimer) {
      clearInterval(this.autoCompactTimer);
      this.autoCompactTimer = null;
    }
    if (this.schedulerTimer) {
      clearInterval(this.schedulerTimer);
      this.schedulerTimer = null;
    }
    if (this.worktreeCleanupTimer) {
      clearInterval(this.worktreeCleanupTimer);
      this.worktreeCleanupTimer = null;
    }
    this.tracker.stop();
    await this.sessions.shutdownAll();
    await this.tunnel.stop();

    for (const client of this.clients) {
      client.socket.close();
    }
    this.clients.clear();

    await new Promise<void>((resolve) => {
      this.wss.close(() => resolve());
    });
    await new Promise<void>((resolve) => {
      this.httpServer.close(() => resolve());
    });
    this.store.close();
  }

  private configureRoutes(): void {
    this.app.use(cors({ origin: true, credentials: true }));
    this.app.use(createAuthMiddleware(this.store));
    this.app.use((req, res, next) => {
      if (this.stopping) return void res.status(503).json({error: "背景服務正在停止"});
      if (!["GET", "HEAD", "OPTIONS"].includes(req.method) && req.path !== "/api/shutdown") {
        this.pendingWrites++;
        res.once("close", () => this.pendingWrites--);
      }
      next();
    });
    this.app.use(express.json({ limit: "50mb" }));

    // Built-in Orchestration MCP Server
    this.app.post("/mcp", (req, res) => {
      void this.mcp.handleHttpRequest(req, res);
    });

    this.app.get("/api/push/key", (_req, res) => {
      res.json({ key: this.notifications.keys().publicKey });
    });
    this.app.post("/api/push", (req, res) => {
      const { subscription, action } = req.body ?? {};
      if (!validSubscription(subscription) || !["enable", "disable", "check"].includes(action)) {
        res.status(400).json({error: "無效的推播訂閱"});
        return;
      }
      const { endpoint } = subscription;
      if (action !== "check") this.notifications.update(endpoint, action === "enable" ? subscription : undefined);
      res.json({enabled: this.notifications.subscriptions().some(s => s.endpoint === endpoint)});
    });

    // Health & Bootstrap
    this.app.get("/api/health", (_req, res) => {
      const env = this.peers.getLocalEnvironment();
      res.json({
        ok: true,
        environmentId: env.id,
        environmentName: env.name,
        version: DAEMON_VERSION,
        supportsIdleShutdown: true,
        tunnelRunning: env.tunnelRunning,
        timestamp: new Date().toISOString(),
      });
    });

    this.app.get("/api/bootstrap", async (_req, res) => {
      const projects = await Promise.all(this.store.listProjects().map(async (project) => ({
        ...project, ...await identifyProject(project.path),
      })));
      const names = new Map(projects.map((project) => [project.id, project.name]));
      const snapshot: BootstrapSnapshot = {
        environment: this.peers.getLocalEnvironment(),
        peers: this.peers.listPeers(),
        settings: this.store.getAppSettings(),
        instances: this.instances.list(),
        runtimes: this.runtimes.list(),
        projects,
        threads: this.store.listThreads().map((thread) => ({
          ...thread, projectName: names.get(thread.projectId ?? "") ?? thread.projectName,
        })),
        usage: this.usage.listCached(),
        processes: this.tracker.list(),
      };
      res.json(snapshot);
    });

    // Provider Instances
    this.app.get("/api/instances", (_req, res) => {
      res.json(this.instances.list());
    });

    this.app.post("/api/instances", (req, res) => {
      try {
        const created = this.instances.create(req.body as CreateInstanceInput);
        res.status(201).json(created);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.patch("/api/instances/:id", (req, res) => {
      try {
        const updated = this.instances.update(String(req.params.id), req.body as UpdateInstanceInput);
        if (!updated) {
          res.status(404).json({ error: "Instance not found" });
          return;
        }
        res.json(updated);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.delete("/api/instances/:id", (req, res) => {
      const deleted = this.instances.remove(String(req.params.id));
      if (!deleted) {
        res.status(404).json({ error: "Instance not found" });
        return;
      }
      res.json({ ok: true });
    });

    this.app.post("/api/instances/:id/models",async(req,res)=>{
      try{res.json(await this.sessions.discoverModels(String(req.params.id),req.body.cwd||this.paths.appDataDir));}
      catch(err){this.sendError(res,err,400);}
    });

    this.app.post("/api/instances/:id/login", async (req, res) => {
      try {
        const id = String(req.params.id);
        const result = await this.instances.launchLogin(id, {
          onExit: () => {
            void this.usage.triggerLoginCheck(id, true).catch(() => {});
          },
        });
        if (result.ok) {
          this.usage.watchLogin(id);
        }
        res.status(result.ok ? 200 : 400).json(result);
      } catch (err) {
        this.sendError(res, err, 404);
      }
    });

    this.app.post("/api/instances/:id/refresh", async (req, res) => {
      const id = String(req.params.id);
      const existing = this.instances.get(id);
      if (!existing) {
        res.status(404).json({ error: "Instance not found" });
        return;
      }
      const snapshot = await this.usage.triggerLoginCheck(id, false);
      const instance = this.instances.get(id) ?? existing;
      res.json({ instance, snapshot });
    });

    // ACP Runtimes
    this.app.get("/api/runtimes", (_req, res) => {
      res.json(this.runtimes.list());
    });

    this.app.post("/api/runtimes/:driver/check", async (req, res) => {
      const driver = String(req.params.driver);
      if (!isDriverKind(driver)) {
        res.status(400).json({ error: `Unknown driver: ${driver}` });
        return;
      }
      const info = await this.runtimes.check(driver);
      res.json(info);
    });

    this.app.post("/api/runtimes/:driver/update", async (req, res) => {
      const driver = String(req.params.driver);
      if (!isDriverKind(driver)) {
        res.status(400).json({ error: `Unknown driver: ${driver}` });
        return;
      }
      const info = await this.runtimes.update(driver);
      res.json(info);
    });

    this.app.patch("/api/runtimes/:driver", (req, res) => {
      const driver = String(req.params.driver);
      if (!isDriverKind(driver)) {
        res.status(400).json({ error: `Unknown driver: ${driver}` });
        return;
      }
      const customPath = (req.body as { customBinaryPath?: string | null })?.customBinaryPath ?? null;
      const info = this.runtimes.setCustomBinaryPath(driver, customPath);
      res.json(info);
    });

    // Threads
    this.app.get("/api/threads", (req, res) => {
      const threads = this.store.listThreads({
        projectId: typeof req.query.projectId === "string" ? req.query.projectId : undefined,
        environmentId: typeof req.query.environmentId === "string" ? req.query.environmentId : undefined,
        status: typeof req.query.status === "string" ? (req.query.status as ThreadStatus) : undefined,
        limit: typeof req.query.limit === "string" ? Number(req.query.limit) : undefined,
      });
      res.json(threads);
    });

    this.app.get("/api/threads/search", (req, res) => {
      const q = typeof req.query.q === "string" ? req.query.q : "";
      const limit = typeof req.query.limit === "string" ? Number(req.query.limit) : 60;
      res.json(this.store.searchThreadsByContent(q, Number.isFinite(limit) ? limit : 60));
    });

    this.app.get("/api/threads/:id", (req, res) => {
      const thread = this.store.getThread(String(req.params.id));
      if (!thread) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      res.json(thread);
    });

    this.app.post("/api/threads", async (req, res) => {
      try {
        const input = req.body as CreateThreadInput;
        if (input.environmentId && input.environmentId !== this.store.getEnvironmentId()) {
          res.status(409).json({ error: "執行裝置不符" });
          return;
        }
        const thread = await this.sessions.createThread(input);
        res.status(201).json(thread);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.patch("/api/threads/:id", async (req, res) => {
      const id = String(req.params.id);
      const body = req.body as Record<string, unknown>;
      const updated = await this.sessions.patchThread(id, {
        providerInstanceId: typeof body.providerInstanceId === "string" ? body.providerInstanceId : undefined,
        title: typeof body.title === "string" ? body.title : undefined,
        unread: typeof body.unread === "boolean" ? body.unread : undefined,
        model: typeof body.model === "string" ? body.model : undefined,
        thinkingLevel: typeof body.thinkingLevel === "string" ? (body.thinkingLevel as any) : undefined,
        runtimeMode: typeof body.runtimeMode === "string" ? (body.runtimeMode as any) : undefined,
      });
      if (!updated) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      res.json(updated);
    });

    this.app.delete("/api/threads/:id/queue/:eventId", (req, res) => {
      const removed = this.sessions.withdrawQueuedMessage(
        String(req.params.id),
        String(req.params.eventId),
      );
      if (!removed) {
        res.status(409).json({ error: "訊息已開始處理，無法撤回" });
        return;
      }
      res.json({ ok: true, ...removed });
    });

    this.app.post("/api/threads/:id/auto-resume", (req, res) => {
      try {
        const body = req.body as Record<string, unknown>;
        const updated = this.sessions.queueAutoResume(String(req.params.id), {
          content: String(body.content ?? ""),
          attachments: Array.isArray(body.attachments) ? (body.attachments as any) : undefined,
          reason: typeof body.reason === "string" ? (body.reason as any) : undefined,
          resumeAt: typeof body.resumeAt === "string" ? body.resumeAt : undefined,
          detail: typeof body.detail === "string" ? body.detail : undefined,
        });
        if (!updated) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        res.json(updated);
      } catch (err) {
        res.status(400).json({ error: err instanceof Error ? err.message : String(err) });
      }
    });

    this.app.delete("/api/threads/:id/auto-resume", (req, res) => {
      const updated = this.sessions.cancelAutoResume(String(req.params.id));
      if (!updated) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      res.json(updated);
    });

    this.app.delete("/api/threads/:id/auto-resume/items/:itemId", (req, res) => {
      const updated = this.sessions.removeAutoResumeItem(
        String(req.params.id),
        String(req.params.itemId),
      );
      if (!updated) {
        res.status(409).json({ error: "訊息已送出或已移除，無法撤回" });
        return;
      }
      res.json(updated);
    });

    this.app.post("/api/threads/:id/auto-resume/now", async (req, res) => {
      try {
        const updated = await this.sessions.triggerAutoResumeNow(String(req.params.id));
        if (!updated) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        res.json(updated);
      } catch (err) {
        res.status(500).json({ error: err instanceof Error ? err.message : String(err) });
      }
    });

    this.app.delete("/api/threads/:id", async (req, res) => {
      const deleted = await this.sessions.deleteThread(String(req.params.id));
      if (!deleted) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      res.json({ ok: true });
    });

    this.app.get("/api/threads/:id/history", (req, res) => {
      const id = String(req.params.id);
      if (!this.store.getThread(id)) return void res.sendStatus(404);
      const before = Number(req.query.before ?? Number.MAX_SAFE_INTEGER);
      if (!Number.isSafeInteger(before) || before <= 0) return void res.sendStatus(400);
      const page = this.store.getThreadPage(id, before);
      if (before === Number.MAX_SAFE_INTEGER) {
        const live = this.sessions.getLiveTurnEvents(id);
        if (live.length) page.events = [...page.events, ...live];
      }
      res.set("Cache-Control", "private, no-store").vary("Accept-Encoding");
      if (!req.acceptsEncodings("gzip")) return void res.json(page);
      gzip(JSON.stringify(page), { level: 2 }, (err, data) => {
        if (err) return void res.json(page);
        res.type("json").set("Content-Encoding", "gzip").send(data);
      });
    });

    this.app.get("/api/threads/:id/events", (req, res) => {
      const id = String(req.params.id);
      const thread = this.store.getThread(id);
      if (!thread) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      const events = this.store.getThreadEvents(id, {
        afterSeq: typeof req.query.afterSeq === "string" ? Number(req.query.afterSeq) : 0,
        limit: typeof req.query.limit === "string" ? Number(req.query.limit) : 500,
        offset: typeof req.query.offset === "string" ? Number(req.query.offset) : 0,
      });
      res.json(events);
    });

    this.app.post("/api/threads/:id/messages", async (req, res) => {
      try {
        const result = await this.sessions.sendMessage(String(req.params.id), req.body as SendMessageInput);
        res.json(result);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.post("/api/threads/:id/stop", async (req, res) => {
      const thread = await this.sessions.stopSession(String(req.params.id), {
        notifyParent: true,
        reason: "使用者手動停止",
      });
      if (!thread) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      res.json(thread);
    });

    this.app.post("/api/threads/:id/form", (req, res) => {
      if (!this.sessions.answerForm(String(req.params.id), req.body)) {
        res.status(409).json({ error: "表單已失效或回答格式不符" });
        return;
      }
      res.json({ ok: true });
    });

    this.app.post("/api/threads/:id/approve", (req, res) => {
      const ok = this.sessions.approve(String(req.params.id), req.body as ApprovalDecisionInput);
      if (!ok) {
        res.status(404).json({ error: "Pending approval request not found" });
        return;
      }
      res.json({ ok: true });
    });

    this.app.post("/api/threads/:id/secret", (req, res) => {
      const ok = this.sessions.submitSecret(String(req.params.id), req.body as SecretSubmissionInput);
      if (!ok) {
        res.status(404).json({ error: "Pending secret request not found" });
        return;
      }
      res.json({ ok: true });
    });

    this.app.post("/api/threads/:id/organize", (req, res) => {
      try {
        const body = req.body as { action?: "settle" | "unsettle" | "rename"; title?: string };
        if (!body?.action) {
          res.status(400).json({ error: "action is required" });
          return;
        }
        const updated = this.sessions.organizeThread(String(req.params.id), {
          action: body.action,
          title: body.title,
        });
        if (!updated) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        res.json(updated);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    // Git Diff & Safe Files Preview
    this.app.get("/api/threads/:id/diff", async (req, res) => {
      const thread = this.store.getThread(String(req.params.id));
      if (!thread) {
        res.status(404).json({ error: "Thread not found" });
        return;
      }
      const summary = await this.git.getDiffSummary(thread.worktreePath || thread.cwd, thread.baseCommit);
      res.json(summary);
    });

    this.app.get("/api/threads/:id/diff/file", async (req, res) => {
      try {
        const thread = this.store.getThread(String(req.params.id));
        if (!thread) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        const relPath = String(req.query.path ?? "");
        const result = await this.git.getFileDiff(thread.worktreePath || thread.cwd, relPath, thread.baseCommit);
        res.json(result);
      } catch (err) {
        this.sendError(res, err, 403);
      }
    });

    this.app.get("/api/threads/:id/files", (req, res) => {
      try {
        const thread = this.store.getThread(String(req.params.id));
        if (!thread) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        const dir = typeof req.query.dir === "string" ? req.query.dir : "";
        const entries = this.git.listDirectory(thread.worktreePath || thread.cwd, dir);
        res.json(entries);
      } catch (err) {
        this.sendError(res, err, 403);
      }
    });

    this.app.get("/api/threads/:id/file", (req, res) => {
      try {
        const thread = this.store.getThread(String(req.params.id));
        if (!thread) {
          res.status(404).json({ error: "Thread not found" });
          return;
        }
        const relPath = String(req.query.path ?? "");
        const preview = this.git.readFilePreview(thread.worktreePath || thread.cwd, relPath);
        res.json(preview);
      } catch (err) {
        this.sendError(res, err, 403);
      }
    });

    // Usage Probes
    this.app.get("/api/clipboard/files", async (req, res) => {
      if (!isDirectLocalRequest(req)) {
        res.status(403).json({ error: "僅限本機連線讀取剪貼簿檔案" });
        return;
      }
      try {
        const files = await readLocalClipboardFiles();
        res.json({ files });
      } catch (err) {
        res.status(500).json({ error: err instanceof Error ? err.message : String(err) });
      }
    });

    this.app.post("/api/uploads/temp", async (req, res) => {
      try {
        if (!req.is("application/json")) {
          const rawName = typeof req.query.name === "string" && req.query.name.trim() ? req.query.name.trim() : "attachment";
          const safeName =
            path.basename(rawName).replace(/[<>:"/\\|?*\x00-\x1f]/g, "_").trim() || "attachment";
          const reqMime = typeof req.query.mimeType === "string" ? req.query.mimeType.trim() : "";
          const mimeType =
            reqMime && reqMime !== "application/octet-stream" ? reqMime : mimeTypeForPath(safeName);
          const dir = path.join(os.tmpdir(), "tavcode-uploads", crypto.randomBytes(6).toString("hex"));
          await fs.promises.mkdir(dir, { recursive: true });
          const filePath = path.join(dir, safeName);
          const maxBytes = 100 * 1024 * 1024;
          let total = 0;
          await new Promise<void>((resolve, reject) => {
            const ws = fs.createWriteStream(filePath);
            req.on("data", (chunk: Buffer) => {
              total += chunk.length;
              if (total > maxBytes) {
                ws.destroy();
                reject(Object.assign(new Error("檔案超過 100 MB 上限"), { status: 413 }));
              }
            });
            req.on("error", (err) => {
              ws.destroy();
              reject(err);
            });
            ws.on("error", reject);
            ws.on("finish", resolve);
            req.pipe(ws);
          }).catch(async (err) => {
            await fs.promises.rm(dir, { recursive: true, force: true }).catch(() => {});
            throw err;
          });
          res.json({ files: [{ name: safeName, mimeType, path: filePath }] });
          return;
        }

        const body = req.body as {
          files?: Array<{ name?: string; mimeType?: string; dataUrl?: string }>;
          name?: string;
          mimeType?: string;
          dataUrl?: string;
        };
        const list = Array.isArray(body?.files)
          ? body.files
          : body?.dataUrl
            ? [{ name: body.name, mimeType: body.mimeType, dataUrl: body.dataUrl }]
            : [];
        if (list.length === 0) {
          res.status(400).json({ error: "缺少上傳檔案資料" });
          return;
        }
        const saved: Array<{ name: string; mimeType: string; path: string }> = [];
        for (const item of list) {
          if (typeof item?.dataUrl !== "string" || !item.dataUrl) continue;
          const commaIdx = item.dataUrl.indexOf(",");
          const base64 = commaIdx >= 0 ? item.dataUrl.slice(commaIdx + 1) : item.dataUrl;
          const data = Buffer.from(base64, "base64");
          const rawName = typeof item.name === "string" && item.name.trim() ? item.name.trim() : "attachment";
          const safeName =
            path.basename(rawName).replace(/[<>:"/\\|?*\x00-\x1f]/g, "_").trim() || "attachment";
          const dir = path.join(os.tmpdir(), "tavcode-uploads", crypto.randomBytes(6).toString("hex"));
          await fs.promises.mkdir(dir, { recursive: true });
          const filePath = path.join(dir, safeName);
          await fs.promises.writeFile(filePath, data);
          const mimeType =
            typeof item.mimeType === "string" && item.mimeType && item.mimeType !== "application/octet-stream"
              ? item.mimeType
              : mimeTypeForPath(safeName);
          saved.push({ name: safeName, mimeType, path: filePath });
        }
        res.json({ files: saved });
      } catch (err) {
        const status = (err as { status?: number })?.status ?? 500;
        res.status(status).json({ error: err instanceof Error ? err.message : String(err) });
      }
    });

    this.app.post("/api/voice/transcribe", async (req, res) => {
      try {
        const body = req.body as Record<string, unknown>;
        const audioBase64 = typeof body.audioBase64 === "string" ? body.audioBase64.trim() : "";
        const mimeType = typeof body.mimeType === "string" ? body.mimeType : "audio/webm";
        const allowEmpty = body.allowEmpty === true;
        if (!audioBase64) {
          res.status(400).json({ error: "缺少音訊資料" });
          return;
        }
        const settings = this.store.getAppSettings();
        const apiKey = this.store.getVoiceApiKey();
        const text = await transcribeAudioWithGemini({
          baseUrl: settings.voiceBaseUrl,
          apiKey,
          model: settings.voiceModel,
          thinkingLevel: settings.voiceThinkingLevel,
          prompt: settings.voicePrompt,
          audioBase64,
          mimeType,
          allowEmpty,
        });
        res.json({ text });
      } catch (err) {
        res.status(502).json({ error: err instanceof Error ? err.message : String(err) });
      }
    });

    this.app.get("/api/usage", (_req, res) => {
      res.json(this.usage.listCached());
    });

    this.app.post("/api/usage/refresh", async (_req, res) => {
      const results = await this.usage.refreshAll();
      res.json(results);
    });

    // Processes
    this.app.get("/api/processes", async (_req, res) => {
      await this.tracker.scan().catch(() => {});
      res.json(this.tracker.list());
    });

    this.app.post("/api/processes/kill-orphans", async (_req, res) => {
      const result = await this.tracker.killAllOrphans();
      res.json(result);
    });

    this.app.post("/api/processes/:id/kill", async (req, res) => {
      const ok = await this.tracker.killById(String(req.params.id));
      if (!ok) {
        res.status(404).json({ error: "Tracked process not found" });
        return;
      }
      res.json({ ok: true });
    });

    // Peers & Pairing
    this.app.get("/api/peers", (_req, res) => {
      res.json({
        local: this.peers.getLocalEnvironment(),
        peers: this.peers.listPeers(),
      });
    });

    this.app.post("/api/peers/pair-code", (_req, res) => {
      res.json(this.peers.createPairingBundle());
    });

    this.app.post("/api/peers/redeem", (req, res) => {
      try {
        const code = String((req.body as { pairingCode?: string })?.pairingCode ?? "");
        const redeemed = this.peers.redeemPairingCode(code);
        res.cookie(SESSION_COOKIE_NAME, redeemed.token, {
          httpOnly: true,
          sameSite: "lax",
          secure: req.secure,
        });
        res.json(redeemed);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.post("/api/peers/confirm", (req, res) => {
      try {
        this.peers.acceptPeer(req.body);
        res.json({ token: this.peers.issueAccess(req.body.id) });
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.get("/api/peers/connections", (_req, res) => {
      res.setHeader("Cache-Control", "no-store");
      res.json(this.store.listPeers().flatMap(({ id, urls, token }) => token ? [{
        id, urls, token: clientGrant(token, id),
      }] : []));
    });

    this.app.post("/api/peers/link", async (req, res) => {
      try {
        const body = req.body as {
          urls?: string[];
          url?: string;
          pairingCode?: string;
          expectedEnvironmentId?: string;
          name?: string;
        };
        const urls = Array.isArray(body.urls) ? body.urls : body.url ? [body.url] : [];
        const pairingCode = String(body.pairingCode ?? "");
        const peer = await this.peers.linkRemotePeer({
          urls,
          pairingCode,
          expectedEnvironmentId: body.expectedEnvironmentId,
          name: body.name,
        });
        res.status(201).json(peer);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.delete("/api/peers/:id", (req, res) => {
      const deleted = this.peers.deletePeer(String(req.params.id));
      if (!deleted) {
        res.status(404).json({ error: "Peer not found" });
        return;
      }
      res.json({ ok: true });
    });

    // Maintenance & Storage Stats
    this.app.get("/api/maintenance/stats", (_req, res) => {
      res.json(this.collectMaintenanceStats());
    });

    this.app.post("/api/maintenance/cleanup", async (req, res) => {
      try {
        const body = (req.body ?? {}) as { closeIdleAgents?: boolean; cleanTempUploads?: boolean };
        const idleSessionsClosed =
          body.closeIdleAgents === false ? 0 : await this.sessions.closeIdleSessionsNow();
        const activeIds = this.sessions.getActiveThreadIds();
        const report = this.store.compactAll({
          excludeThreadIds: activeIds,
          vacuum: activeIds.size === 0,
          compactTools: true,
        });
        const configuredHours = this.store.getAppSettings().autoCleanTempUploadsHours ?? 72;
        const tempRes =
          body.cleanTempUploads === false
            ? { removedCount: 0, reclaimedBytes: 0 }
            : cleanExpiredTempUploads(configuredHours > 0 ? Math.min(configuredHours, 1) : 1);
        await this.sessions.cleanExpiredMergedWorktrees().catch(() => {});
        const result: MaintenanceCleanupResult = {
          beforeDbBytes: report.beforeDbBytes,
          afterDbBytes: report.afterDbBytes,
          reclaimedBytes: report.reclaimedBytes,
          eventsRemoved: report.eventsRemoved,
          eventsCompacted: report.eventsCompacted,
          imagesStripped: report.imagesStripped,
          tempFilesRemoved: tempRes.removedCount,
          tempBytesReclaimed: tempRes.reclaimedBytes,
          idleSessionsClosed,
          stats: this.collectMaintenanceStats(),
        };
        res.json(result);
      } catch (err) {
        this.sendError(res, err, 500);
      }
    });

    this.app.post("/api/maintenance/close-idle-agents", async (_req, res) => {
      try {
        const closed = await this.sessions.closeIdleSessionsNow();
        res.json({ closed, stats: this.collectMaintenanceStats() });
      } catch (err) {
        this.sendError(res, err, 500);
      }
    });

    // Settings & Tunnel
    this.app.get("/api/settings", (_req, res) => {
      res.json({
        ...this.store.getAppSettings(),
        tunnel: this.tunnel.getStatus(),
      });
    });

    this.app.patch("/api/settings", (req, res) => {
      const updated = this.store.updateAppSettings(req.body as Record<string, unknown>);
      this.broadcast({ type: "settings_updated", settings: updated });
      res.json({
        ...updated,
        tunnel: this.tunnel.getStatus(),
      });
    });

    this.app.post("/api/tunnel/restart", async (_req, res) => {
      const status = await this.tunnel.restart();
      res.json(status);
    });

    this.app.post("/api/shutdown", (req, res) => {
      if (!isDirectLocalRequest(req)) {
        res.status(403).json({ error: "Shutdown is only allowed from localhost" });
        return;
      }
      if (req.query.forUpdate === "1" && (this.pendingWrites || (["running", "waiting_subagent", "needs_approval"] as const)
        .some(status => this.store.listThreads({ status, limit: 1 }).length))) {
        res.status(409).json({ error: "工作進行中" });
        return;
      }
      this.stopping = true;
      res.json({ ok: true });
      setTimeout(() => {
        void this.close().finally(() => process.exit(0));
      }, 50);
    });

    // In-app directory browser (works on desktop, mobile PWA, and remote peers)
    this.app.get("/api/fs/browse", (req, res) => {
      try {
        const homeDir = os.homedir();
        const rawDir = String(req.query.dir ?? "").trim();
        let targetDir = rawDir ? path.resolve(rawDir) : homeDir;
        if (!fs.existsSync(targetDir) || !fs.statSync(targetDir).isDirectory()) {
          targetDir = homeDir;
        }
        const parsed = path.parse(targetDir);
        const parent = targetDir === parsed.root ? null : path.dirname(targetDir);

        const roots: string[] = [homeDir];
        if (process.platform === "win32") {
          for (const letter of "ABCDEFGHIJKLMNOPQRSTUVWXYZ") {
            const drive = `${letter}:\\`;
            try {
              if (fs.existsSync(drive)) roots.push(drive);
            } catch {
              // ignore inaccessible drive
            }
          }
        } else {
          roots.push("/");
        }

        const dirents = fs.readdirSync(targetDir, { withFileTypes: true });
        const entries = dirents
          .filter((d) => {
            if (!d.isDirectory()) return false;
            if (d.name === "." || d.name === ".." || d.name.startsWith("$")) return false;
            return true;
          })
          .map((d) => ({
            name: d.name,
            path: path.join(targetDir, d.name),
          }))
          .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));

        res.json({
          dir: targetDir,
          parent,
          roots: Array.from(new Set(roots)),
          entries,
        });
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    this.app.get<{ id: string; eventId?: string }>(
      ["/api/threads/:id/messages/:eventId/entry", "/api/threads/:id/entry"],
      async (req, res) => {
        const thread = this.store.getThread(req.params.id);
        const requested = String(req.query.path ?? "");
        const subpath = typeof req.query.subpath === "string" ? req.query.subpath : "";
        if (!thread || !requested) {
          res.status(404).json({ error: "找不到對話或路徑" });
          return;
        }
        const event = req.params.eventId ? this.store.getMessageFileEvent(thread.id, req.params.eventId) : null;
        const resolved = await resolveThreadTarget(thread, event, Boolean(req.params.eventId), requested, subpath);
        if (!resolved.ok) {
          res.status(resolved.status).json({ error: resolved.error });
          return;
        }
        const inspected = await inspectThreadEntry(resolved);
        if (!inspected.ok) {
          res.status(inspected.status).json({ error: inspected.error });
          return;
        }
        res.setHeader("Cache-Control", "private, no-store");
        res.json(inspected.data);
      },
    );

    this.app.get<{ id: string; eventId?: string }>(["/api/threads/:id/messages/:eventId/file", "/api/threads/:id/file/raw"], async (req, res) => {
      const thread = this.store.getThread(req.params.id);
      const requested = String(req.query.path ?? "");
      const subpath = typeof req.query.subpath === "string" ? req.query.subpath : "";
      if (!thread || !requested) return void res.sendStatus(404);
      const event = req.params.eventId ? this.store.getMessageFileEvent(thread.id, req.params.eventId) : null;
      const resolved = await resolveThreadTarget(thread, event, Boolean(req.params.eventId), requested, subpath);
      if (!resolved.ok) {
        res.status(resolved.status).json({ error: resolved.error });
        return;
      }
      const stat = await fs.promises.stat(resolved.target).catch(() => null);
      if (!stat) {
        res.status(404).json({ error: "找不到檔案" });
        return;
      }
      if (stat.isDirectory()) {
        res.status(400).json({ error: "此路徑為資料夾，請使用資料夾預覽" });
        return;
      }
      await sendLocalFile(resolved.target, res);
    });

    // Local media endpoint for inline conversation images
    this.app.get("/api/media", async (req, res) => {
      const rawPath = String(req.query.path ?? "");
      const localPath = normalizeLocalFilePath(rawPath);
      if (!localPath) {
        res.status(400).json({ error: "Valid absolute image path is required" });
        return;
      }
      const mime = getImageMimeType(localPath);
      if (!mime) {
        res.status(403).json({ error: "Only image files are supported" });
        return;
      }
      await sendLocalFile(localPath, res);
    });

    // Themes
    this.app.get("/api/themes", (_req, res) => {
      res.json(this.themes.list());
    });

    this.app.post("/api/themes/import", (req, res) => {
      try {
        const body = req.body as { theme?: unknown; id?: string };
        const payload = body?.theme ?? req.body;
        const imported = this.themes.importTheme(payload, body?.id);
        res.status(201).json(imported);
      } catch (err) {
        this.sendError(res, err, 400);
      }
    });

    // Static web PWA serving (when apps/web/dist is built)
    if (fs.existsSync(this.webDistDir)) {
      this.app.use(
        express.static(this.webDistDir, {
          setHeaders: (res, filePath) => {
            const base = path.basename(filePath);
            if (base === "index.html" || base === "sw.js" || base === "manifest.json") {
              res.setHeader("Cache-Control", "no-cache, no-store, must-revalidate");
            } else if (filePath.includes(`${path.sep}assets${path.sep}`)) {
              res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
            }
          },
        }),
      );
      this.app.get("/{*splat}", (req, res) => {
        if (req.path.startsWith("/api/") || req.path === "/mcp") {
          res.status(404).json({ error: "Not found" });
          return;
        }
        const indexPath = path.join(this.webDistDir, "index.html");
        if (fs.existsSync(indexPath)) {
          res.setHeader("Cache-Control", "no-cache, no-store, must-revalidate");
          res.sendFile(indexPath);
        } else {
          res.status(404).send("Web UI not built yet");
        }
      });
    }
  }

  private configureWebSocket(): void {
    this.wss.on("connection", (socket, req) => {
      if (!isAuthorizedRequest(req, this.store)) {
        socket.close(4401, "Unauthorized");
        return;
      }

      socket.on("error", () => socket.terminate());
      const client: WsClientState = {
        socket,
        subscribedThreads: new Set(),
        explicitSubscriptions: new URLSearchParams(req.url?.split("?")[1]).get("subscriptions") === "explicit",
      };
      this.clients.add(client);

      const env = this.peers.getLocalEnvironment();
      this.sendWs(socket, {
        type: "hello",
        supportsThreadResync: true,
        environmentId: env.id,
        environmentName: env.name,
        version: DAEMON_VERSION,
      });

      // Optional global lastEventSeq replay via query string (?lastEventSeq=123)
      if (req.url) {
        try {
          const parsed = new URL(req.url, "http://127.0.0.1");
          const lastSeqRaw = parsed.searchParams.get("lastEventSeq");
          if (lastSeqRaw !== null) {
            const lastSeq = Number(lastSeqRaw);
            if (Number.isFinite(lastSeq) && lastSeq >= 0) {
              const missed = this.store.getEventsSince(lastSeq);
              for (const evt of missed) {
                this.sendWs(socket, { type: "thread_event", event: evt });
              }
            }
          }
        } catch {
          // ignore invalid query URL
        }
      }

      socket.on("message", (raw) => {
        let msg: WsClientMessage;
        try {
          msg = JSON.parse(raw.toString("utf8")) as WsClientMessage;
        } catch {
          return;
        }
        if (!msg || typeof msg !== "object") return;
        if (msg.type === "ping") {
          this.sendWs(socket, { type: "pong" });
          return;
        }
        if (msg.type === "subscribe_thread" && typeof msg.threadId === "string" && msg.threadId) {
          client.subscribedThreads.add(msg.threadId);
          if (typeof msg.afterSeq === "number") {
            const missed = this.store.getThreadEvents(msg.threadId, {
              afterSeq: msg.afterSeq,
              limit: client.explicitSubscriptions ? 1001 : 1000,
            });
            // Large gaps are paged over HTTP. Never advance past missing events.
            if (missed.length > 1000) {
              client.subscribedThreads.delete(msg.threadId);
              this.sendWs(socket, { type: "thread_resync", threadId: msg.threadId });
              return;
            }
            for (const evt of missed) {
              this.sendWs(socket, { type: "thread_event", event: evt });
            }
          }
          for (const liveEvt of this.sessions.getLiveTurnEvents(msg.threadId)) {
            this.sendWs(socket, { type: "thread_event", event: liveEvt });
          }
          return;
        }
        if (msg.type === "unsubscribe_thread" && msg.threadId) {
          client.subscribedThreads.delete(msg.threadId);
        }
      });

      socket.on("close", () => {
        this.clients.delete(client);
      });
    });
  }

  private broadcast(message: WsServerMessage): void {
    if (message.type === "thread_upsert") this.notifications.changed(message.thread);
    if (message.type === "thread_deleted") this.notifications.removed(message.threadId);
    const payload = JSON.stringify(message);
    for (const client of this.clients) {
      if (client.socket.readyState === WebSocket.OPEN) {
        client.socket.send(payload);
      }
    }
  }

  private broadcastThreadEvent(event: ThreadEvent): void {
    if (event.kind === "form_request") {
      const requestId = typeof event.payload?.requestId === "string" && event.payload.requestId
        ? event.payload.requestId
        : event.id;
      this.notifications.notifyFormRequest(event.threadId, requestId);
    }
    let payload: string | undefined;
    for (const client of this.clients) {
      if (client.socket.readyState !== WebSocket.OPEN) continue;
      if ((!client.explicitSubscriptions && !client.subscribedThreads.size) || client.subscribedThreads.has(event.threadId)) {
        payload ??= JSON.stringify({ type: "thread_event", event } satisfies WsServerMessage);
        client.socket.send(payload);
      }
    }
  }

  private sendWs(socket: WebSocket, message: WsServerMessage): void {
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify(message));
    }
  }

  private collectMaintenanceStats(): MaintenanceStats {
    const { dbBytes, walBytes } = this.store.getDbFileSizes();
    const temp = getTempUploadsStats();
    const sessions = this.sessions.getSessionCounts();
    return {
      dbBytes,
      walBytes,
      eventCount: this.store.getTotalEventCount(),
      tempUploadsBytes: temp.bytes,
      tempUploadsCount: temp.count,
      worktreesCount: countWorktreeDirs(this.paths.worktreesDir),
      activeAgentSessions: sessions.active,
      idleAgentSessions: sessions.idle,
      daemonMemoryMb: Math.round((process.memoryUsage().rss / (1024 * 1024)) * 10) / 10,
      lastCompactedAt: this.store.getKv<string | null>("lastCompactedAt", null),
      dbCompactionVersion: this.store.getKv<string | null>("dbCompactionVersion", null),
    };
  }

  private sendError(res: Response, err: unknown, status: number): void {
    res.status(status).json({ error: err instanceof Error ? err.message : String(err) });
  }
}
