import type {
  AcpRuntimeInfo,
  AppSettings,
  ApprovalDecisionInput,
  BootstrapSnapshot,
  CreateInstanceInput,
  CreateThreadInput,
  DiffFileSummary,
  DriverKind,
  EnvironmentPeer,
  FileEntry,
  PairingBundle,
  ProviderInstance,
  ProviderUsageSnapshot,
  SendMessageInput,
  ThemeJsonV1,
  Thread,
  ThreadEvent,
  TrackedProcess,
  UpdateInstanceInput,
  WsClientMessage,
  WsServerMessage,
} from "@tavcode/shared";
import { authFor, entry, remember } from "./connections";
import { normalizeDaemonThemes, type StoredTheme } from "./theme";

export interface FileDiffResponse {
  path: string;
  diff: string;
}

export interface BrowseDirResponse {
  dir: string;
  parent: string | null;
  roots: string[];
  entries: Array<{ name: string; path: string }>;
}

export interface FileContentResponse {
 binary?:boolean;truncated?:boolean;
  path: string;
  content: string;
  mimeType?: string;
  encoding?: "utf8" | "base64";
  dataUrl?: string;
}

function getBaseUrl(): string {
  return entry();
}

function getWsUrl(baseOrigin?: string): string {
  const url = new URL(baseOrigin || entry());
  const token = authFor(url.origin);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.pathname = "/ws";
  url.search = "";
  if (token) url.searchParams.set("token", token);
  return url.toString();
}

async function requestJson<T>(
  path: string,
  init?: RequestInit & { baseUrl?: string }
): Promise<T> {
  const { baseUrl, headers, ...rest } = init ?? {};
  const target = `${baseUrl ?? getBaseUrl()}${path}`;
  if (baseUrl === "offline://device") throw new Error("執行裝置離線");
  const token = authFor(baseUrl ?? entry());
  const res = await fetch(target, {
    redirect: "error",
    ...(["/api/bootstrap", "/api/themes"].includes(path) ? { signal: AbortSignal.timeout(6000) } : {}),
    headers: {
      ...(token ? { Authorization: "Bearer " + token } : {}),
      ...(rest.body && !(rest.body instanceof FormData) ? { "Content-Type": "application/json" } : {}),
      ...headers,
    },
    ...rest,
  });

  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      const body = (await res.json()) as { error?: string; message?: string };
      if (body.error) msg = body.error;
      else if (body.message) msg = body.message;
    } catch {
      const text = await res.text().catch(() => "");
      if (text) msg = text.slice(0, 200);
    }
    throw new Error(msg);
  }

  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

export const api = {
  health: (baseUrl?: string) => requestJson<{ ok: boolean; version?: string }>("/api/health", { baseUrl }),

  bootstrap: (baseUrl?: string) => requestJson<BootstrapSnapshot>("/api/bootstrap", { baseUrl }),

  // Instances
  discoverModels: (id: string, cwd: string, baseUrl?: string) =>
    requestJson<NonNullable<ProviderInstance["models"]>>(
      `/api/instances/${encodeURIComponent(id)}/models`,
      { method: "POST", body: JSON.stringify({ cwd }), baseUrl },
    ),
  listInstances: (baseUrl?: string) => requestJson<ProviderInstance[]>("/api/instances", { baseUrl }),
  createInstance: (input: CreateInstanceInput, baseUrl?: string) =>
    requestJson<ProviderInstance>("/api/instances", {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  updateInstance: (id: string, patch: UpdateInstanceInput, baseUrl?: string) =>
    requestJson<ProviderInstance>(`/api/instances/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
      baseUrl,
    }),
  deleteInstance: (id: string, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/instances/${encodeURIComponent(id)}`, {
      method: "DELETE",
      baseUrl,
    }),
  loginInstance: (id: string, baseUrl?: string) =>
    requestJson<{ ok: boolean; message?: string }>(`/api/instances/${encodeURIComponent(id)}/login`, {
      method: "POST",
      baseUrl,
    }),

  // ACP Runtimes
  listRuntimes: (baseUrl?: string) => requestJson<AcpRuntimeInfo[]>("/api/runtimes", { baseUrl }),
  checkRuntime: (driver: DriverKind, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}/check`, { method: "POST", baseUrl }),
  updateRuntime: (driver: DriverKind, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}/update`, { method: "POST", baseUrl }),
  patchRuntime: (driver: DriverKind, patch: { customBinaryPath: string | null }, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
      baseUrl,
    }),

  // Threads
  listThreads: (baseUrl?: string) => requestJson<Thread[]>("/api/threads", { baseUrl }),
  searchThreads: (query: string, baseUrl?: string) =>
    requestJson<Array<{ threadId: string; snippet: string; matchCount: number }>>(
      `/api/threads/search?q=${encodeURIComponent(query)}`,
      { baseUrl },
    ),
  createThread: (input: CreateThreadInput, baseUrl?: string) =>
    requestJson<Thread>("/api/threads", {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  updateThread: (id: string, patch: Partial<Pick<Thread, "title" | "model" | "thinkingLevel" | "runtimeMode" | "providerInstanceId" | "unread">>, baseUrl?: string) =>
    requestJson<Thread>(`/api/threads/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
      baseUrl,
    }),
  deleteThread: (id: string, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/threads/${encodeURIComponent(id)}`, {
      method: "DELETE",
      baseUrl,
    }),
  getThreadEvents: async (id: string, afterSeq?: number, baseUrl?: string): Promise<ThreadEvent[]> => {
    const q = afterSeq !== undefined ? `?afterSeq=${afterSeq}` : "";
    const data = await requestJson<ThreadEvent[] | { events: ThreadEvent[] }>(
      `/api/threads/${encodeURIComponent(id)}/events${q}`,
      { baseUrl }
    );
    return Array.isArray(data) ? data : data.events ?? [];
  },
  sendMessage: (id: string, input: SendMessageInput, baseUrl?: string) =>
    requestJson<{ ok: boolean; event?: ThreadEvent }>(`/api/threads/${encodeURIComponent(id)}/messages`, {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  stopThread: (id: string, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/threads/${encodeURIComponent(id)}/stop`, {
      method: "POST",
      baseUrl,
    }),
  withdrawQueuedMessage: (id: string, eventId: string, baseUrl?: string) =>
    requestJson<{
      ok: boolean;
      content: string;
      attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
    }>(`/api/threads/${encodeURIComponent(id)}/queue/${encodeURIComponent(eventId)}`, {
      method: "DELETE",
      baseUrl,
    }),
  queueAutoResume: (
    id: string,
    input: {
      content: string;
      attachments?: Array<{ name: string; mimeType: string; dataUrl: string }>;
      reason?: "limit_reached" | "quota_exhausted" | "manual";
      resumeAt?: string;
      detail?: string;
    },
    baseUrl?: string,
  ) =>
    requestJson<Thread>(`/api/threads/${encodeURIComponent(id)}/auto-resume`, {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  removeAutoResumeItem: (id: string, itemId: string, baseUrl?: string) =>
    requestJson<Thread>(
      `/api/threads/${encodeURIComponent(id)}/auto-resume/items/${encodeURIComponent(itemId)}`,
      { method: "DELETE", baseUrl },
    ),
  cancelAutoResume: (id: string, baseUrl?: string) =>
    requestJson<Thread>(`/api/threads/${encodeURIComponent(id)}/auto-resume`, {
      method: "DELETE",
      baseUrl,
    }),
  triggerAutoResumeNow: (id: string, baseUrl?: string) =>
    requestJson<Thread>(`/api/threads/${encodeURIComponent(id)}/auto-resume/now`, {
      method: "POST",
      baseUrl,
    }),
  organizeThread: (
    id: string,
    input: { action: "settle" | "unsettle" | "rename"; title?: string },
    baseUrl?: string,
  ) =>
    requestJson<Thread>(`/api/threads/${encodeURIComponent(id)}/organize`, {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  submitSecret: (
    id: string,
    input: { requestId: string; value?: string; cancelled?: boolean },
    baseUrl?: string,
  ) =>
    requestJson<{ ok: boolean }>(`/api/threads/${encodeURIComponent(id)}/secret`, {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),
  approveTool: (id: string, input: ApprovalDecisionInput, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/threads/${encodeURIComponent(id)}/approve`, {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),

  // Diff & Files
  getThreadDiff: async (id: string, baseUrl?: string): Promise<DiffFileSummary[]> => {
    const data = await requestJson<DiffFileSummary[] | { files: DiffFileSummary[] }>(
      `/api/threads/${encodeURIComponent(id)}/diff`,
      { baseUrl }
    );
    return Array.isArray(data) ? data : data.files ?? [];
  },
  getThreadFileDiff: (id: string, filePath: string, baseUrl?: string) =>
    requestJson<FileDiffResponse | string>(
      `/api/threads/${encodeURIComponent(id)}/diff/file?path=${encodeURIComponent(filePath)}`,
      { baseUrl }
    ),
  listThreadFiles: async (id: string, dir = "", baseUrl?: string): Promise<FileEntry[]> => {
    const q = dir ? `?dir=${encodeURIComponent(dir)}` : "";
    const data = await requestJson<FileEntry[] | { entries: FileEntry[] }>(
      `/api/threads/${encodeURIComponent(id)}/files${q}`,
      { baseUrl }
    );
    return Array.isArray(data) ? data : data.entries ?? [];
  },
  readThreadFile: (id: string, filePath: string, baseUrl?: string) =>
    requestJson<FileContentResponse>(
      `/api/threads/${encodeURIComponent(id)}/file?path=${encodeURIComponent(filePath)}`,
      { baseUrl }
    ),

  // Usage
  getUsage: (baseUrl?: string) => requestJson<ProviderUsageSnapshot[]>("/api/usage", { baseUrl }),
  refreshUsage: (baseUrl?: string) =>
    requestJson<ProviderUsageSnapshot[]>("/api/usage/refresh", { method: "POST", baseUrl }),

  // Processes
  listProcesses: (baseUrl?: string) => requestJson<TrackedProcess[]>("/api/processes", { baseUrl }),
  killProcess: (id: string, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/processes/${encodeURIComponent(id)}/kill`, {
      method: "POST",
      baseUrl,
    }),
  killOrphans: (baseUrl?: string) =>
    requestJson<{ killed: number }>("/api/processes/kill-orphans", {
      method: "POST",
      baseUrl,
    }),

  // Peers & Tunnel
  listPeers: async (baseUrl?: string): Promise<EnvironmentPeer[]> => {
    const data = await requestJson<EnvironmentPeer[] | { peers: EnvironmentPeer[] }>("/api/peers", { baseUrl });
    return Array.isArray(data) ? data : data.peers ?? [];
  },
  generatePairCode: () =>
    requestJson<PairingBundle>("/api/peers/pair-code", { method: "POST" }),
  redeemPairCode: async (pairingCode: string) => {
    const result = await requestJson<{ token: string; environmentId: string }>("/api/peers/redeem", {
      method: "POST",
      body: JSON.stringify({ pairingCode }),
    });
    remember([{ id: result.environmentId, token: result.token, urls: [entry()] }]);
    return result;
  },
  linkPeer: (input: { url?: string; urls?: string[]; pairingCode: string; name?: string }) =>
    requestJson<EnvironmentPeer>("/api/peers/link", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  deletePeer: (id: string) =>
    requestJson<{ ok: boolean }>(`/api/peers/${encodeURIComponent(id)}`, { method: "DELETE" }),
  restartTunnel: () =>
    requestJson<{ ok: boolean; running?: boolean; hostname?: string }>("/api/tunnel/restart", {
      method: "POST",
    }),

  // Settings
  getSettings: (baseUrl?: string) => requestJson<AppSettings>("/api/settings", { baseUrl }),
  patchSettings: (
    patch: Partial<AppSettings> & { tunnelToken?: string | null; voiceApiKey?: string | null },
    baseUrl?: string,
  ) =>
    requestJson<AppSettings>("/api/settings", {
      method: "PATCH",
      body: JSON.stringify(patch),
      baseUrl,
    }),

  // Voice transcription (runs on target computer's daemon using its Gemini REST settings)
  transcribeVoice: (input: { audioBase64: string; mimeType: string }, baseUrl?: string) =>
    requestJson<{ text: string }>("/api/voice/transcribe", {
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),

  // Filesystem & Media
  browseDirectories: (dir?: string, baseUrl?: string) => {
    const qs = dir ? `?dir=${encodeURIComponent(dir)}` : "";
    return requestJson<BrowseDirResponse>(`/api/fs/browse${qs}`, { baseUrl });
  },
  getMediaUrl: (absPath: string, baseUrl?: string) =>
    `${baseUrl ?? getBaseUrl()}/api/media?path=${encodeURIComponent(absPath)}`,

  // Themes
  listThemes: async (): Promise<StoredTheme[]> => {
    const data = await requestJson<unknown>("/api/themes");
    return normalizeDaemonThemes(data);
  },
  importTheme: (id: string, theme: ThemeJsonV1) =>
    requestJson<{ ok: boolean; id?: string }>("/api/themes/import", {
      method: "POST",
      body: JSON.stringify({ id, theme }),
    }),
};

export type WsConnectionState = "connecting" | "connected" | "disconnected";

export class DaemonSocket {
  private ws: WebSocket | null = null;
  private reconnectTimer: number | null = null;
  private pingTimer: number | null = null;
  private attempts = 0;
  private disposed = false;
  reconnected=false;
  get subscriptions(){return this.subscribedThreads.values()}
  private subscribedThreads = new Set<string>();
  private readonly baseOrigin?: string;
  private readonly onMessage: (msg: WsServerMessage) => void;
  private readonly onState?: (state: WsConnectionState) => void;

  constructor(options: {
    baseOrigin?: string;
    onMessage: (msg: WsServerMessage) => void;
    onState?: (state: WsConnectionState) => void;
  }) {
    this.baseOrigin = options.baseOrigin;
    this.onMessage = options.onMessage;
    this.onState = options.onState;
  }

  connect() {
    if (this.disposed) return;
    this.cleanupSocket();
    this.onState?.("connecting");

    try {
      const ws = new WebSocket(getWsUrl(this.baseOrigin));
      this.ws = ws;

      ws.onopen = () => {
        this.reconnected=this.attempts>0;
        this.attempts = 0;
        this.onState?.("connected");
        for (const threadId of this.subscribedThreads) {
          this.send({ type: "subscribe_thread", threadId });
        }
        this.pingTimer = window.setInterval(() => {
          this.send({ type: "ping" });
        }, 25_000);
      };

      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(String(ev.data)) as WsServerMessage;
          this.onMessage(msg);
        } catch {
          // ignore malformed messages
        }
      };

      ws.onclose = () => {
        this.clearPing();
        if (this.disposed) return;
        this.onState?.("disconnected");
        this.scheduleReconnect();
      };

      ws.onerror = () => {
        ws.close();
      };
    } catch {
      this.onState?.("disconnected");
      this.scheduleReconnect();
    }
  }

  send(msg: WsClientMessage) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  subscribeThread(threadId: string, afterSeq?: number) {
    this.subscribedThreads.add(threadId);
    this.send({ type: "subscribe_thread", threadId, afterSeq });
  }

  unsubscribeThread(threadId: string) {
    this.subscribedThreads.delete(threadId);
    this.send({ type: "unsubscribe_thread", threadId });
  }

  private scheduleReconnect() {
    if (this.reconnectTimer !== null) return;
    const delay = Math.min(15_000, 800 * Math.pow(1.6, this.attempts));
    this.attempts += 1;
    this.reconnectTimer = window.setTimeout(() => {
      this.reconnectTimer = null;
      this.connect();
    }, delay);
  }

  private clearPing() {
    if (this.pingTimer !== null) {
      window.clearInterval(this.pingTimer);
      this.pingTimer = null;
    }
  }

  private cleanupSocket() {
    this.clearPing();
    if (this.ws) {
      this.ws.onopen = null;
      this.ws.onmessage = null;
      this.ws.onclose = null;
      this.ws.onerror = null;
      try {
        this.ws.close();
      } catch {
        // ignore
      }
      this.ws = null;
    }
  }

  dispose() {
    this.disposed = true;
    if (this.reconnectTimer !== null) {
      window.clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.cleanupSocket();
  }
}
