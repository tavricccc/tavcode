import crypto from "node:crypto";
import type { TrackedProcess } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import { isProcessAlive, killProcessTree, runCommand } from "../util/exec.js";

interface ProcessSnapshot {
  pid: number;
  ppid: number;
  creationTime: string;
  commandLine: string;
  memoryMb: number | null;
}

interface RootRegistration {
  pid: number;
  threadId: string;
  threadTitle: string;
  label: string;
  cwd: string | null;
  startedAt: string;
}

interface DetachedRegistration {
  id: string;
  pid: number;
  threadId: string | null;
  threadTitle: string | null;
  label: string;
  cwd: string | null;
  ports: number[];
  startedAt: string;
}

export interface ProcessTrackerEvents {
  onProcessesUpdated?: (processes: TrackedProcess[]) => void;
}

export class ProcessTracker {
  private readonly activeRoots = new Map<number, RootRegistration>();
  private readonly detached = new Map<number, DetachedRegistration>();
  private timer: NodeJS.Timeout | null = null;
  private scanning = false;
  private lastNotifiedSig = "";

  constructor(
    private readonly store: DaemonStore,
    private readonly events: ProcessTrackerEvents = {},
  ) {}

  start(intervalMs = 15_000): void {
    if (this.timer) return;
    this.timer = setInterval(() => {
      void this.scan();
    }, intervalMs);
    this.timer.unref();
  }

  stop(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  list(): TrackedProcess[] {
    return this.store.listTrackedProcesses();
  }

  registerRoot(reg: { pid: number; threadId: string; threadTitle: string; label: string; cwd?: string | null }): void {
    if (!Number.isInteger(reg.pid) || reg.pid <= 0) return;
    this.activeRoots.set(reg.pid, {
      pid: reg.pid,
      threadId: reg.threadId,
      threadTitle: reg.threadTitle,
      label: reg.label,
      cwd: reg.cwd ?? null,
      startedAt: new Date().toISOString(),
    });
  }

  unregisterRoot(pid: number): void {
    this.activeRoots.delete(pid);
  }

  registerDetached(reg: {
    pid: number;
    threadId?: string | null;
    threadTitle?: string | null;
    label: string;
    cwd?: string | null;
    port?: number;
  }): TrackedProcess {
    if (!Number.isInteger(reg.pid) || reg.pid <= 0) {
      throw new Error("Invalid PID for background process registration");
    }
    const existing = this.detached.get(reg.pid);
    const id = existing?.id ?? `proc_${reg.pid}_${crypto.randomBytes(3).toString("hex")}`;
    const ports = existing ? [...existing.ports] : [];
    if (typeof reg.port === "number" && Number.isInteger(reg.port) && reg.port > 0 && !ports.includes(reg.port)) {
      ports.push(reg.port);
    }
    const startedAt = existing?.startedAt ?? new Date().toISOString();
    this.detached.set(reg.pid, {
      id,
      pid: reg.pid,
      threadId: reg.threadId ?? null,
      threadTitle: reg.threadTitle ?? null,
      label: reg.label,
      cwd: reg.cwd ?? null,
      ports,
      startedAt,
    });

    const proc: TrackedProcess = {
      id,
      environmentId: this.store.getEnvironmentId(),
      environmentName: this.store.getAppSettings().environmentName,
      pid: reg.pid,
      creationTime: startedAt,
      threadId: reg.threadId ?? null,
      threadTitle: reg.threadTitle ?? null,
      label: reg.label,
      commandLine: reg.label,
      cwd: reg.cwd ?? null,
      ports,
      memoryMb: null,
      startedAt,
      status: isProcessAlive(reg.pid) ? "detached" : "orphan",
    };
    this.store.upsertTrackedProcess(proc);
    this.notify();
    return proc;
  }

  async killById(id: string): Promise<boolean> {
    const proc = this.store.getTrackedProcess(id);
    if (!proc) return false;
    await killProcessTree(proc.pid);
    this.activeRoots.delete(proc.pid);
    this.detached.delete(proc.pid);
    this.store.deleteTrackedProcess(id);
    this.notify();
    return true;
  }

  async killAllOrphans(): Promise<{ killed: number }> {
    const orphans = this.store
      .listTrackedProcesses()
      .filter((p) => p.status === "orphan" || p.status === "detached");
    let killed = 0;
    for (const proc of orphans) {
      await killProcessTree(proc.pid);
      this.detached.delete(proc.pid);
      this.store.deleteTrackedProcess(proc.id);
      killed += 1;
    }
    this.notify();
    return { killed };
  }

  async scan(): Promise<TrackedProcess[]> {
    if (this.scanning) return this.list();
    this.scanning = true;
    try {
      const existing = this.store.listTrackedProcesses();
      if (this.activeRoots.size === 0 && this.detached.size === 0 && existing.length === 0) {
        return [];
      }

      const { snapshots, portsByPid } = await this.snapshotSystem();
      const byPid = new Map<number, ProcessSnapshot>();
      const childrenByPpid = new Map<number, number[]>();
      for (const snap of snapshots) {
        byPid.set(snap.pid, snap);
        const list = childrenByPpid.get(snap.ppid) ?? [];
        list.push(snap.pid);
        childrenByPpid.set(snap.ppid, list);
      }

      const envId = this.store.getEnvironmentId();
      const envName = this.store.getAppSettings().environmentName;
      const seenIds = new Set<string>();

      // Track active roots and all descendants
      for (const [rootPid, reg] of this.activeRoots.entries()) {
        if (!byPid.has(rootPid) && !isProcessAlive(rootPid)) {
          this.activeRoots.delete(rootPid);
          continue;
        }
        const treePids = this.collectTree(rootPid, childrenByPpid);
        for (const pid of treePids) {
          const snap = byPid.get(pid);
          const id = `proc_${pid}`;
          seenIds.add(id);
          const proc: TrackedProcess = {
            id,
            environmentId: envId,
            environmentName: envName,
            pid,
            creationTime: snap?.creationTime || reg.startedAt,
            threadId: reg.threadId,
            threadTitle: reg.threadTitle,
            label: pid === rootPid ? reg.label : `${reg.label} (child)`,
            commandLine: snap?.commandLine || reg.label,
            cwd: reg.cwd,
            ports: portsByPid.get(pid) ?? [],
            memoryMb: snap?.memoryMb ?? null,
            startedAt: snap?.creationTime || reg.startedAt,
            status: "running",
          };
          this.store.upsertTrackedProcess(proc);
        }
      }

      // Track explicitly detached processes
      for (const [pid, reg] of this.detached.entries()) {
        const snap = byPid.get(pid);
        if (!snap && !isProcessAlive(pid)) {
          this.detached.delete(pid);
          this.store.deleteTrackedProcess(reg.id);
          continue;
        }
        seenIds.add(reg.id);
        const livePorts = portsByPid.get(pid) ?? [];
        const mergedPorts = Array.from(new Set([...reg.ports, ...livePorts])).sort((a, b) => a - b);
        const proc: TrackedProcess = {
          id: reg.id,
          environmentId: envId,
          environmentName: envName,
          pid,
          creationTime: snap?.creationTime || reg.startedAt,
          threadId: reg.threadId,
          threadTitle: reg.threadTitle,
          label: reg.label,
          commandLine: snap?.commandLine || reg.label,
          cwd: reg.cwd,
          ports: mergedPorts,
          memoryMb: snap?.memoryMb ?? null,
          startedAt: snap?.creationTime || reg.startedAt,
          status: "detached",
        };
        this.store.upsertTrackedProcess(proc);
      }

      // Previously tracked rows that are no longer under an active root:
      // if PID is still alive (and creationTime matches), mark as orphan; otherwise remove.
      for (const prev of existing) {
        if (seenIds.has(prev.id)) continue;
        const snap = byPid.get(prev.pid);
        const alive = snap
          ? !prev.creationTime || !snap.creationTime || snap.creationTime === prev.creationTime
          : isProcessAlive(prev.pid);
        if (!alive) {
          this.store.deleteTrackedProcess(prev.id);
          continue;
        }
        const status: TrackedProcess["status"] = prev.status === "detached" ? "detached" : "orphan";
        const mergedPorts = Array.from(
          new Set([...prev.ports, ...(portsByPid.get(prev.pid) ?? [])]),
        ).sort((a, b) => a - b);
        this.store.upsertTrackedProcess({
          ...prev,
          ports: mergedPorts,
          memoryMb: snap?.memoryMb ?? prev.memoryMb,
          commandLine: snap?.commandLine || prev.commandLine,
          status,
        });
      }

      const list = this.store.listTrackedProcesses();
      this.notify(list);
      return list;
    } finally {
      this.scanning = false;
    }
  }

  private collectTree(rootPid: number, childrenByPpid: Map<number, number[]>): number[] {
    const out: number[] = [];
    const visited = new Set<number>();
    const queue = [rootPid];
    while (queue.length > 0) {
      const pid = queue.shift()!;
      if (visited.has(pid)) continue;
      visited.add(pid);
      out.push(pid);
      for (const child of childrenByPpid.get(pid) ?? []) {
        queue.push(child);
      }
    }
    return out;
  }

  private async snapshotSystem(): Promise<{
    snapshots: ProcessSnapshot[];
    portsByPid: Map<number, number[]>;
  }> {
    if (process.platform === "win32") {
      // Single PowerShell invocation instead of spawning two separate processes every scan.
      const script =
        "$p=@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,CommandLine,WorkingSetSize,@{N='CreationDate';E={if($_.CreationDate){$_.CreationDate.ToUniversalTime().ToString('o')}else{''}}});" +
        "$n=@(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Select-Object OwningProcess,LocalPort);" +
        "[PSCustomObject]@{p=$p;n=$n} | ConvertTo-Json -Depth 4 -Compress";
      const res = await runCommand(
        "powershell.exe",
        ["-NoProfile", "-NonInteractive", "-Command", script],
        { timeoutMs: 12_000, maxBuffer: 16 * 1024 * 1024 },
      );
      const portsByPid = new Map<number, number[]>();
      if (res.exitCode !== 0 || !res.stdout.trim()) return { snapshots: [], portsByPid };
      try {
        const parsed = JSON.parse(res.stdout) as { p?: unknown; n?: unknown };
        const procArr = Array.isArray(parsed.p) ? parsed.p : parsed.p ? [parsed.p] : [];
        const snapshots = procArr
          .filter((item): item is Record<string, unknown> => Boolean(item && typeof item === "object"))
          .map((item) => ({
            pid: Number(item.ProcessId) || 0,
            ppid: Number(item.ParentProcessId) || 0,
            creationTime: String(item.CreationDate ?? ""),
            commandLine: String(item.CommandLine ?? ""),
            memoryMb:
              typeof item.WorkingSetSize === "number"
                ? Math.round((item.WorkingSetSize / (1024 * 1024)) * 10) / 10
                : null,
          }))
          .filter((p) => p.pid > 0);
        const portArr = Array.isArray(parsed.n) ? parsed.n : parsed.n ? [parsed.n] : [];
        for (const item of portArr) {
          if (!item || typeof item !== "object") continue;
          const pid = Number((item as Record<string, unknown>).OwningProcess);
          const port = Number((item as Record<string, unknown>).LocalPort);
          if (pid > 0 && port > 0) {
            const list = portsByPid.get(pid) ?? [];
            if (!list.includes(port)) list.push(port);
            portsByPid.set(pid, list);
          }
        }
        return { snapshots, portsByPid };
      } catch {
        return { snapshots: [], portsByPid };
      }
    }

    const [snapshots, portsByPid] = await Promise.all([
      this.snapshotPosixProcesses(),
      this.snapshotPosixPorts(),
    ]);
    return { snapshots, portsByPid };
  }

  private async snapshotPosixProcesses(): Promise<ProcessSnapshot[]> {
    const res = await runCommand("ps", ["-eo", "pid=,ppid=,rss=,lstart=,args="], { timeoutMs: 8000 });
    if (res.exitCode !== 0) return [];
    const out: ProcessSnapshot[] = [];
    for (const line of res.stdout.split(/\r?\n/)) {
      const m = line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+([A-Za-z]{3}\s+[A-Za-z]{3}\s+\d+\s+[\d:]+\s+\d{4})\s+(.*)$/);
      if (!m) continue;
      out.push({
        pid: Number(m[1]),
        ppid: Number(m[2]),
        memoryMb: Math.round((Number(m[3]) / 1024) * 10) / 10,
        creationTime: m[4],
        commandLine: m[5],
      });
    }
    return out;
  }

  private async snapshotPosixPorts(): Promise<Map<number, number[]>> {
    const map = new Map<number, number[]>();
    const res = await runCommand("lsof", ["-iTCP", "-sTCP:LISTEN", "-n", "-P", "-F", "pn"], { timeoutMs: 6000 });
    if (res.exitCode !== 0) return map;
    let currentPid = 0;
    for (const line of res.stdout.split(/\r?\n/)) {
      if (line.startsWith("p")) {
        currentPid = Number(line.slice(1)) || 0;
      } else if (line.startsWith("n") && currentPid > 0) {
        const portMatch = line.match(/:(\d+)$/);
        if (portMatch) {
          const port = Number(portMatch[1]);
          const list = map.get(currentPid) ?? [];
          if (!list.includes(port)) list.push(port);
          map.set(currentPid, list);
        }
      }
    }
    return map;
  }

  private notify(preloaded?: TrackedProcess[]): void {
    const list = preloaded ?? this.store.listTrackedProcesses();
    const sig = list
      .map((p) => `${p.id}:${p.status}:${p.ports.join(",")}:${p.memoryMb != null ? Math.round(p.memoryMb / 5) : ""}:${p.label}`)
      .join("|");
    if (sig === this.lastNotifiedSig) return;
    this.lastNotifiedSig = sig;
    this.events.onProcessesUpdated?.(list);
  }
}
