import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { AcpClient } from "../acp/client.js";
import { APP_VERSION, type ProviderInstance, type ProviderUsageSnapshot, type UsageWindow } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import type { InstanceManager } from "../instances/manager.js";
import { resolveBinaryOnPath, runCommand } from "../util/exec.js";

export interface UsageProbeEvents {
  onUsageUpdated?: (usage: ProviderUsageSnapshot[]) => void;
  onInstancesUpdated?: (instances: ProviderInstance[]) => void;
}

function makeBaseSnapshot(
  environmentId: string,
  environmentName: string,
  instance: ProviderInstance,
): ProviderUsageSnapshot {
  return {
    environmentId,
    environmentName,
    providerInstanceId: instance.id,
    providerInstanceName: instance.name,
    driver: instance.driver,
    displayName: instance.displayName,
    badge: instance.badge,
    available: false,
    windows: [],
    checkedAt: new Date().toISOString(),
  };
}

function classifyWindowKind(label: string): UsageWindow["kind"] {
  const lower = label.toLowerCase();
  if (
    lower.includes("5h") ||
    lower.includes("5-hour") ||
    lower.includes("session") ||
    lower.includes("hour")
  ) {
    return "session";
  }
  if (lower.includes("week") || lower.includes("7d")) return "weekly";
  if (lower.includes("month") || lower.includes("30d")) return "monthly";
  return "scoped";
}

function extractPercent(obj: Record<string, unknown>): number | null {
  for (const key of ["usedPercent", "used_percent", "percentUsed", "percent_used", "utilization"]) {
    const val = obj[key];
    if (typeof val === "number" && Number.isFinite(val)) {
      return val <= 1 && key === "utilization" ? Math.round(val * 1000) / 10 : Math.round(val * 10) / 10;
    }
  }
  for (const key of ["remainingFraction", "remaining_fraction", "remaining_ratio"]) {
    const val = obj[key];
    if (typeof val === "number" && Number.isFinite(val)) {
      return Math.round((1 - val) * 1000) / 10;
    }
  }
  return null;
}

export function parseAgyUsageJson(raw: string): UsageWindow[] {
  const parsed = JSON.parse(raw) as unknown;
  const windows: UsageWindow[] = [];

  const pushEntry = (entry: Record<string, unknown>, fallbackLabel: string, index: number) => {
    const label = String(
      entry.label ?? entry.name ?? entry.window ?? entry.bucket ?? entry.id ?? fallbackLabel,
    );
    const pct = extractPercent(entry);
    if (pct === null) return;
    const resetsAt =
      typeof entry.reset_time === "string"
        ? entry.reset_time
        : typeof entry.resetsAt === "string"
          ? entry.resetsAt
          : typeof entry.reset_at === "string"
            ? entry.reset_at
            : typeof entry.resets_at === "string"
              ? entry.resets_at
              : undefined;
    windows.push({
      id: String(entry.id ?? `${classifyWindowKind(label)}_${index}`),
      kind: classifyWindowKind(label),
      label,
      usedPercent: Math.max(0, Math.min(100, pct)),
      resetsAt,
    });
  };

  if (parsed && typeof parsed === "object") {
    const envelope = parsed as { command?: { data?: Record<string, unknown> } };
    const root = envelope.command?.data ?? (parsed as Record<string, unknown>);
    if (Array.isArray(root.groups)) {
      let i = 0;
      for (const group of root.groups) {
        if (!group || typeof group !== "object") continue;
        const g = group as Record<string, unknown>;
        const groupName = String(g.name ?? g.label ?? g.id ?? "Quota");
        if (Array.isArray(g.buckets)) {
          for (const bucket of g.buckets) {
            if (!bucket || typeof bucket !== "object") continue;
            const b = bucket as Record<string, unknown>;
            const bLabel = String(b.label ?? b.window ?? b.name ?? "");
            pushEntry({ ...b, label: [groupName, b.window ?? bLabel].join(" ").trim() }, groupName, i++);
          }
        } else {
          pushEntry(g, groupName, i++);
        }
      }
    } else if (Array.isArray(root.buckets)) {
      root.buckets.forEach((b, i) => {
        if (b && typeof b === "object") pushEntry(b as Record<string, unknown>, `Window ${i + 1}`, i);
      });
    } else if (Array.isArray(root.windows)) {
      root.windows.forEach((w, i) => {
        if (w && typeof w === "object") pushEntry(w as Record<string, unknown>, `Window ${i + 1}`, i);
      });
    }
  }
  return windows;
}

interface RateLimit {
  usedPercent?: number;
  windowDurationMins?: number;
  resetsAt?: number;
}
export function codexWindows(limits: Record<string, RateLimit | null>): UsageWindow[] {
  const windows: UsageWindow[] = [];
  for (const id of ["primary", "secondary"]) {
    const bucket = limits[id];
    if (!bucket || typeof bucket.usedPercent !== "number") continue;
    const minutes = bucket.windowDurationMins;
    const kind = minutes === 10080 ? "weekly" : minutes === 300 ? "session" : "scoped";
    windows.push({
      id,
      kind,
      label: kind === "scoped" ? (minutes ? minutes + " 分鐘" : id) : kind,
      usedPercent: Math.max(0, Math.min(100, bucket.usedPercent)),
      resetsAt: bucket.resetsAt ? new Date(bucket.resetsAt * 1000).toISOString() : undefined,
    });
  }
  return windows;
}

interface CodexLimits {
  limitId?: string | null;
  limitName?: string | null;
  primary?: RateLimit | null;
  secondary?: RateLimit | null;
}

/** The main Codex quota plus the separately metered ones, such as a single model's. */
export function codexQuotaWindows(result: {
  rateLimits?: CodexLimits | null;
  rateLimitsByLimitId?: Record<string, CodexLimits | null> | null;
}): UsageWindow[] {
  const pair = (limits: CodexLimits) =>
    codexWindows({ primary: limits.primary ?? null, secondary: limits.secondary ?? null });
  const main = result.rateLimits ?? {};
  const mainId = main.limitId || "codex";
  const windows = pair(main);
  for (const [id, limits] of Object.entries(result.rateLimitsByLimitId ?? {})) {
    if (id === mainId || !limits) continue;
    const name = limits.limitName?.trim() || id;
    for (const w of pair(limits)) {
      windows.push({ ...w, id: `${id}_${w.id}`, kind: "scoped", label: `${name} ${w.label}`, model: name });
    }
  }
  return windows;
}

interface ClaudeBucket {
  utilization?: number | null;
  utilization_precise?: number | null;
  resets_at?: string | null;
}

interface ClaudeLimit {
  kind?: string;
  percent?: number | null;
  resets_at?: string | null;
  scope?: { model?: { display_name?: string | null } | null } | null;
}

export function parseClaudeUsageJson(raw: unknown): UsageWindow[] {
  if (!raw || typeof raw !== "object") return [];
  const data = raw as Record<string, unknown>;
  const specs: Array<{ key: string; kind: UsageWindow["kind"]; label: string; model?: string }> = [
    { key: "five_hour", kind: "session", label: "5 小時" },
    { key: "seven_day", kind: "weekly", label: "每週" },
    { key: "seven_day_opus", kind: "scoped", label: "每週 Opus", model: "Opus" },
    { key: "seven_day_sonnet", kind: "scoped", label: "每週 Sonnet", model: "Sonnet" },
  ];
  const windows: UsageWindow[] = [];
  for (const spec of specs) {
    const bucket = data[spec.key] as ClaudeBucket | null | undefined;
    if (!bucket || typeof bucket !== "object") continue;
    const rawPct =
      typeof bucket.utilization_precise === "number" && Number.isFinite(bucket.utilization_precise)
        ? bucket.utilization_precise
        : typeof bucket.utilization === "number" && Number.isFinite(bucket.utilization)
          ? bucket.utilization
          : null;
    if (rawPct === null) continue;
    const pct = Math.round(rawPct * 10) / 10;
    windows.push({
      id: spec.key,
      kind: spec.kind,
      label: spec.label,
      usedPercent: Math.max(0, Math.min(100, pct)),
      resetsAt: typeof bucket.resets_at === "string" ? bucket.resets_at : undefined,
      model: spec.model,
    });
  }
  // Newer per-model quotas arrive in `limits`. `is_active` can be false on enforced ones.
  for (const entry of Array.isArray(data.limits) ? (data.limits as Array<ClaudeLimit | null>) : []) {
    if (entry?.kind !== "weekly_scoped") continue;
    const model = entry.scope?.model?.display_name?.trim();
    const pct = entry.percent;
    if (!model || /^all[\s_-]*models$/i.test(model) || typeof pct !== "number" || !Number.isFinite(pct)) continue;
    if (windows.some((w) => w.model?.toLowerCase() === model.toLowerCase())) continue;
    windows.push({
      id: `weekly_${model.toLowerCase().replace(/[^a-z0-9]+/g, "_")}`,
      kind: "scoped",
      label: `每週 ${model}`,
      usedPercent: Math.max(0, Math.min(100, Math.round(pct * 10) / 10)),
      resetsAt: entry.resets_at ?? undefined,
      model,
    });
  }
  return windows;
}

const CLAUDE_RATE_LIMITED = "Claude 額度查詢過於頻繁（429），稍後重試";
const DEFAULT_COOLDOWN_MS = 5 * 60_000;

/** When a rate-limited quota endpoint may be asked again. */
export function retryAfterMs(header: string | null, nowMs = Date.now()): number {
  const value = header?.trim() ?? "";
  const until = /^\d+$/.test(value) ? nowMs + Number(value) * 1000 : Date.parse(value);
  return until > nowMs ? until : nowMs + DEFAULT_COOLDOWN_MS;
}

async function readClaudeOAuthToken(env: NodeJS.ProcessEnv): Promise<string | null> {
  const configDir = env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), ".claude");
  const credPath = path.join(configDir, ".credentials.json");
  try {
    if (fs.existsSync(credPath)) {
      const parsed = JSON.parse(fs.readFileSync(credPath, "utf8")) as {
        claudeAiOauth?: { accessToken?: string };
      };
      const token = parsed.claudeAiOauth?.accessToken?.trim();
      if (token) return token;
    }
  } catch {
    // fall through
  }
  if (process.platform === "darwin") {
    const services = env.CLAUDE_CONFIG_DIR
      ? [
          `Claude Code-credentials-${crypto.createHash("sha256").update(configDir).digest("hex").slice(0, 8)}`,
        ]
      : ["Claude Code-credentials"];
    for (const service of services) {
      try {
        const res = await runCommand("security", ["find-generic-password", "-s", service, "-w"], {
          timeoutMs: 3000,
        });
        if (res.exitCode !== 0 || !res.stdout.trim()) continue;
        const parsed = JSON.parse(res.stdout.trim()) as {
          claudeAiOauth?: { accessToken?: string };
        };
        const token = parsed.claudeAiOauth?.accessToken?.trim();
        if (token) return token;
      } catch {
        // ignore keychain errors
      }
    }
  }
  return null;
}

export function parseAgyLoginEmail(raw: string): string | null {
  const match = raw.match(/Signed in as\s+([^\s(]+)/i);
  const email = match?.[1]?.trim();
  return email && email.includes("@") ? email : null;
}

export function parseClaudeAuthStatus(raw: string): {
  loggedIn: boolean | null;
  email: string | null;
  planLabel: string | null;
} {
  try {
    const data = JSON.parse(raw) as Record<string, unknown>;
    const loggedIn = typeof data.loggedIn === "boolean" ? data.loggedIn : null;
    const email = typeof data.email === "string" && data.email.trim() ? data.email.trim() : null;
    const planRaw =
      typeof data.subscriptionType === "string" && data.subscriptionType.trim()
        ? data.subscriptionType.trim()
        : typeof data.planTier === "string" && data.planTier.trim()
          ? data.planTier.trim()
          : null;
    return { loggedIn, email, planLabel: planRaw };
  } catch {
    return { loggedIn: null, email: null, planLabel: null };
  }
}

export function parseCodexAccount(raw: unknown): {
  email: string | null;
  planLabel: string | null;
} {
  if (!raw || typeof raw !== "object") return { email: null, planLabel: null };
  const obj = raw as Record<string, unknown>;
  const account =
    obj.account && typeof obj.account === "object"
      ? (obj.account as Record<string, unknown>)
      : obj;
  const email = typeof account.email === "string" && account.email.trim() ? account.email.trim() : null;
  const plan =
    typeof account.planType === "string" && account.planType.trim()
      ? account.planType.trim()
      : typeof account.plan_type === "string" && account.plan_type.trim()
        ? account.plan_type.trim()
        : null;
  return { email, planLabel: plan };
}

interface ProbeOutcome {
  snapshot: ProviderUsageSnapshot;
  accountEmail?: string | null;
  planLabel?: string | null;
}

interface LoginWatcher {
  timer: NodeJS.Timeout;
  deadline: number;
  initialSignedIn: boolean;
  initialEmail: string | null;
}

export class UsageProbeService {
  constructor(
    private readonly store: DaemonStore,
    private readonly instances: InstanceManager,
    private readonly events: UsageProbeEvents = {},
  ) {}

  listCached(): ProviderUsageSnapshot[] {
    return this.store.listUsageSnapshots();
  }

  private refreshing?: Promise<ProviderUsageSnapshot[]>;
  private readonly refreshingByInstance = new Map<string, Promise<ProviderUsageSnapshot | null>>();
  private readonly loginWatchers = new Map<string, LoginWatcher>();
  /** Claude tokens the usage endpoint is rate limiting, and until when. */
  private readonly claudeCooldowns = new Map<string, number>();

  refreshAll(): Promise<ProviderUsageSnapshot[]> {
    return this.refreshing ??= this.probeAll().finally(() => { this.refreshing = undefined; });
  }

  refreshInstance(idOrName: string): Promise<ProviderUsageSnapshot | null> {
    const existing = this.instances.get(idOrName);
    if (!existing) return Promise.resolve(null);
    const id = existing.id;
    const inflight = this.refreshingByInstance.get(id);
    if (inflight) return inflight;
    const task = this.probeSingle(id).finally(() => {
      this.refreshingByInstance.delete(id);
    });
    this.refreshingByInstance.set(id, task);
    return task;
  }

  watchLogin(
    idOrName: string,
    options: { intervalMs?: number; timeoutMs?: number } = {},
  ): void {
    const existing = this.instances.get(idOrName);
    if (!existing) return;
    const id = existing.id;
    this.stopLoginWatcher(id);

    const intervalMs = options.intervalMs ?? 10_000;
    const timeoutMs = options.timeoutMs ?? 180_000;
    const deadline = Date.now() + timeoutMs;
    const initialSignedIn = existing.signedIn === true;
    const initialEmail = existing.accountEmail ?? null;

    const timer = setInterval(() => {
      if (Date.now() >= deadline) {
        this.stopLoginWatcher(id);
        return;
      }
      void this.runLoginWatchTick(id);
    }, intervalMs);
    timer.unref();

    this.loginWatchers.set(id, {
      timer,
      deadline,
      initialSignedIn,
      initialEmail,
    });
  }

  async triggerLoginCheck(idOrName: string, fromExit = false): Promise<ProviderUsageSnapshot | null> {
    const existing = this.instances.get(idOrName);
    if (!existing) return null;
    const id = existing.id;
    const snap = await this.refreshInstance(id);
    const updated = this.instances.get(id);
    const watcher = this.loginWatchers.get(id);
    if (watcher) {
      const completed =
        !updated ||
        (!watcher.initialSignedIn && updated.signedIn === true) ||
        (watcher.initialSignedIn &&
          ((updated.accountEmail ?? null) !== watcher.initialEmail || fromExit));
      if (completed || Date.now() >= watcher.deadline) {
        this.stopLoginWatcher(id);
      }
    }
    return snap;
  }

  stopLoginWatcher(id: string): void {
    const watcher = this.loginWatchers.get(id);
    if (!watcher) return;
    clearInterval(watcher.timer);
    this.loginWatchers.delete(id);
  }

  stopWatchers(): void {
    for (const watcher of this.loginWatchers.values()) {
      clearInterval(watcher.timer);
    }
    this.loginWatchers.clear();
  }

  private async runLoginWatchTick(id: string): Promise<void> {
    try {
      await this.triggerLoginCheck(id, false);
    } catch {
      // Ignore transient probe errors during login polling
    }
  }

  private applyProbeOutcome(
    outcome: ProbeOutcome,
    previousById: Map<string, ProviderUsageSnapshot>,
    envName: string,
    requireShowInUsage: boolean,
  ): { snap: ProviderUsageSnapshot; instanceChanged: boolean } | null {
    const rawSnap = outcome.snapshot;
    const existing = this.store.getProviderInstance(rawSnap.providerInstanceId);
    if (!existing) return null;
    if (requireShowInUsage && (!existing.enabled || !existing.showInUsage)) return null;
    const prev = previousById.get(rawSnap.providerInstanceId);
    const snap: ProviderUsageSnapshot =
      !rawSnap.available &&
      rawSnap.windows.length === 0 &&
      rawSnap.reason === "probe_failed" &&
      prev &&
      prev.windows.length > 0
        ? {
            ...prev,
            environmentName: envName,
            displayName: rawSnap.displayName,
            badge: rawSnap.badge,
            message: rawSnap.message,
          }
        : rawSnap;
    this.store.upsertUsageSnapshot(snap);
    const nextSignedIn =
      snap.available || snap.windows.length > 0
        ? true
        : snap.reason === "not_signed_in"
          ? false
          : undefined;
    const patch: {
      signedIn?: boolean;
      accountEmail?: string | null;
      planLabel?: string | null;
    } = {};
    if (nextSignedIn !== undefined && existing.signedIn !== nextSignedIn) {
      patch.signedIn = nextSignedIn;
    }
    if (outcome.accountEmail !== undefined) {
      const nextEmail = outcome.accountEmail || null;
      if ((existing.accountEmail ?? null) !== nextEmail) {
        patch.accountEmail = nextEmail;
      }
    }
    if (outcome.planLabel !== undefined) {
      const nextPlan = outcome.planLabel || null;
      if ((existing.planLabel ?? null) !== nextPlan) {
        patch.planLabel = nextPlan;
      }
    }
    let instanceChanged = false;
    if (Object.keys(patch).length > 0) {
      this.store.updateProviderInstance(snap.providerInstanceId, patch);
      instanceChanged = true;
    }
    return { snap, instanceChanged };
  }

  private async probeSingle(id: string): Promise<ProviderUsageSnapshot | null> {
    const instance = this.store.getProviderInstance(id);
    if (!instance) return null;
    const envId = this.store.getEnvironmentId();
    const envName = this.store.getAppSettings().environmentName;
    const previousById = new Map(this.store.listUsageSnapshots().map((s) => [s.providerInstanceId, s]));
    const outcome = await this.probeInstance(envId, envName, instance);
    const applied = this.applyProbeOutcome(outcome, previousById, envName, false);
    if (!applied) return null;
    if (applied.instanceChanged) {
      this.events.onInstancesUpdated?.(this.instances.list());
    }
    this.events.onUsageUpdated?.(this.store.listUsageSnapshots());
    return applied.snap;
  }

  private async probeAll(): Promise<ProviderUsageSnapshot[]> {
    const envId = this.store.getEnvironmentId();
    const envName = this.store.getAppSettings().environmentName;
    const targets = this.instances.list().filter((inst) => inst.enabled && inst.showInUsage);
    const previousById = new Map(this.store.listUsageSnapshots().map((s) => [s.providerInstanceId, s]));

    const rawOutcomes = await Promise.all(targets.map((inst) => this.probeInstance(envId, envName, inst)));
    const results: ProviderUsageSnapshot[] = [];
    let instancesChanged = false;
    for (const outcome of rawOutcomes) {
      const applied = this.applyProbeOutcome(outcome, previousById, envName, true);
      if (!applied) continue;
      results.push(applied.snap);
      if (applied.instanceChanged) instancesChanged = true;
    }
    if (instancesChanged) {
      this.events.onInstancesUpdated?.(this.instances.list());
    }
    this.events.onUsageUpdated?.(results);
    return results;
  }

  private async probeInstance(
    environmentId: string,
    environmentName: string,
    instance: ProviderInstance,
  ): Promise<ProbeOutcome> {
    const base = makeBaseSnapshot(environmentId, environmentName, instance);
    const env = this.instances.buildEnv(instance);

    if (instance.driver === "antigravity") {
      return this.probeAntigravity(base, env);
    }
    if (instance.driver === "codex") {
      return this.probeCodex(base, env);
    }
    return this.probeClaude(base, env);
  }

  private async probeAntigravity(
    base: ProviderUsageSnapshot,
    env: NodeJS.ProcessEnv,
  ): Promise<ProbeOutcome> {
    const bin = await resolveBinaryOnPath(["agy", "antigravity"]);
    if (!bin) {
      return { snapshot: { ...base, reason: "cli_missing", message: "agy CLI not found on PATH" } };
    }
    const [res, loginRes] = await Promise.all([
      runCommand(bin, ["usage", "--json"], { env, timeoutMs: 10_000 }),
      runCommand(bin, ["login", "--status"], { env, timeoutMs: 8_000 }).catch(() => null),
    ]);
    const loginText = loginRes ? (loginRes.stdout || loginRes.stderr).trim() : "";
    const accountEmail = loginRes?.exitCode === 0 ? parseAgyLoginEmail(loginText) : null;
    const combined = (res.stdout || res.stderr).trim();
    if (res.exitCode !== 0 || /sign in/i.test(combined)) {
      const notSignedIn = /sign in/i.test(combined) || /not signed in/i.test(loginText);
      return {
        snapshot: {
          ...base,
          reason: notSignedIn ? "not_signed_in" : "probe_failed",
          message: combined.split(/\r?\n/)[0]?.slice(0, 200) || "Unable to fetch Antigravity usage",
        },
        accountEmail: notSignedIn ? null : (accountEmail ?? undefined),
      };
    }
    try {
      const windows = parseAgyUsageJson(res.stdout);
      return {
        snapshot: {
          ...base,
          available: true,
          windows,
          message: windows.length === 0 ? "No active quota windows reported" : undefined,
        },
        accountEmail: accountEmail ?? undefined,
      };
    } catch {
      return {
        snapshot: {
          ...base,
          reason: "parse_error",
          message: "Failed to parse agy usage JSON output",
        },
        accountEmail: accountEmail ?? undefined,
      };
    }
  }

  private async probeCodex(
    base: ProviderUsageSnapshot,
    env: NodeJS.ProcessEnv,
  ): Promise<ProbeOutcome> {
    const bin = await resolveBinaryOnPath(["codex"]);
    if (!bin) {
      return { snapshot: { ...base, reason: "cli_missing", message: "codex CLI not found on PATH" } };
    }
    const client = new AcpClient({
      command: bin,
      args: ["app-server"],
      cwd: process.cwd(),
      env,
      requestTimeoutMs: 10000,
    });
    try {
      client.start();
      await client.request("initialize", { clientInfo: { name: "tavcode", version: APP_VERSION } });
      client.notify("initialized", {});
      const [result, accountRes] = await Promise.all([
        client.request("account/rateLimits/read", {}) as Promise<{
          rateLimits?: CodexLimits | null;
          rateLimitsByLimitId?: Record<string, CodexLimits | null> | null;
          ordinaryUsageAllowed?: boolean | null;
        }>,
        client.request("account/read", {}).catch(() => null),
      ]);
      const windows = codexQuotaWindows(result);
      const { email, planLabel } = parseCodexAccount(accountRes);
      return {
        snapshot: {
          ...base,
          windows,
          available: windows.length > 0,
          reason: result.ordinaryUsageAllowed === false ? "usage_blocked" : undefined,
        },
        accountEmail: email ?? undefined,
        planLabel: planLabel ?? undefined,
      };
    } catch (error) {
      return {
        snapshot: {
          ...base,
          reason: "probe_failed",
          message: error instanceof Error ? error.message : String(error),
        },
      };
    } finally {
      await client.dispose();
    }
  }

  private async probeClaude(
    base: ProviderUsageSnapshot,
    env: NodeJS.ProcessEnv,
  ): Promise<ProbeOutcome> {
    const [token, bin] = await Promise.all([
      readClaudeOAuthToken(env),
      resolveBinaryOnPath(["claude"]),
    ]);
    const authStatusPromise = bin
      ? runCommand(bin, ["auth", "status"], { env, timeoutMs: 8000 }).catch(() => null)
      : Promise.resolve(null);

    if (token) {
      const now = Date.now();
      for (const [key, until] of this.claudeCooldowns) if (until <= now) this.claudeCooldowns.delete(key);
      if (this.claudeCooldowns.has(token)) {
        const authRes = await authStatusPromise;
        const parsedAuth = authRes ? parseClaudeAuthStatus((authRes.stdout || authRes.stderr).trim()) : null;
        return {
          snapshot: { ...base, reason: "probe_failed", message: CLAUDE_RATE_LIMITED },
          accountEmail: parsedAuth?.email ?? undefined,
          planLabel: parsedAuth?.planLabel ?? undefined,
        };
      }
      try {
        const res = await fetch("https://api.anthropic.com/api/oauth/usage", {
          headers: {
            Authorization: `Bearer ${token}`,
            "anthropic-beta": "oauth-2025-04-20",
            Accept: "application/json",
          },
          signal: AbortSignal.timeout(8000),
        });
        const authRes = await authStatusPromise;
        const parsedAuth = authRes ? parseClaudeAuthStatus((authRes.stdout || authRes.stderr).trim()) : null;
        if (res.ok) {
          const data = (await res.json()) as unknown;
          const windows = parseClaudeUsageJson(data);
          return {
            snapshot: {
              ...base,
              available: windows.length > 0,
              windows,
              message: windows.length === 0 ? "尚無有效額度時段" : undefined,
            },
            accountEmail: parsedAuth?.email ?? undefined,
            planLabel: parsedAuth?.planLabel ?? undefined,
          };
        }
        // An idle account's access token expires until its CLI next runs. That is not a sign-out.
        if ((res.status === 401 || res.status === 403) && !parsedAuth?.loggedIn) {
          return {
            snapshot: {
              ...base,
              reason: "not_signed_in",
              message: `Claude OAuth 驗證失敗 (${res.status})`,
            },
            accountEmail: null,
          };
        }
        if (res.status === 429) {
          this.claudeCooldowns.set(token, retryAfterMs(res.headers.get("retry-after")));
          return {
            snapshot: {
              ...base,
              reason: "probe_failed",
              message: CLAUDE_RATE_LIMITED,
            },
            accountEmail: parsedAuth?.email ?? undefined,
            planLabel: parsedAuth?.planLabel ?? undefined,
          };
        }
      } catch {
        // fall back to CLI auth status below
      }
    }

    if (!bin) {
      return { snapshot: { ...base, reason: "cli_missing", message: "找不到 claude CLI" } };
    }
    const authRes = await authStatusPromise;
    const out = authRes ? (authRes.stdout || authRes.stderr).trim() : "";
    const parsedAuth = parseClaudeAuthStatus(out);
    if (!authRes || authRes.exitCode !== 0 || parsedAuth.loggedIn === false || /not logged in|logged out|"loggedIn"\s*:\s*false/i.test(out)) {
      return {
        snapshot: {
          ...base,
          reason: "not_signed_in",
          message: out.split(/\r?\n/)[0]?.slice(0, 200) || "尚未登入 Claude",
        },
        accountEmail: null,
      };
    }
    return {
      snapshot: {
        ...base,
        available: false,
        reason: "probe_failed",
        message: "已登入，但無法取得 Claude 額度資訊",
      },
      accountEmail: parsedAuth.email ?? undefined,
      planLabel: parsedAuth.planLabel ?? undefined,
    };
  }
}
