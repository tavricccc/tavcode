import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  compactFullDatabase,
  compactThreadEventsInDb,
  compareSemver,
  DB_COMPACTION_TARGET_VERSION,
  getDatabaseFreelistBytes,
  type CompactionCounts,
  type DatabaseCompactionReport,
} from "./compaction.js";
import {
  deriveBadge,
  makeShortThreadId,
  normalizeInstanceName,
  type AppSettings,
  type ConfigMode,
  type CustomMcpServerConfig,
  type DriverKind,
  type EnvironmentPeer,
  type Project,
  type ProviderInstance,
  type ProviderModelInfo,
  type ProviderUsageSnapshot,
  type RuntimeMode,
  type ScheduledTaskRecord,
  type ThinkingLevel,
  type Thread,
  type ThreadAutoResume,
  type ThreadEvent,
  type ThreadEventKind,
  type ThreadStatus,
  type TrackedProcess,
} from "@tavcode/shared";

export interface StoredPeer extends EnvironmentPeer {
  token?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface SecretSettings {
  tunnelToken: string;
  remoteAuthToken: string;
  environmentId: string;
  customRuntimePaths: Partial<Record<DriverKind, string>>;
}

export interface CreateProjectInput {
  environmentId: string;
  name: string;
  path: string;
  monogram?: string;
}

export interface CreateThreadRecordInput {
  id?: string;
  environmentId: string;
  environmentName: string;
  projectId?: string | null;
  projectName?: string | null;
  projectMonogram?: string | null;
  parentThreadId?: string | null;
  title: string;
  cwd: string;
  worktreePath?: string | null;
  branch?: string | null;
  baseCommit?: string | null;
  providerInstanceId: string;
  providerInstanceName: string;
  providerDriver: DriverKind;
  providerBadge: string;
  model: string;
  thinkingLevel: ThinkingLevel;
  runtimeMode: RuntimeMode;
  acpSessionId?: string | null;
  status?: ThreadStatus;
}

export interface ThreadListFilter {
  projectId?: string;
  environmentId?: string;
  status?: ThreadStatus;
  parentThreadId?: string | null;
  limit?: number;
}

function nowIso(): string {
  return new Date().toISOString();
}

function parseJson<T>(raw: unknown, fallback: T): T {
  if (typeof raw !== "string" || !raw) return fallback;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export class DaemonStore {
  public readonly db: DatabaseSync;
  public readonly dbPath: string;

  constructor(dbPath: string) {
    this.dbPath = dbPath;
    this.db = new DatabaseSync(dbPath);
    this.db.exec("PRAGMA journal_mode = WAL;");
    this.db.exec("PRAGMA synchronous = NORMAL;");
    this.db.exec("PRAGMA foreign_keys = ON;");
    this.db.exec("PRAGMA cache_size = -16000;");
    this.db.exec("PRAGMA temp_store = MEMORY;");
    this.db.exec("PRAGMA busy_timeout = 5000;");
    this.initSchema();
    this.ensureDefaults();
  }

  close(): void {
    this.db.close();
  }

  private initSchema(): void {
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS projects (
        id TEXT PRIMARY KEY,
        environment_id TEXT NOT NULL,
        name TEXT NOT NULL,
        monogram TEXT NOT NULL,
        path TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS provider_instances (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        display_name TEXT NOT NULL,
        badge TEXT NOT NULL,
        driver TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        show_in_usage INTEGER NOT NULL DEFAULT 1,
        config_mode TEXT NOT NULL,
        share_host_config INTEGER NOT NULL DEFAULT 1,
        config_dir TEXT,
        account_dir TEXT,
        command TEXT,
        launch_args_json TEXT,
        env_json TEXT,
        default_model TEXT,
        models_json TEXT,
        account_email TEXT,
        plan_label TEXT,
        cli_version TEXT,
        signed_in INTEGER,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS threads (
        id TEXT PRIMARY KEY,
        environment_id TEXT NOT NULL,
        environment_name TEXT NOT NULL,
        project_id TEXT,
        project_name TEXT,
        project_monogram TEXT,
        parent_thread_id TEXT,
        title TEXT NOT NULL,
        cwd TEXT NOT NULL,
        worktree_path TEXT,
        branch TEXT,
        base_commit TEXT,
        provider_instance_id TEXT NOT NULL,
        provider_instance_name TEXT NOT NULL,
        provider_driver TEXT NOT NULL,
        provider_badge TEXT NOT NULL,
        model TEXT NOT NULL,
        thinking_level TEXT NOT NULL,
        runtime_mode TEXT NOT NULL,
        acp_session_id TEXT,
        status TEXT NOT NULL DEFAULT 'idle',
        settled INTEGER NOT NULL DEFAULT 0,
        unread INTEGER NOT NULL DEFAULT 0,
        auto_resume_json TEXT,
        diff_added INTEGER NOT NULL DEFAULT 0,
        diff_removed INTEGER NOT NULL DEFAULT 0,
        active_subagents INTEGER NOT NULL DEFAULT 0,
        total_subagents INTEGER NOT NULL DEFAULT 0,
        context_used INTEGER NOT NULL DEFAULT -1,
        context_max INTEGER NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        last_message_at TEXT NOT NULL
      );

      CREATE INDEX IF NOT EXISTS idx_threads_parent ON threads(parent_thread_id);
      CREATE INDEX IF NOT EXISTS idx_threads_project ON threads(project_id);
      CREATE INDEX IF NOT EXISTS idx_threads_status ON threads(status);
      CREATE INDEX IF NOT EXISTS idx_threads_updated ON threads(updated_at DESC);

      CREATE TABLE IF NOT EXISTS events (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        id TEXT NOT NULL UNIQUE,
        thread_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        created_at TEXT NOT NULL,
        FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
      );

      CREATE INDEX IF NOT EXISTS idx_events_thread_seq ON events(thread_id, seq);
      CREATE INDEX IF NOT EXISTS idx_events_thread_kind ON events(thread_id, kind);

      CREATE TABLE IF NOT EXISTS usage_snapshots (
        provider_instance_id TEXT PRIMARY KEY,
        environment_id TEXT NOT NULL,
        environment_name TEXT NOT NULL,
        provider_instance_name TEXT NOT NULL,
        driver TEXT NOT NULL,
        display_name TEXT NOT NULL,
        badge TEXT NOT NULL,
        available INTEGER NOT NULL,
        reason TEXT,
        message TEXT,
        windows_json TEXT NOT NULL,
        checked_at TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS tracked_processes (
        id TEXT PRIMARY KEY,
        environment_id TEXT NOT NULL,
        environment_name TEXT NOT NULL,
        pid INTEGER NOT NULL,
        creation_time TEXT NOT NULL,
        thread_id TEXT,
        thread_title TEXT,
        label TEXT NOT NULL,
        command_line TEXT NOT NULL,
        cwd TEXT,
        ports_json TEXT NOT NULL,
        memory_mb REAL,
        started_at TEXT NOT NULL,
        status TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS peers (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        is_local INTEGER NOT NULL DEFAULT 0,
        urls_json TEXT NOT NULL,
        active_url TEXT,
        status TEXT NOT NULL DEFAULT 'offline',
        version TEXT,
        last_seen_at TEXT,
        tunnel_hostname TEXT,
        tunnel_running INTEGER NOT NULL DEFAULT 0,
        token TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS kv_settings (
        key TEXT PRIMARY KEY,
        value_json TEXT NOT NULL,
        updated_at TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS scheduled_tasks (
        id TEXT PRIMARY KEY,
        thread_id TEXT NOT NULL,
        prompt TEXT NOT NULL,
        run_at TEXT NOT NULL,
        cron TEXT,
        max_runs INTEGER,
        runs INTEGER NOT NULL DEFAULT 0,
        active INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL,
        last_run_at TEXT,
        FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
      );

      CREATE INDEX IF NOT EXISTS idx_scheduled_active_run ON scheduled_tasks(active, run_at);
    `);

    // Safe migration for existing databases created before settled column existed
    try {
      this.db.exec("ALTER TABLE threads ADD COLUMN settled INTEGER NOT NULL DEFAULT 0;");
    } catch {
      // column already exists
    }
    try {
      this.db.exec("ALTER TABLE provider_instances ADD COLUMN share_host_config INTEGER NOT NULL DEFAULT 1;");
    } catch {
      // column already exists
    }
    try {
      this.db.exec("ALTER TABLE threads ADD COLUMN auto_resume_json TEXT;");
    } catch {
      // column already exists
    }
    try {
      this.db.exec("ALTER TABLE threads ADD COLUMN base_commit TEXT;");
    } catch {
      // column already exists
    }
  }

  private ensureDefaults(): void {
    const existingEnvId = this.getKv<string | null>("environmentId", null);
    if (!existingEnvId) {
      this.setKv("environmentId", `env_${crypto.randomBytes(6).toString("hex")}`);
    }
    const existingRemoteToken = this.getKv<string | null>("remoteAuthToken", null);
    if (!existingRemoteToken) {
      this.setKv("remoteAuthToken", crypto.randomBytes(24).toString("base64url"));
    }

    const row = this.db.prepare("SELECT COUNT(*) AS cnt FROM provider_instances").get() as { cnt: number };
    if (row.cnt === 0) {
      this.createProviderInstance({
        id: "inst_claude_shared",
        name: "claude",
        displayName: "Claude",
        badge: "CL",
        driver: "claude",
        configMode: "shared",
        enabled: true,
        showInUsage: true,
      });
      this.createProviderInstance({
        id: "inst_codex_shared",
        name: "codex",
        displayName: "Codex",
        badge: "CX",
        driver: "codex",
        configMode: "shared",
        enabled: true,
        showInUsage: true,
      });
      this.createProviderInstance({
        id: "inst_agy_shared",
        name: "agy",
        displayName: "Antigravity",
        badge: "AG",
        driver: "antigravity",
        configMode: "shared",
        enabled: true,
        showInUsage: true,
      });
    }
  }

  // -------------------- KV Settings --------------------

  getKv<T>(key: string, fallback: T): T {
    const row = this.db.prepare("SELECT value_json FROM kv_settings WHERE key = ?").get(key) as
      | { value_json: string }
      | undefined;
    if (!row) return fallback;
    return parseJson<T>(row.value_json, fallback);
  }

  setKv<T>(key: string, value: T): void {
    this.db
      .prepare(
        `INSERT INTO kv_settings (key, value_json, updated_at)
         VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at`,
      )
      .run(key, JSON.stringify(value), nowIso());
  }

  getEnvironmentId(): string {
    return this.getKv<string>("environmentId", "env_local");
  }

  getRemoteAuthToken(): string {
    return this.getKv<string>("remoteAuthToken", "");
  }

  getTunnelToken(): string {
    return this.getKv<string>("tunnelToken", "");
  }

  setTunnelToken(token: string): void {
    this.setKv("tunnelToken", token.trim());
  }

  getCustomRuntimePaths(): Partial<Record<DriverKind, string>> {
    return this.getKv<Partial<Record<DriverKind, string>>>("customRuntimePaths", {});
  }

  setCustomRuntimePath(driver: DriverKind, binaryPath: string | null): void {
    const current = this.getCustomRuntimePaths();
    if (binaryPath && binaryPath.trim()) {
      current[driver] = binaryPath.trim();
    } else {
      delete current[driver];
    }
    this.setKv("customRuntimePaths", current);
  }

  getVoiceApiKey(): string {
    return this.getKv<string>("voiceApiKey", "");
  }

  setVoiceApiKey(apiKey: string): void {
    this.setKv("voiceApiKey", apiKey.trim());
  }

  getAppSettings(): AppSettings {
    const defaults: AppSettings = {
      environmentName: os.hostname() || "tavcode",
      appearance: "light",
      activeThemeId: "default",
      autoStartDaemon: false,
      closeToTray: true,
      notificationsEnabled: true,
      onlyNotifyWhenNeedsYou: false,
      defaultEditor: "code",
      autoCompactIdleMinutes: 45,
      autoCompactMinTokens: 30_000,
      autoResumeEnabled: true,
      autoCleanMergedWorktrees: true,
      autoCleanWorktreeDays: 7,
      agentIdleShutdownMinutes: 60,
      compactCompletedTurns: true,
      autoCleanTempUploadsHours: 72,
      voiceBaseUrl: "https://generativelanguage.googleapis.com/v1beta",
      voiceModel: "gemini-2.5-flash",
      voiceThinkingLevel: "off",
      voicePrompt:
        "請將這段語音精準轉錄為繁體中文（保留原本的英文專有名詞、技術術語、程式碼與路徑）。去除明顯贅字與口吃，直接輸出整理後的純文字，不要加任何說明或引號。",
      voiceRecordMode: "unlimited",
      voiceSegmentSeconds: 60,
      hasVoiceApiKey: false,
      tunnelEnabled: false,
      tunnelHostname: "",
      hasTunnelToken: false,
      remoteAuthEnabled: true,
    };
    const saved = this.getKv<Partial<AppSettings>>("appSettings", {});
    const tunnelToken = this.getTunnelToken();
    const voiceApiKey = this.getVoiceApiKey();
    // Keep legacy boolean autoCleanMergedWorktrees and autoCleanWorktreeDays in sync.
    const merged: AppSettings = {
      ...defaults,
      ...saved,
      hasTunnelToken: Boolean(tunnelToken),
      hasVoiceApiKey: Boolean(voiceApiKey),
    };
    if (saved.autoCleanWorktreeDays === undefined && saved.autoCleanMergedWorktrees === false) {
      merged.autoCleanWorktreeDays = 0;
    } else if (typeof saved.autoCleanWorktreeDays === "number") {
      merged.autoCleanMergedWorktrees = saved.autoCleanWorktreeDays > 0;
    }
    if (merged.voiceRecordMode !== "chunked" && merged.voiceRecordMode !== "limit") {
      merged.voiceRecordMode = "unlimited";
    }
    const rawSeg = Number(merged.voiceSegmentSeconds);
    merged.voiceSegmentSeconds = Number.isFinite(rawSeg) ? Math.min(600, Math.max(5, Math.round(rawSeg))) : 60;
    return merged;
  }

  updateAppSettings(
    patch: Partial<AppSettings> & { tunnelToken?: string | null; voiceApiKey?: string | null },
  ): AppSettings {
    if (typeof patch.tunnelToken === "string") {
      this.setTunnelToken(patch.tunnelToken);
    } else if (patch.tunnelToken === null) {
      this.setTunnelToken("");
    }
    if (typeof patch.voiceApiKey === "string") {
      this.setVoiceApiKey(patch.voiceApiKey);
    } else if (patch.voiceApiKey === null) {
      this.setVoiceApiKey("");
    }
    const current = this.getKv<Partial<AppSettings>>("appSettings", {});
    const {
      hasTunnelToken: _ignored,
      tunnelToken: _tok,
      hasVoiceApiKey: _ignoredVoice,
      voiceApiKey: _vkey,
      ...rest
    } = patch;
    const synced: Partial<AppSettings> = { ...rest };
    if (typeof rest.autoCleanWorktreeDays === "number") {
      synced.autoCleanMergedWorktrees = rest.autoCleanWorktreeDays > 0;
    } else if (typeof rest.autoCleanMergedWorktrees === "boolean") {
      const currentDays = typeof current.autoCleanWorktreeDays === "number" ? current.autoCleanWorktreeDays : 7;
      synced.autoCleanWorktreeDays = rest.autoCleanMergedWorktrees ? (currentDays > 0 ? currentDays : 7) : 0;
    }
    if (typeof rest.voiceRecordMode === "string") {
      synced.voiceRecordMode =
        rest.voiceRecordMode === "chunked" || rest.voiceRecordMode === "limit"
          ? rest.voiceRecordMode
          : "unlimited";
    }
    if (typeof rest.voiceSegmentSeconds === "number" && Number.isFinite(rest.voiceSegmentSeconds)) {
      synced.voiceSegmentSeconds = Math.min(600, Math.max(5, Math.round(rest.voiceSegmentSeconds)));
    }
    this.setKv("appSettings", { ...current, ...synced });
    return this.getAppSettings();
  }

  // -------------------- Custom MCP Servers --------------------

  getCustomMcpServers(): CustomMcpServerConfig[] {
    return this.getKv<CustomMcpServerConfig[]>("customMcpServers", []);
  }

  upsertCustomMcpServer(server: CustomMcpServerConfig): CustomMcpServerConfig[] {
    const name = server.name.trim();
    if (!name || name === "tavcode") {
      throw new Error("Invalid MCP server name");
    }
    const list = this.getCustomMcpServers().filter((s) => s.name !== name);
    list.push({ ...server, name, enabled: server.enabled !== false });
    this.setKv("customMcpServers", list);
    return list;
  }

  removeCustomMcpServer(name: string): CustomMcpServerConfig[] {
    const list = this.getCustomMcpServers().filter((s) => s.name !== name.trim());
    this.setKv("customMcpServers", list);
    return list;
  }

  // -------------------- Scheduled Tasks --------------------

  createScheduledTask(input: {
    threadId: string;
    prompt: string;
    runAt: string;
    cron?: string | null;
    maxRuns?: number | null;
  }): ScheduledTaskRecord {
    const id = `sch_${crypto.randomBytes(5).toString("hex")}`;
    const createdAt = nowIso();
    this.db
      .prepare(
        `INSERT INTO scheduled_tasks (id, thread_id, prompt, run_at, cron, max_runs, runs, active, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 0, 1, ?)`,
      )
      .run(
        id,
        input.threadId,
        input.prompt,
        input.runAt,
        input.cron ?? null,
        input.maxRuns ?? null,
        createdAt,
      );
    return this.getScheduledTask(id)!;
  }

  getScheduledTask(id: string): ScheduledTaskRecord | null {
    const row = this.db.prepare("SELECT * FROM scheduled_tasks WHERE id = ?").get(id) as
      | Record<string, unknown>
      | undefined;
    return row ? this.mapScheduledTask(row) : null;
  }

  listScheduledTasks(threadId?: string, activeOnly = true): ScheduledTaskRecord[] {
    const clauses: string[] = [];
    const params: Array<string | number> = [];
    if (threadId) {
      clauses.push("thread_id = ?");
      params.push(threadId);
    }
    if (activeOnly) {
      clauses.push("active = 1");
    }
    const where = clauses.length ? `WHERE ${clauses.join(" AND ")}` : "";
    const rows = this.db
      .prepare(`SELECT * FROM scheduled_tasks ${where} ORDER BY run_at ASC`)
      .all(...params) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapScheduledTask(r));
  }

  listDueScheduledTasks(nowIsoStr = nowIso()): ScheduledTaskRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM scheduled_tasks WHERE active = 1 AND run_at <= ? ORDER BY run_at ASC")
      .all(nowIsoStr) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapScheduledTask(r));
  }

  markScheduledTaskRun(id: string, nextRunAt: string | null): ScheduledTaskRecord | null {
    const existing = this.getScheduledTask(id);
    if (!existing) return null;
    const runs = existing.runs + 1;
    const exhausted = existing.maxRuns !== null && existing.maxRuns !== undefined && runs >= existing.maxRuns;
    const active = !exhausted && Boolean(nextRunAt);
    const ts = nowIso();
    this.db
      .prepare(
        `UPDATE scheduled_tasks SET runs = ?, last_run_at = ?, run_at = ?, active = ? WHERE id = ?`,
      )
      .run(runs, ts, nextRunAt ?? existing.runAt, active ? 1 : 0, id);
    return this.getScheduledTask(id);
  }

  cancelScheduledTask(id: string): boolean {
    const res = this.db.prepare("UPDATE scheduled_tasks SET active = 0 WHERE id = ? AND active = 1").run(id);
    return res.changes > 0;
  }

  private mapScheduledTask(row: Record<string, unknown>): ScheduledTaskRecord {
    return {
      id: String(row.id),
      threadId: String(row.thread_id),
      prompt: String(row.prompt),
      runAt: String(row.run_at),
      cron: row.cron ? String(row.cron) : null,
      maxRuns: row.max_runs === null || row.max_runs === undefined ? null : Number(row.max_runs),
      runs: Number(row.runs || 0),
      active: Boolean(row.active),
      createdAt: String(row.created_at),
      lastRunAt: row.last_run_at ? String(row.last_run_at) : null,
    };
  }

  // -------------------- Projects --------------------

  listProjects(): Project[] {
    const rows = this.db
      .prepare("SELECT * FROM projects ORDER BY updated_at DESC")
      .all() as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapProject(r));
  }

  getProject(id: string): Project | null {
    const row = this.db.prepare("SELECT * FROM projects WHERE id = ?").get(id) as
      | Record<string, unknown>
      | undefined;
    return row ? this.mapProject(row) : null;
  }

  findProjectByPath(projectPath: string): Project | null {
    const normalized = path.resolve(projectPath);
    const rows = this.db.prepare("SELECT * FROM projects").all() as Array<Record<string, unknown>>;
    for (const r of rows) {
      if (path.resolve(String(r.path)).toLowerCase() === normalized.toLowerCase()) {
        return this.mapProject(r);
      }
    }
    return null;
  }

  ensureProjectForCwd(environmentId: string, cwd: string): Project {
    const existing = this.findProjectByPath(cwd);
    if (existing) return existing;
    const base = path.basename(path.resolve(cwd)) || "project";
    return this.createProject({
      environmentId,
      name: base,
      path: path.resolve(cwd),
    });
  }

  createProject(input: CreateProjectInput): Project {
    const id = `prj_${crypto.randomBytes(5).toString("hex")}`;
    const ts = nowIso();
    const monogram = (input.monogram || deriveBadge(input.name)).slice(0, 2).toUpperCase();
    this.db
      .prepare(
        `INSERT INTO projects (id, environment_id, name, monogram, path, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)`,
      )
      .run(id, input.environmentId, input.name, monogram, path.resolve(input.path), ts, ts);
    return this.getProject(id)!;
  }

  private mapProject(row: Record<string, unknown>): Project {
    return {
      id: String(row.id),
      environmentId: String(row.environment_id),
      name: String(row.name),
      monogram: String(row.monogram),
      path: String(row.path),
      createdAt: String(row.created_at),
      updatedAt: String(row.updated_at),
    };
  }

  // -------------------- Provider Instances --------------------

  listProviderInstances(): ProviderInstance[] {
    const rows = this.db
      .prepare("SELECT * FROM provider_instances ORDER BY created_at ASC")
      .all() as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapProviderInstance(r));
  }

  getProviderInstance(idOrName: string): ProviderInstance | null {
    const row = this.db
      .prepare("SELECT * FROM provider_instances WHERE id = ? OR lower(name) = lower(?)")
      .get(idOrName, idOrName) as Record<string, unknown> | undefined;
    return row ? this.mapProviderInstance(row) : null;
  }

  createProviderInstance(input: {
    id?: string;
    name: string;
    displayName?: string;
    badge?: string;
    driver: DriverKind;
    configMode: ConfigMode;
    shareHostConfig?: boolean;
    enabled?: boolean;
    showInUsage?: boolean;
    configDir?: string;
    accountDir?: string;
    command?: string;
    launchArgs?: string[];
    env?: Record<string, string>;
    defaultModel?: string;
    models?: ProviderModelInfo[];
    accountEmail?: string;
    planLabel?: string;
    cliVersion?: string;
    signedIn?: boolean;
  }): ProviderInstance {
    const name = normalizeInstanceName(input.name);
    if (!name) throw new Error("Instance name cannot be empty");
    const existing = this.db
      .prepare("SELECT id FROM provider_instances WHERE lower(name) = lower(?)")
      .get(name) as { id: string } | undefined;
    if (existing) {
      throw new Error(`Provider instance name "${name}" already exists`);
    }

    const id = input.id ?? `inst_${crypto.randomBytes(5).toString("hex")}`;
    const displayName = (input.displayName ?? name).trim() || name;
    const badge = (input.badge ?? deriveBadge(displayName)).toUpperCase().slice(0, 3);
    const models = input.models ?? [];
    const defaultModel = input.defaultModel ?? models[0]?.id;
    const ts = nowIso();

    this.db
      .prepare(
        `INSERT INTO provider_instances (
          id, name, display_name, badge, driver, enabled, show_in_usage,
          config_mode, share_host_config, config_dir, account_dir, command, launch_args_json,
          env_json, default_model, models_json, account_email, plan_label,
          cli_version, signed_in, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .run(
        id,
        name,
        displayName,
        badge,
        input.driver,
        input.enabled === false ? 0 : 1,
        input.showInUsage === false ? 0 : 1,
        input.configMode,
        input.shareHostConfig === false ? 0 : 1,
        input.configDir ?? null,
        input.accountDir ?? null,
        input.command ?? null,
        input.launchArgs ? JSON.stringify(input.launchArgs) : null,
        input.env ? JSON.stringify(input.env) : null,
        defaultModel ?? null,
        JSON.stringify(models),
        input.accountEmail ?? null,
        input.planLabel ?? null,
        input.cliVersion ?? null,
        typeof input.signedIn === "boolean" ? (input.signedIn ? 1 : 0) : null,
        ts,
        ts,
      );

    return this.getProviderInstance(id)!;
  }

  updateProviderInstance(
    id: string,
    patch: Partial<{
      name: string;
      displayName: string;
      badge: string;
      enabled: boolean;
      showInUsage: boolean;
      configMode: ConfigMode;
      shareHostConfig: boolean;
      configDir: string | null;
      accountDir: string | null;
      command: string | null;
      launchArgs: string[] | null;
      env: Record<string, string> | null;
      defaultModel: string | null;
      models: ProviderModelInfo[] | null;
      accountEmail: string | null;
      planLabel: string | null;
      cliVersion: string | null;
      signedIn: boolean | null;
    }>,
  ): ProviderInstance | null {
    const existing = this.getProviderInstance(id);
    if (!existing) return null;

    let nextName = existing.name;
    if (patch.name !== undefined) {
      const norm = normalizeInstanceName(patch.name);
      if (!norm) throw new Error("Instance name cannot be empty");
      const conflict = this.db
        .prepare("SELECT id FROM provider_instances WHERE lower(name) = lower(?) AND id != ?")
        .get(norm, existing.id) as { id: string } | undefined;
      if (conflict) throw new Error(`Provider instance name "${norm}" already exists`);
      nextName = norm;
    }

    const ts = nowIso();
    this.db
      .prepare(
        `UPDATE provider_instances SET
          name = ?,
          display_name = ?,
          badge = ?,
          enabled = ?,
          show_in_usage = ?,
          config_mode = ?,
          share_host_config = ?,
          config_dir = ?,
          account_dir = ?,
          command = ?,
          launch_args_json = ?,
          env_json = ?,
          default_model = ?,
          models_json = ?,
          account_email = ?,
          plan_label = ?,
          cli_version = ?,
          signed_in = ?,
          updated_at = ?
         WHERE id = ?`,
      )
      .run(
        nextName,
        patch.displayName ?? existing.displayName,
        patch.badge ? patch.badge.toUpperCase().slice(0, 3) : existing.badge,
        (patch.enabled ?? existing.enabled) ? 1 : 0,
        (patch.showInUsage ?? existing.showInUsage) ? 1 : 0,
        patch.configMode ?? existing.configMode,
        (patch.shareHostConfig ?? existing.shareHostConfig ?? true) ? 1 : 0,
        patch.configDir === undefined ? (existing.configDir ?? null) : patch.configDir,
        patch.accountDir === undefined ? (existing.accountDir ?? null) : patch.accountDir,
        patch.command === undefined ? (existing.command ?? null) : patch.command,
        patch.launchArgs === undefined
          ? (existing.launchArgs ? JSON.stringify(existing.launchArgs) : null)
          : (patch.launchArgs ? JSON.stringify(patch.launchArgs) : null),
        patch.env === undefined
          ? (existing.env ? JSON.stringify(existing.env) : null)
          : (patch.env ? JSON.stringify(patch.env) : null),
        patch.defaultModel === undefined ? (existing.defaultModel ?? null) : patch.defaultModel,
        patch.models === undefined
          ? (existing.models ? JSON.stringify(existing.models) : null)
          : (patch.models ? JSON.stringify(patch.models) : null),
        patch.accountEmail === undefined ? (existing.accountEmail ?? null) : patch.accountEmail,
        patch.planLabel === undefined ? (existing.planLabel ?? null) : patch.planLabel,
        patch.cliVersion === undefined ? (existing.cliVersion ?? null) : patch.cliVersion,
        patch.signedIn === undefined
          ? (typeof existing.signedIn === "boolean" ? (existing.signedIn ? 1 : 0) : null)
          : (patch.signedIn === null ? null : patch.signedIn ? 1 : 0),
        ts,
        existing.id,
      );

    return this.getProviderInstance(existing.id);
  }

  deleteProviderInstance(id: string): boolean {
    const res = this.db.prepare("DELETE FROM provider_instances WHERE id = ?").run(id);
    if (res.changes > 0) {
      this.db.prepare("DELETE FROM usage_snapshots WHERE provider_instance_id = ?").run(id);
      return true;
    }
    return false;
  }

  private mapProviderInstance(row: Record<string, unknown>): ProviderInstance {
    const driver = String(row.driver) as DriverKind;
    const cached = parseJson<ProviderModelInfo[]>(row.models_json,[]);
    // The original seed lists marked their first model as a favorite. ACP never sets that flag.
    const legacySeed=cached.length>1 && cached[0].favorite===true && cached.slice(1).every(m=>m.favorite===undefined);
    return {
      id: String(row.id),
      name: String(row.name),
      displayName: String(row.display_name),
      badge: String(row.badge),
      driver,
      enabled: Boolean(row.enabled),
      showInUsage: Boolean(row.show_in_usage),
      configMode: String(row.config_mode) as ConfigMode,
      shareHostConfig: row.share_host_config === null || row.share_host_config === undefined ? true : Boolean(row.share_host_config),
      configDir: row.config_dir ? String(row.config_dir) : undefined,
      accountDir: row.account_dir ? String(row.account_dir) : undefined,
      command: row.command ? String(row.command) : undefined,
      launchArgs: row.launch_args_json ? parseJson<string[]>(row.launch_args_json, []) : undefined,
      env: row.env_json ? parseJson<Record<string, string>>(row.env_json, {}) : undefined,
      defaultModel: row.default_model && !(legacySeed && cached[0].id===row.default_model) ? String(row.default_model) : undefined,
      models:legacySeed?[]:cached,
      accountEmail: row.account_email ? String(row.account_email) : undefined,
      planLabel: row.plan_label ? String(row.plan_label) : undefined,
      cliVersion: row.cli_version ? String(row.cli_version) : undefined,
      signedIn: row.signed_in === null || row.signed_in === undefined ? undefined : Boolean(row.signed_in),
      createdAt: String(row.created_at),
      updatedAt: String(row.updated_at),
    };
  }

  // -------------------- Threads --------------------

  createThread(input: CreateThreadRecordInput): Thread {
    let id = input.id;
    if (!id) {
      for (let i = 0; i < 10; i += 1) {
        const candidate = makeShortThreadId();
        const exists = this.db.prepare("SELECT 1 FROM threads WHERE id = ?").get(candidate);
        if (!exists) {
          id = candidate;
          break;
        }
      }
      if (!id) id = `thr_${crypto.randomBytes(6).toString("hex")}`;
    }

    const ts = nowIso();
    this.db
      .prepare(
        `INSERT INTO threads (
          id, environment_id, environment_name, project_id, project_name, project_monogram,
          parent_thread_id, title, cwd, worktree_path, branch, base_commit,
          provider_instance_id, provider_instance_name, provider_driver, provider_badge,
          model, thinking_level, runtime_mode, acp_session_id, status,
          unread, diff_added, diff_removed, active_subagents, total_subagents,
          context_used, context_max, created_at, updated_at, last_message_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, 0, 0, -1, 0, ?, ?, ?)`,
      )
      .run(
        id,
        input.environmentId,
        input.environmentName,
        input.projectId ?? null,
        input.projectName ?? null,
        input.projectMonogram ?? null,
        input.parentThreadId ?? null,
        input.title,
        input.cwd,
        input.worktreePath ?? null,
        input.branch ?? null,
        input.baseCommit ?? null,
        input.providerInstanceId,
        input.providerInstanceName,
        input.providerDriver,
        input.providerBadge,
        input.model,
        input.thinkingLevel,
        input.runtimeMode,
        input.acpSessionId ?? null,
        input.status ?? "idle",
        ts,
        ts,
        ts,
      );

    if (input.parentThreadId) {
      this.recomputeSubagentCounts(input.parentThreadId);
    }

    return this.getThread(id)!;
  }

  getThread(id: string): Thread | null {
    const row = this.db.prepare("SELECT * FROM threads WHERE id = ?").get(id) as
      | Record<string, unknown>
      | undefined;
    return row ? this.mapThread(row) : null;
  }

  listThreads(filter: ThreadListFilter = {}): Thread[] {
    const clauses: string[] = [];
    const params: Array<string | number | null> = [];
    if (filter.projectId) {
      clauses.push("project_id = ?");
      params.push(filter.projectId);
    }
    if (filter.environmentId) {
      clauses.push("environment_id = ?");
      params.push(filter.environmentId);
    }
    if (filter.status) {
      clauses.push("status = ?");
      params.push(filter.status);
    }
    if (filter.parentThreadId !== undefined) {
      if (filter.parentThreadId === null) {
        clauses.push("parent_thread_id IS NULL");
      } else {
        clauses.push("parent_thread_id = ?");
        params.push(filter.parentThreadId);
      }
    }
    const where = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
    const limit = filter.limit ? `LIMIT ${Math.max(1, Math.min(500, Math.floor(filter.limit)))}` : "";
    const rows = this.db
      .prepare(`SELECT * FROM threads ${where} ORDER BY last_message_at DESC, updated_at DESC ${limit}`)
      .all(...params) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapThread(r));
  }

  listAutoResumeThreads(): Thread[] {
    const rows = this.db.prepare("SELECT * FROM threads WHERE auto_resume_json IS NOT NULL")
      .all() as Array<Record<string, unknown>>;
    return rows.map(row => this.mapThread(row));
  }

  listChildThreads(parentThreadId: string): Thread[] {
    const rows = this.db
      .prepare("SELECT * FROM threads WHERE parent_thread_id = ? ORDER BY created_at ASC")
      .all(parentThreadId) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapThread(r));
  }

  updateThread(
    id: string,
    patch: Partial<{
      title: string;
      branch: string | null;
      baseCommit: string | null;
      worktreePath: string | null;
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
      autoResume: ThreadAutoResume | null;
      diffAdded: number;
      diffRemoved: number;
      activeSubagents: number;
      totalSubagents: number;
      contextUsed: number;
      contextMax: number;
      lastMessageAt: string;
    }>,
  ): Thread | null {
    const existing = this.getThread(id);
    if (!existing) return null;

    const ts = nowIso();
    this.db
      .prepare(
        `UPDATE threads SET
          title = ?,
          branch = ?,
          base_commit = ?,
          worktree_path = ?,
          provider_instance_id = ?,
          provider_instance_name = ?,
          provider_driver = ?,
          provider_badge = ?,
          model = ?,
          thinking_level = ?,
          runtime_mode = ?,
          acp_session_id = ?,
          status = ?,
          settled = ?,
          unread = ?,
          auto_resume_json = ?,
          diff_added = ?,
          diff_removed = ?,
          active_subagents = ?,
          total_subagents = ?,
          context_used = ?,
          context_max = ?,
          updated_at = ?,
          last_message_at = ?
         WHERE id = ?`,
      )
      .run(
        patch.title ?? existing.title,
        patch.branch === undefined ? existing.branch : patch.branch,
        patch.baseCommit === undefined ? (existing.baseCommit ?? null) : patch.baseCommit,
        patch.worktreePath === undefined ? existing.worktreePath : patch.worktreePath,
        patch.providerInstanceId ?? existing.providerInstanceId,
        patch.providerInstanceName ?? existing.providerInstanceName,
        patch.providerDriver ?? existing.providerDriver,
        patch.providerBadge ?? existing.providerBadge,
        patch.model ?? existing.model,
        patch.thinkingLevel ?? existing.thinkingLevel,
        patch.runtimeMode ?? existing.runtimeMode,
        patch.acpSessionId === undefined ? existing.acpSessionId : patch.acpSessionId,
        patch.status ?? existing.status,
        (patch.settled ?? existing.settled) ? 1 : 0,
        (patch.unread ?? existing.unread) ? 1 : 0,
        patch.autoResume === undefined
          ? existing.autoResume
            ? JSON.stringify(existing.autoResume)
            : null
          : patch.autoResume
            ? JSON.stringify(patch.autoResume)
            : null,
        patch.diffAdded ?? existing.diffAdded,
        patch.diffRemoved ?? existing.diffRemoved,
        patch.activeSubagents ?? existing.activeSubagents,
        patch.totalSubagents ?? existing.totalSubagents,
        patch.contextUsed ?? existing.contextUsed,
        patch.contextMax ?? existing.contextMax,
        ts,
        patch.lastMessageAt ?? existing.lastMessageAt,
        id,
      );

    if (existing.parentThreadId && patch.status !== undefined) {
      this.recomputeSubagentCounts(existing.parentThreadId);
    }

    return this.getThread(id);
  }

  recomputeSubagentCounts(parentThreadId: string): Thread | null {
    const row = this.db
      .prepare(
        `SELECT
          COUNT(*) AS total,
          SUM(CASE WHEN status IN ('running', 'waiting_subagent', 'needs_approval') THEN 1 ELSE 0 END) AS active
         FROM threads
         WHERE parent_thread_id = ?`,
      )
      .get(parentThreadId) as { total: number; active: number | null };
    return this.updateThread(parentThreadId, {
      totalSubagents: Number(row.total || 0),
      activeSubagents: Number(row.active || 0),
    });
  }

  deleteThread(id: string): boolean {
    const existing = this.getThread(id);
    if (!existing) return false;
    const res = this.db.prepare("DELETE FROM threads WHERE id = ?").run(id);
    if (existing.parentThreadId) {
      this.recomputeSubagentCounts(existing.parentThreadId);
    }
    return res.changes > 0;
  }

  private mapThread(row: Record<string, unknown>): Thread {
    return {
      id: String(row.id),
      environmentId: String(row.environment_id),
      environmentName: String(row.environment_name),
      projectId: row.project_id ? String(row.project_id) : null,
      projectName: row.project_name ? String(row.project_name) : null,
      projectMonogram: row.project_monogram ? String(row.project_monogram) : null,
      parentThreadId: row.parent_thread_id ? String(row.parent_thread_id) : null,
      title: String(row.title),
      cwd: String(row.cwd),
      worktreePath: row.worktree_path ? String(row.worktree_path) : null,
      branch: row.branch ? String(row.branch) : null,
      baseCommit: row.base_commit ? String(row.base_commit) : null,
      providerInstanceId: String(row.provider_instance_id),
      providerInstanceName: String(row.provider_instance_name),
      providerDriver: String(row.provider_driver) as DriverKind,
      providerBadge: String(row.provider_badge),
      model: String(row.model),
      thinkingLevel: String(row.thinking_level) as ThinkingLevel,
      runtimeMode: String(row.runtime_mode) as RuntimeMode,
      acpSessionId: row.acp_session_id ? String(row.acp_session_id) : null,
      status: String(row.status) as ThreadStatus,
      settled: Boolean(row.settled),
      unread: Boolean(row.unread),
      autoResume: row.auto_resume_json ? parseJson<ThreadAutoResume | null>(row.auto_resume_json, null) : null,
      diffAdded: Number(row.diff_added || 0),
      diffRemoved: Number(row.diff_removed || 0),
      activeSubagents: Number(row.active_subagents || 0),
      totalSubagents: Number(row.total_subagents || 0),
      contextUsed: Number(row.context_used ?? -1),
      contextMax: Number(row.context_max ?? 0),
      createdAt: String(row.created_at),
      updatedAt: String(row.updated_at),
      lastMessageAt: String(row.last_message_at),
    };
  }

  // -------------------- Events --------------------

  appendEvent(
    threadId: string,
    kind: ThreadEventKind,
    payload: Record<string, unknown>,
    explicitId?: string,
  ): ThreadEvent {
    const id = explicitId || `evt_${crypto.randomBytes(6).toString("hex")}`;
    const createdAt = nowIso();
    const res = this.db
      .prepare(
        `INSERT INTO events (id, thread_id, kind, payload_json, created_at)
         VALUES (?, ?, ?, ?, ?)`,
      )
      .run(id, threadId, kind, JSON.stringify(payload), createdAt);
    const seq = Number(res.lastInsertRowid);

    if (kind === "user_message" || kind === "assistant_message") {
      this.db
        .prepare("UPDATE threads SET last_message_at = ?, updated_at = ? WHERE id = ?")
        .run(createdAt, createdAt, threadId);
    }

    return { seq, id, threadId, kind, payload, createdAt };
  }

  updateEventPayload(eventId: string, payload: Record<string, unknown>): boolean {
    const res = this.db
      .prepare("UPDATE events SET payload_json = ? WHERE id = ?")
      .run(JSON.stringify(payload), eventId);
    return res.changes > 0;
  }

  getTotalEventCount(): number {
    const row = this.db.prepare("SELECT COUNT(*) AS cnt FROM events").get() as { cnt: number };
    return Number(row.cnt || 0);
  }

  getDbFileSizes(): { dbBytes: number; walBytes: number } {
    const statSize = (p: string) => {
      try {
        return fs.statSync(p).size;
      } catch {
        return 0;
      }
    };
    return {
      dbBytes: statSize(this.dbPath),
      walBytes: statSize(`${this.dbPath}-wal`),
    };
  }

  getFreelistBytes(): number {
    return getDatabaseFreelistBytes(this.db);
  }

  getLatestEventSeq(threadId: string): number {
    const row = this.db
      .prepare("SELECT MAX(seq) AS max_seq FROM events WHERE thread_id = ?")
      .get(threadId) as { max_seq: number | null } | undefined;
    return Number(row?.max_seq || 0);
  }

  compactThreadTurn(
    threadId: string,
    fromSeq: number,
    compactTools = true,
  ): CompactionCounts {
    return compactThreadEventsInDb(this.db, threadId, { fromSeq, compactTools });
  }

  compactThreadEventsBefore(
    threadId: string,
    beforeSeq: number,
    compactTools = true,
  ): CompactionCounts {
    if (beforeSeq <= 0) return { eventsRemoved: 0, eventsCompacted: 0, imagesStripped: 0 };
    return compactThreadEventsInDb(this.db, threadId, { fromSeq: 0, beforeSeq, compactTools });
  }

  compactAll(options: { excludeThreadIds?: Set<string>; vacuum?: boolean; compactTools?: boolean } = {}): DatabaseCompactionReport {
    const report = compactFullDatabase(this.db, this.dbPath, options);
    this.setKv("lastCompactedAt", nowIso());
    this.setKv("dbCompactionVersion", DB_COMPACTION_TARGET_VERSION);
    return report;
  }

  runVersionMigrationIfNeeded(): { ran: boolean; report?: DatabaseCompactionReport } {
    const current = this.getKv<string | null>("dbCompactionVersion", null);
    if (current && compareSemver(current, DB_COMPACTION_TARGET_VERSION) >= 0) {
      return { ran: false };
    }
    if (this.getTotalEventCount() === 0) {
      this.setKv("dbCompactionVersion", DB_COMPACTION_TARGET_VERSION);
      return { ran: false };
    }
    const report = this.compactAll({ vacuum: true, compactTools: true });
    return { ran: true, report };
  }

  vacuumIfFragmented(minFreelistBytes = 5 * 1024 * 1024): boolean {
    try {
      this.db.exec("PRAGMA wal_checkpoint(PASSIVE);");
      if (this.getFreelistBytes() < minFreelistBytes) return false;
      this.db.exec("VACUUM;");
      this.db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
      this.db.exec("PRAGMA optimize;");
      return true;
    } catch {
      return false;
    }
  }

  // Cut only at user turns so streamed replies and tool updates stay together.
  getThreadPage(threadId: string, before = Number.MAX_SAFE_INTEGER) {
    const initial = before === Number.MAX_SAFE_INTEGER;
    const size = initial ? 4 : 8;
    const index = this.db.prepare(`
      SELECT seq, id, thread_id, kind, created_at,
        CASE WHEN kind='user_message' THEN json_object(
          'content', substr(json_extract(payload_json,'$.content'),1,90),
          'pending', json_extract(payload_json,'$.pending'))
        ELSE payload_json END AS payload_json
      FROM events WHERE thread_id=? AND seq<? AND (
        (kind='user_message' AND coalesce(json_extract(payload_json,'$.source'),'') != 'subagent')
        OR (kind='status_change' AND (json_extract(payload_json,'$.messageId') IS NOT NULL
          OR json_extract(payload_json,'$.status')='commands'))
        OR kind IN ('form_request','form_resolved','approval_request','approval_resolved','secret_request','secret_resolved')
      ) ORDER BY seq`).all(threadId, before);
    const turns: ThreadEvent[] = [];
    const pending = new Set<string>();
    const boundaries: number[] = [];
    let commands: ThreadEvent | undefined;
    for (const row of index) {
      const event = this.mapEvent(row);
      const {kind, payload, seq} = event;
      if (kind === "user_message") {
        if (!pending.size) boundaries.push(seq);
        turns.push(event);
        if (payload.pending) pending.add(event.id);
      } else if (kind === "status_change") {
        if (payload.status === "commands") commands = event;
        if (payload.messageId) {
          pending.delete(String(payload.messageId));
          if (payload.status === "withdrawn") {
            const i = turns.findIndex(t => t.id === payload.messageId);
            if (i >= 0) turns.splice(i, 1);
          }
        }
      } else if (kind.endsWith("_request")) pending.add(String(payload.requestId));
      else pending.delete(String(payload.requestId));
    }
    // Never split a queued message or interactive request from its resolution.
    const cutoff = turns.at(-size)?.seq ?? 0;
    const start = turns.length > size ? boundaries.reverse().find(seq => seq <= cutoff) ?? 0 : 0;
    const rows = this.db.prepare(`SELECT seq,id,thread_id,kind,payload_json,created_at FROM events
      WHERE thread_id=? AND seq>=? AND seq<? ORDER BY seq`).all(threadId, start, before);
    const events = this.historyRows(rows);
    return { events, before: start, turns: initial ? turns.filter(t => t.seq < start) : [],
      commands: initial && commands && commands.seq < start ? commands : undefined };
  }

  getThreadEvents(
    threadId: string,
    options: { afterSeq?: number; limit?: number; offset?: number } = {},
  ): ThreadEvent[] {
    const afterSeq = options.afterSeq ?? 0;
    const limit = Math.max(1, Math.min(2000, Math.floor(options.limit ?? 500)));
    const offset = Math.max(0, Math.floor(options.offset ?? 0));
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE thread_id = ? AND seq > ?
         ORDER BY seq ASC
         LIMIT ? OFFSET ?`,
      )
      .all(threadId, afterSeq, limit, offset) as Array<Record<string, unknown>>;
    return this.historyRows(rows);
  }

  private historyRows(rows: Record<string, unknown>[]) {
    const events = rows.map((r) => this.mapEvent(r));
    // Older Codex sessions stored both fallback text and the native form.
    for (const [i, form] of events.entries()) {
      if (form.kind !== "form_request" || !form.payload.async || form.payload.replacesChunk) continue;
      const before = events[i - 1], after = events[i + 1];
      if (before?.kind === "assistant_delta" && after?.kind === "assistant_message" &&
          before.payload.text === after.payload.content && Array.isArray(form.payload.fields) &&
          form.payload.fields.some(field => String(before.payload.text).includes(field.title))) {
        form.payload.replacesChunk = before.id;
        after.kind = "status_change";
        after.payload = { status: "form_displayed" };
      }
    }
    return events;
  }

  getRecentThreadEvents(threadId: string, limit = 20): ThreadEvent[] {
    const safeLimit = Math.max(1, Math.min(500, Math.floor(limit)));
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE thread_id = ?
         ORDER BY seq DESC
         LIMIT ?`,
      )
      .all(threadId, safeLimit) as Array<Record<string, unknown>>;
    return rows.reverse().map((r) => this.mapEvent(r));
  }

  getFilteredThreadEvents(
    threadId: string,
    options: {
      afterSeq?: number;
      limit?: number;
      offset?: number;
      includeTools?: boolean;
      includeThinking?: boolean;
      includeCommands?: boolean;
    } = {},
  ): ThreadEvent[] {
    const afterSeq = options.afterSeq ?? 0;
    const limit = Math.max(1, Math.min(500, Math.floor(options.limit ?? 30)));
    const offset = Math.max(0, Math.floor(options.offset ?? 0));
    const clauses = ["thread_id = ?", "seq > ?", "kind != 'assistant_delta'"];
    if (!options.includeTools) {
      clauses.push("kind NOT IN ('tool_call', 'tool_update', 'plan')");
    }
    if (!options.includeThinking) {
      clauses.push("kind != 'thinking_delta'");
    }
    if (!options.includeCommands) {
      clauses.push("NOT (kind = 'status_change' AND json_extract(payload_json, '$.status') = 'commands')");
    }
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE ${clauses.join(" AND ")}
         ORDER BY seq ASC
         LIMIT ? OFFSET ?`,
      )
      .all(threadId, afterSeq, limit, offset) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapEvent(r));
  }

  getRecentFilteredThreadEvents(
    threadId: string,
    options: {
      limit?: number;
      includeTools?: boolean;
      includeThinking?: boolean;
      includeCommands?: boolean;
    } = {},
  ): ThreadEvent[] {
    const limit = Math.max(1, Math.min(200, Math.floor(options.limit ?? 20)));
    const clauses = ["thread_id = ?", "kind != 'assistant_delta'"];
    if (!options.includeTools) {
      clauses.push("kind NOT IN ('tool_call', 'tool_update', 'plan')");
    }
    if (!options.includeThinking) {
      clauses.push("kind != 'thinking_delta'");
    }
    if (!options.includeCommands) {
      clauses.push("NOT (kind = 'status_change' AND json_extract(payload_json, '$.status') = 'commands')");
    }
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE ${clauses.join(" AND ")}
         ORDER BY seq DESC
         LIMIT ?`,
      )
      .all(threadId, limit) as Array<Record<string, unknown>>;
    return rows.reverse().map((r) => this.mapEvent(r));
  }

  getLatestThreadEventByKinds(threadId: string, kinds: string[]): ThreadEvent | null {
    if (!kinds.length) return null;
    const placeholders = kinds.map(() => "?").join(",");
    const row = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE thread_id = ? AND kind IN (${placeholders})
         ORDER BY seq DESC
         LIMIT 1`,
      )
      .get(threadId, ...kinds) as Record<string, unknown> | undefined;
    return row ? this.mapEvent(row) : null;
  }

  getMessageFileEvent(threadId: string, id: string) {
    const row = this.db.prepare("SELECT * FROM events WHERE thread_id = ? AND id = ? AND kind IN ('assistant_message','user_message','tool_call','tool_update')")
      .get(threadId, id) as Record<string, unknown> | undefined;
    return row && this.mapEvent(row);
  }

  countThreadEvents(threadId: string): number {
    const row = this.db
      .prepare("SELECT COUNT(*) AS cnt FROM events WHERE thread_id = ?")
      .get(threadId) as { cnt: number };
    return Number(row.cnt || 0);
  }

  searchThreadEvents(threadId: string, query: string, limit = 30): ThreadEvent[] {
    const q = query.trim();
    if (!q) return [];
    const safeLimit = Math.max(1, Math.min(100, Math.floor(limit)));
    const pattern = `%${q.replace(/[%_]/g, "\\$&")}%`;
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE thread_id = ? AND payload_json LIKE ? ESCAPE '\\'
         ORDER BY seq DESC
         LIMIT ?`,
      )
      .all(threadId, pattern, safeLimit) as Array<Record<string, unknown>>;
    return rows.reverse().map((r) => this.mapEvent(r));
  }

  searchThreadsByContent(
    query: string,
    limit = 60,
  ): Array<{ threadId: string; snippet: string; matchCount: number }> {
    const q = query.trim();
    if (!q) return [];
    const lowerQ = q.toLowerCase();
    const safeLimit = Math.max(1, Math.min(200, Math.floor(limit)));
    const pattern = `%${q.replace(/[%_]/g, "\\$&")}%`;
    const rows = this.db
      .prepare(
        `SELECT thread_id, kind, payload_json
         FROM events
         WHERE kind IN ('user_message', 'assistant_message', 'tool_call', 'error', 'system_notice')
           AND payload_json LIKE ? ESCAPE '\\'
         ORDER BY seq DESC
         LIMIT 500`,
      )
      .all(pattern) as Array<{ thread_id: string; kind: string; payload_json: string }>;

    const extractReadable = (kind: string, payloadJson: string): string => {
      try {
        const p = JSON.parse(payloadJson) as Record<string, unknown>;
        if (typeof p.content === "string" && p.content) return p.content;
        if (typeof p.text === "string" && p.text) return p.text;
        if (typeof p.message === "string" && p.message) return p.message;
        if (kind === "tool_call") {
          const parts = [p.title, p.command, p.output].filter((v): v is string => typeof v === "string" && v.length > 0);
          return parts.join(" ");
        }
        return "";
      } catch {
        return "";
      }
    };

    const makeSnippet = (text: string): string => {
      const clean = text.replace(/\s+/g, " ").trim();
      const idx = clean.toLowerCase().indexOf(lowerQ);
      if (idx < 0) return clean.slice(0, 96);
      const start = Math.max(0, idx - 28);
      const end = Math.min(clean.length, idx + q.length + 56);
      return `${start > 0 ? "…" : ""}${clean.slice(start, end)}${end < clean.length ? "…" : ""}`;
    };

    const byThread = new Map<string, { threadId: string; snippet: string; matchCount: number }>();
    for (const row of rows) {
      const text = extractReadable(row.kind, row.payload_json);
      if (!text || !text.toLowerCase().includes(lowerQ)) continue;
      const existing = byThread.get(row.thread_id);
      if (existing) {
        existing.matchCount += 1;
      } else if (byThread.size < safeLimit) {
        byThread.set(row.thread_id, {
          threadId: row.thread_id,
          snippet: makeSnippet(text),
          matchCount: 1,
        });
      }
    }
    return Array.from(byThread.values());
  }

  getEventsSince(afterSeq: number, threadIds?: string[]): ThreadEvent[] {
    if (threadIds && threadIds.length === 0) return [];
    if (threadIds && threadIds.length > 0) {
      const placeholders = threadIds.map(() => "?").join(",");
      const rows = this.db
        .prepare(
          `SELECT seq, id, thread_id, kind, payload_json, created_at
           FROM events
           WHERE seq > ? AND thread_id IN (${placeholders})
           ORDER BY seq ASC
           LIMIT 2000`,
        )
        .all(afterSeq, ...threadIds) as Array<Record<string, unknown>>;
      return rows.map((r) => this.mapEvent(r));
    }
    const rows = this.db
      .prepare(
        `SELECT seq, id, thread_id, kind, payload_json, created_at
         FROM events
         WHERE seq > ?
         ORDER BY seq ASC
         LIMIT 2000`,
      )
      .all(afterSeq) as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapEvent(r));
  }

  getThreadSummaryStats(threadId: string): {
    totalEvents: number;
    userMessages: number;
    assistantMessages: number;
    toolCalls: number;
    lastSeq: number;
  } {
    const row = this.db
      .prepare(
        `SELECT
          COUNT(*) AS total,
          SUM(CASE WHEN kind = 'user_message' THEN 1 ELSE 0 END) AS user_msgs,
          SUM(CASE WHEN kind = 'assistant_message' THEN 1 ELSE 0 END) AS assistant_msgs,
          SUM(CASE WHEN kind = 'tool_call' THEN 1 ELSE 0 END) AS tool_calls,
          COALESCE(MAX(seq), 0) AS last_seq
         FROM events
         WHERE thread_id = ?`,
      )
      .get(threadId) as Record<string, number | null>;
    return {
      totalEvents: Number(row.total || 0),
      userMessages: Number(row.user_msgs || 0),
      assistantMessages: Number(row.assistant_msgs || 0),
      toolCalls: Number(row.tool_calls || 0),
      lastSeq: Number(row.last_seq || 0),
    };
  }

  private mapEvent(row: Record<string, unknown>): ThreadEvent {
    return {
      seq: Number(row.seq),
      id: String(row.id),
      threadId: String(row.thread_id),
      kind: String(row.kind) as ThreadEventKind,
      payload: parseJson<Record<string, unknown>>(row.payload_json, {}),
      createdAt: String(row.created_at),
    };
  }

  // -------------------- Usage Snapshots --------------------

  listUsageSnapshots(): ProviderUsageSnapshot[] {
    const rows = this.db
      .prepare("SELECT * FROM usage_snapshots ORDER BY display_name ASC")
      .all() as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapUsageSnapshot(r));
  }

  upsertUsageSnapshot(snapshot: ProviderUsageSnapshot): void {
    this.db
      .prepare(
        `INSERT INTO usage_snapshots (
          provider_instance_id, environment_id, environment_name, provider_instance_name,
          driver, display_name, badge, available, reason, message, windows_json, checked_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(provider_instance_id) DO UPDATE SET
          environment_id = excluded.environment_id,
          environment_name = excluded.environment_name,
          provider_instance_name = excluded.provider_instance_name,
          driver = excluded.driver,
          display_name = excluded.display_name,
          badge = excluded.badge,
          available = excluded.available,
          reason = excluded.reason,
          message = excluded.message,
          windows_json = excluded.windows_json,
          checked_at = excluded.checked_at`,
      )
      .run(
        snapshot.providerInstanceId,
        snapshot.environmentId,
        snapshot.environmentName,
        snapshot.providerInstanceName,
        snapshot.driver,
        snapshot.displayName,
        snapshot.badge,
        snapshot.available ? 1 : 0,
        snapshot.reason ?? null,
        snapshot.message ?? null,
        JSON.stringify(snapshot.windows),
        snapshot.checkedAt,
      );
  }

  private mapUsageSnapshot(row: Record<string, unknown>): ProviderUsageSnapshot {
    return {
      environmentId: String(row.environment_id),
      environmentName: String(row.environment_name),
      providerInstanceId: String(row.provider_instance_id),
      providerInstanceName: String(row.provider_instance_name),
      driver: String(row.driver) as DriverKind,
      displayName: String(row.display_name),
      badge: String(row.badge),
      available: Boolean(row.available),
      reason: row.reason ? String(row.reason) : undefined,
      message: row.message ? String(row.message) : undefined,
      windows: parseJson(row.windows_json, []),
      checkedAt: String(row.checked_at),
    };
  }

  // -------------------- Tracked Processes --------------------

  listTrackedProcesses(): TrackedProcess[] {
    const rows = this.db
      .prepare("SELECT * FROM tracked_processes ORDER BY started_at DESC")
      .all() as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapTrackedProcess(r));
  }

  getTrackedProcess(id: string): TrackedProcess | null {
    const row = this.db.prepare("SELECT * FROM tracked_processes WHERE id = ?").get(id) as
      | Record<string, unknown>
      | undefined;
    return row ? this.mapTrackedProcess(row) : null;
  }

  upsertTrackedProcess(proc: TrackedProcess): void {
    this.db
      .prepare(
        `INSERT INTO tracked_processes (
          id, environment_id, environment_name, pid, creation_time, thread_id, thread_title,
          label, command_line, cwd, ports_json, memory_mb, started_at, status
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
          thread_id = excluded.thread_id,
          thread_title = excluded.thread_title,
          label = excluded.label,
          command_line = excluded.command_line,
          cwd = excluded.cwd,
          ports_json = excluded.ports_json,
          memory_mb = excluded.memory_mb,
          status = excluded.status`,
      )
      .run(
        proc.id,
        proc.environmentId,
        proc.environmentName,
        proc.pid,
        proc.creationTime,
        proc.threadId,
        proc.threadTitle,
        proc.label,
        proc.commandLine,
        proc.cwd,
        JSON.stringify(proc.ports),
        proc.memoryMb,
        proc.startedAt,
        proc.status,
      );
  }

  deleteTrackedProcess(id: string): boolean {
    const res = this.db.prepare("DELETE FROM tracked_processes WHERE id = ?").run(id);
    return res.changes > 0;
  }

  private mapTrackedProcess(row: Record<string, unknown>): TrackedProcess {
    return {
      id: String(row.id),
      environmentId: String(row.environment_id),
      environmentName: String(row.environment_name),
      pid: Number(row.pid),
      creationTime: String(row.creation_time),
      threadId: row.thread_id ? String(row.thread_id) : null,
      threadTitle: row.thread_title ? String(row.thread_title) : null,
      label: String(row.label),
      commandLine: String(row.command_line),
      cwd: row.cwd ? String(row.cwd) : null,
      ports: parseJson<number[]>(row.ports_json, []),
      memoryMb: row.memory_mb === null || row.memory_mb === undefined ? null : Number(row.memory_mb),
      startedAt: String(row.started_at),
      status: String(row.status) as TrackedProcess["status"],
    };
  }

  // -------------------- Peers --------------------

  listPeers(): StoredPeer[] {
    const rows = this.db
      .prepare("SELECT * FROM peers ORDER BY created_at ASC")
      .all() as Array<Record<string, unknown>>;
    return rows.map((r) => this.mapPeer(r));
  }

  getPeer(id: string): StoredPeer | null {
    const row = this.db.prepare("SELECT * FROM peers WHERE id = ?").get(id) as
      | Record<string, unknown>
      | undefined;
    return row ? this.mapPeer(row) : null;
  }

  upsertPeer(peer: {
    id: string;
    name: string;
    isLocal?: boolean;
    urls: string[];
    activeUrl?: string | null;
    status?: EnvironmentPeer["status"];
    version?: string | null;
    lastSeenAt?: string | null;
    tunnelHostname?: string | null;
    tunnelRunning?: boolean;
    token?: string | null;
  }): StoredPeer {
    const ts = nowIso();
    const existing = this.getPeer(peer.id);
    this.db
      .prepare(
        `INSERT INTO peers (
          id, name, is_local, urls_json, active_url, status, version, last_seen_at,
          tunnel_hostname, tunnel_running, token, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
          name = excluded.name,
          urls_json = excluded.urls_json,
          active_url = excluded.active_url,
          status = excluded.status,
          version = excluded.version,
          last_seen_at = excluded.last_seen_at,
          tunnel_hostname = excluded.tunnel_hostname,
          tunnel_running = excluded.tunnel_running,
          token = COALESCE(excluded.token, peers.token),
          updated_at = excluded.updated_at`,
      )
      .run(
        peer.id,
        peer.name,
        peer.isLocal ? 1 : 0,
        JSON.stringify(peer.urls),
        peer.activeUrl === undefined ? (existing?.activeUrl ?? null) : peer.activeUrl,
        peer.status ?? existing?.status ?? "offline",
        peer.version ?? existing?.version ?? null,
        peer.lastSeenAt ?? existing?.lastSeenAt ?? null,
        peer.tunnelHostname ?? existing?.tunnelHostname ?? null,
        (peer.tunnelRunning ?? existing?.tunnelRunning ?? false) ? 1 : 0,
        peer.token === undefined ? (existing?.token ?? null) : peer.token,
        existing?.createdAt ?? ts,
        ts,
      );
    return this.getPeer(peer.id)!;
  }

  deletePeer(id: string): boolean {
    const res = this.db.prepare("DELETE FROM peers WHERE id = ?").run(id);
    return res.changes > 0;
  }

  private mapPeer(row: Record<string, unknown>): StoredPeer {
    return {
      id: String(row.id),
      name: String(row.name),
      isLocal: Boolean(row.is_local),
      urls: parseJson<string[]>(row.urls_json, []),
      activeUrl: row.active_url ? String(row.active_url) : null,
      status: String(row.status) as EnvironmentPeer["status"],
      version: row.version ? String(row.version) : null,
      lastSeenAt: row.last_seen_at ? String(row.last_seen_at) : null,
      tunnelHostname: row.tunnel_hostname ? String(row.tunnel_hostname) : null,
      tunnelRunning: Boolean(row.tunnel_running),
      token: row.token ? String(row.token) : null,
      createdAt: String(row.created_at),
      updatedAt: String(row.updated_at),
    };
  }
}
