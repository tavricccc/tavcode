import crypto from "node:crypto";
import os from "node:os";
import { APP_VERSION, type EnvironmentPeer, type PairingBundle } from "@tavcode/shared";
import type { DaemonStore, StoredPeer } from "../db/store.js";
import type { TunnelManager } from "../tunnel/manager.js";

interface PendingPairCode {
  code: string;
  expiresAtMs: number;
}

export interface PeerManagerEvents {
  onPeersUpdated?: (peers: EnvironmentPeer[]) => void;
}

export const DAEMON_VERSION = APP_VERSION;

export class PeerManager {
  private readonly pairCodes = new Map<string, PendingPairCode>();
  private port = 4380;

  constructor(
    private readonly store: DaemonStore,
    private readonly tunnel: TunnelManager,
    private readonly events: PeerManagerEvents = {},
  ) {}

  setPort(port: number): void {
    this.port = port;
  }

  getLocalEnvironment(): EnvironmentPeer {
    const settings = this.store.getAppSettings();
    const tunnelStatus = this.tunnel.getStatus();
    const urls = this.discoverLocalUrls();
    if (settings.tunnelHostname) {
      const host = settings.tunnelHostname.replace(/^https?:\/\//i, "").replace(/\/+$/, "");
      urls.push(`https://${host}`);
    }
    return {
      id: this.store.getEnvironmentId(),
      name: settings.environmentName,
      isLocal: true,
      urls,
      activeUrl: `http://127.0.0.1:${this.port}`,
      status: "online",
      version: DAEMON_VERSION,
      lastSeenAt: new Date().toISOString(),
      tunnelHostname: settings.tunnelHostname || null,
      tunnelRunning: tunnelStatus.running,
    };
  }

  listPeers(): EnvironmentPeer[] {
    return this.store.listPeers().map((p) => this.stripToken(p));
  }

  getStoredPeer(idOrName: string): StoredPeer | null {
    const peers = this.store.listPeers();
    return (
      peers.find(
        (p) => p.id === idOrName || p.name.toLowerCase() === idOrName.toLowerCase(),
      ) ?? null
    );
  }

  deletePeer(id: string): boolean {
    const deleted = this.store.deletePeer(id);
    if (deleted) {
      this.store.setKv("access:" + id, "");
      this.notify();
    }
    return deleted;
  }

  issueAccess(id: string): string {
    const key = "access:" + id;
    const token = this.store.getKv(key, "") || crypto.randomBytes(32).toString("base64url");
    this.store.setKv(key, token);
    return token;
  }

  acceptPeer(peer: { id: string; name: string; urls: string[]; token: string }) {
    if (!/^env_[a-z0-9]+$/i.test(peer.id) || peer.id === this.store.getEnvironmentId() ||
        !peer.token || !Array.isArray(peer.urls)) throw new Error("Invalid peer");
    const urls = peer.urls.filter((url) => /^https?:\/\/[^/?#@]+$/i.test(url) && !url.includes("127.0.0.1"));
    this.store.upsertPeer({
      id: peer.id, name: peer.name, token: peer.token, urls, isLocal: false,
      status: "offline", activeUrl: null, version: DAEMON_VERSION, lastSeenAt: new Date().toISOString(),
    });
    this.notify();
  }

  createPairingBundle(ttlMs = 5 * 60 * 1000): PairingBundle {
    this.pruneExpiredPairCodes();
    const code = crypto.randomBytes(4).toString("hex").toUpperCase();
    const expiresAtMs = Date.now() + ttlMs;
    this.pairCodes.set(code, { code, expiresAtMs });
    const env = this.getLocalEnvironment();
    return {
      environmentId: env.id,
      environmentName: env.name,
      urls: env.urls,
      pairingCode: code,
      expiresAt: new Date(expiresAtMs).toISOString(),
    };
  }

  /**
   * Called when a remote peer redeems a pairing code against THIS daemon.
   * Returns this daemon's remote auth token and environment metadata.
   */
  redeemPairingCode(code: string): {
    environmentId: string;
    environmentName: string;
    token: string;
    urls: string[];
    version: string;
  } {
    this.pruneExpiredPairCodes();
    const normalized = code.trim().toUpperCase();
    const entry = this.pairCodes.get(normalized);
    if (!entry || entry.expiresAtMs < Date.now()) {
      throw new Error("Invalid or expired pairing code");
    }
    this.pairCodes.delete(normalized);
    const env = this.getLocalEnvironment();
    return {
      environmentId: env.id,
      environmentName: env.name,
      token: this.store.getRemoteAuthToken(),
      urls: env.urls,
      version: DAEMON_VERSION,
    };
  }

  /**
   * Links this daemon to a remote peer by racing candidate URLs and redeeming the pairing code.
   */
  async linkRemotePeer(input: {
    urls: string[];
    pairingCode: string;
    expectedEnvironmentId?: string;
    name?: string;
  }): Promise<EnvironmentPeer> {
    const cleanUrls = Array.from(
      new Set(
        input.urls
          .map((u) => u.trim().replace(/\/+$/, ""))
          .filter((u) => /^https?:\/\/[^/?#@]+$/i.test(u)),
      ),
    );
    if (cleanUrls.length === 0) {
      throw new Error("At least one valid HTTP/HTTPS URL is required to link a peer");
    }

    const local = this.getLocalEnvironment();
    // Race only public health checks. A pairing code is single use and should
    // be sent to just the selected, matching device.
    const selected = await this.raceUrls(cleanUrls, async (url, signal) => {
      const health = await fetch(url + "/api/health", { redirect: "error", signal });
      if (!health.ok) throw new Error("無法連線至裝置");
      const { environmentId } = await health.json() as { environmentId?: string };
      if (!environmentId || environmentId === local.id ||
          (input.expectedEnvironmentId && environmentId !== input.expectedEnvironmentId)) {
        throw new Error("裝置識別碼不符");
      }
      return { url, environmentId };
    }).catch(() => { throw new Error("找不到符合的遠端裝置，請確認配對網址"); });
    const res = await fetch(selected.url + "/api/peers/redeem", {
      method: "POST", redirect: "error", signal: AbortSignal.timeout(8000),
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ pairingCode: input.pairingCode }),
    });
    if (!res.ok) throw new Error("配對失敗，請確認配對碼是否已過期");
    const data = await res.json() as {
      environmentId: string; environmentName: string; token: string; urls?: string[]; version?: string;
    };
    if (data.environmentId !== selected.environmentId || !data.token) throw new Error("配對裝置不符");
    const winner = {
      ...data, url: selected.url, version: data.version ?? "unknown",
      urls: Array.from(new Set([selected.url, ...(data.urls ?? []).filter(u =>
        /^https?:\/\/[^/?#@]+$/i.test(u) && !u.includes("127.0.0.1"))])),
    };
    const response = await fetch(winner.url + "/api/peers/confirm", {
      method: "POST", redirect: "error", signal: AbortSignal.timeout(8000),
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + winner.token },
      body: JSON.stringify({ id: local.id, name: local.name, urls: local.urls,
        token: this.issueAccess(winner.environmentId) }),
    });
    if (!response.ok) throw new Error("雙向配對失敗，請確認兩台版本並重新產生配對碼");
    const { token } = await response.json() as { token: string };
    const stored = this.store.upsertPeer({
      id: winner.environmentId,
      name: input.name || winner.environmentName,
      isLocal: false,
      urls: winner.urls,
      activeUrl: winner.url,
      status: "online",
      version: winner.version,
      lastSeenAt: new Date().toISOString(),
      token,
    });
    this.notify();
    return this.stripToken(stored);
  }

  private readonly healthChecks = new Map<string, Promise<EnvironmentPeer | null>>();

  racePeerHealth(peer: StoredPeer): Promise<EnvironmentPeer | null> {
    const pending = this.healthChecks.get(peer.id);
    if (pending) return pending;
    const check = this.checkPeer(peer).finally(() => this.healthChecks.delete(peer.id));
    this.healthChecks.set(peer.id, check);
    return check;
  }

  private async checkPeer(peer: StoredPeer): Promise<EnvironmentPeer | null> {
    const winner = await this.raceUrls(peer.urls, async (url, signal) => {
      const res = await fetch(`${url}/api/health`, { signal, redirect: "error" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = (await res.json()) as { environmentId?: string; version?: string };
      if (data.environmentId !== peer.id) throw new Error("Environment ID mismatch");
      return { url, version: data.version };
    }, 4000).catch(() => null);

    // A health probe must not undo unlinking or overwrite a newer pairing.
    const current = this.store.getPeer(peer.id);
    if (!current) return null;
    if (current.token !== peer.token || JSON.stringify(current.urls) !== JSON.stringify(peer.urls)) {
      return this.stripToken(current);
    }
    if (!winner && current.status === "offline" && !current.activeUrl) return this.stripToken(current);
    return this.stripToken(this.store.upsertPeer({
      ...current,
      activeUrl: winner?.url ?? null,
      status: winner ? "online" : "offline",
      version: winner?.version ?? current.version,
      lastSeenAt: winner ? new Date().toISOString() : current.lastSeenAt,
    }));
  }

  async forwardMcpToolCall(
    environmentIdOrName: string,
    toolName: string,
    args: Record<string, unknown>,
  ): Promise<unknown> {
    const peer = this.getStoredPeer(environmentIdOrName);
    if (!peer) {
      throw new Error(`Remote peer "${environmentIdOrName}" not found`);
    }
    const baseUrl = peer.status === "online" && peer.activeUrl
      ? peer.activeUrl : (await this.racePeerHealth(peer))?.activeUrl;
    if (!baseUrl || this.store.getPeer(peer.id)?.token !== peer.token) {
      throw new Error(`No reachable URL for peer "${peer.name}"`);
    }

    const headers: Record<string, string> = {
      "Content-Type": "application/json",
    };
    if (peer.token) {
      headers.Authorization = `Bearer ${peer.token}`;
    }

    const res = await fetch(`${baseUrl}/mcp`, {
      redirect: "error",
      method: "POST",
      headers,
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: { name: toolName, arguments: args },
      }),
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) {
      throw new Error(`Peer MCP forwarding failed (${res.status})`);
    }
    const rpc = (await res.json()) as { result?: unknown; error?: { message?: string } };
    if (rpc.error) {
      throw new Error(rpc.error.message || "Peer MCP error");
    }
    return rpc.result;
  }

  async raceUrls<T>(
    urls: string[],
    probe: (url: string, signal: AbortSignal) => Promise<T>,
    timeoutMs = 6000,
  ): Promise<T> {
    const controllers = urls.map(() => new AbortController());
    const timers = controllers.map((c) => {
      const t = setTimeout(() => c.abort(), timeoutMs);
      t.unref?.();
      return t;
    });
    try {
      return await Promise.any(urls.map((url, idx) => probe(url, controllers[idx].signal)));
    } finally {
      for (const t of timers) clearTimeout(t);
      for (const c of controllers) c.abort();
    }
  }

  private discoverLocalUrls(): string[] {
    const urls = new Set<string>([`http://127.0.0.1:${this.port}`]);
    const nets = os.networkInterfaces();
    for (const addrs of Object.values(nets)) {
      if (!addrs) continue;
      for (const info of addrs) {
        if (info.family === "IPv4" && !info.internal) {
          urls.add(`http://${info.address}:${this.port}`);
        }
      }
    }
    return Array.from(urls);
  }

  private pruneExpiredPairCodes(): void {
    const now = Date.now();
    for (const [code, entry] of this.pairCodes.entries()) {
      if (entry.expiresAtMs < now) {
        this.pairCodes.delete(code);
      }
    }
  }

  private stripToken(peer: StoredPeer): EnvironmentPeer {
    const { token: _t, createdAt: _c, updatedAt: _u, ...rest } = peer;
    return rest;
  }

  private notify(): void {
    this.events.onPeersUpdated?.(this.listPeers());
  }
}
