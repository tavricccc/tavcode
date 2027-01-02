import type { ChildProcess } from "node:child_process";
import type { DaemonStore } from "../db/store.js";
import { killProcessTree, resolveBinaryOnPath, spawnCmdAware } from "../util/exec.js";

export interface TunnelStatus {
  running: boolean;
  pid: number | null;
  hostname: string | null;
  error: string | null;
}

export class TunnelManager {
  private child: ChildProcess | null = null;
  private lastError: string | null = null;
  private stopping = false;

  constructor(private readonly store: DaemonStore) {}

  getStatus(): TunnelStatus {
    const settings = this.store.getAppSettings();
    return {
      running: Boolean(this.child && this.child.exitCode === null),
      pid: this.child?.pid ?? null,
      hostname: settings.tunnelHostname || null,
      error: this.lastError,
    };
  }

  async startIfConfigured(): Promise<TunnelStatus> {
    const settings = this.store.getAppSettings();
    const token = this.store.getTunnelToken();
    if (!settings.tunnelEnabled || !token) {
      return this.getStatus();
    }
    return this.start(token);
  }

  async start(tokenOverride?: string): Promise<TunnelStatus> {
    await this.stop();
    const token = (tokenOverride ?? this.store.getTunnelToken()).trim();
    if (!token) {
      this.lastError = "Cloudflare tunnel token is not configured";
      return this.getStatus();
    }

    const bin = await resolveBinaryOnPath(["cloudflared"]);
    if (!bin) {
      this.lastError = "cloudflared binary not found on PATH";
      return this.getStatus();
    }

    this.stopping = false;
    this.lastError = null;
    const child = spawnCmdAware(bin, ["tunnel", "run", "--token", token], {
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
    });
    this.child = child;

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", (chunk: string) => {
      if (/err|error|failed/i.test(chunk)) {
        this.lastError = chunk.trim().split(/\r?\n/).slice(-1)[0]?.slice(0, 240) ?? null;
      }
    });
    child.on("error", (err) => {
      this.lastError = err.message;
    });
    child.on("exit", (code) => {
      this.child = null;
      if (!this.stopping && code !== 0) {
        this.lastError = this.lastError ?? `cloudflared exited with code ${code}`;
      }
    });

    return this.getStatus();
  }

  async restart(): Promise<TunnelStatus> {
    return this.startIfConfigured();
  }

  async stop(): Promise<void> {
    this.stopping = true;
    const pid = this.child?.pid;
    if (pid) {
      await killProcessTree(pid);
    }
    this.child = null;
  }
}
