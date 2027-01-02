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
  MaintenanceCleanupResult,
  MaintenanceStats,
  PairingBundle,
  ProviderInstance,
  ProviderUsageSnapshot,
  TokenUsageReport,
  SendMessageInput,
  StorageLocation,
  ThemeJsonV1,
  ToolInfo,
  Thread,
  ThreadEvent,
  TrackedProcess,
  UpdateInstanceInput,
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

export function getWsUrl(baseOrigin?: string): string {
  const url = new URL(baseOrigin || entry());
  const token = authFor(url.origin);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.pathname = "/ws";
  url.search = "?subscriptions=explicit";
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
    ...(["/api/bootstrap", "/api/themes", "/api/health", "/api/instances"].includes(path) && !rest.method ? { signal: AbortSignal.timeout(6000) } : {}),
    headers: {
      ...(token ? { Authorization: "Bearer " + token } : {}),
      ...(rest.body && !(rest.body instanceof FormData) && !(rest.body instanceof Blob) ? { "Content-Type": "application/json" } : {}),
      ...headers,
    },
    ...rest,
  });

  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    const text = await res.text().catch(() => "");
    try {
      const body = JSON.parse(text) as { error?: string; message?: string };
      if (body.error) msg = body.error;
      else if (body.message) msg = body.message;
    } catch {
      if (text && !text.trimStart().startsWith("<")) msg = text.slice(0, 200);
    }
    throw Object.assign(new Error(msg), { status: res.status });
  }

  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

export const api = {
  pushKey: () => requestJson<{key: string}>("/api/push/key"),
  push: (subscription: PushSubscription, action: "enable" | "disable" | "check") =>
    requestJson<{enabled: boolean}>("/api/push", {method: "POST", body: JSON.stringify({subscription, action})}),
  health: (baseUrl?: string) => requestJson<{ ok: boolean; version?: string; environmentId: string }>("/api/health", { baseUrl }),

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
  instanceStorage: (id: string, baseUrl?: string) =>
    requestJson<StorageLocation[]>(`/api/instances/${encodeURIComponent(id)}/storage`, { baseUrl }),
  refreshInstance: (id: string, baseUrl?: string) =>
    requestJson<{ instance: ProviderInstance; snapshot: ProviderUsageSnapshot | null }>(
      `/api/instances/${encodeURIComponent(id)}/refresh`,
      {
        method: "POST",
        baseUrl,
      },
    ),

  // ACP Runtimes
  listRuntimes: (baseUrl?: string) => requestJson<AcpRuntimeInfo[]>("/api/runtimes", { baseUrl }),
  checkRuntime: (driver: DriverKind, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}/check`, { method: "POST", baseUrl }),
  updateRuntime: (driver: DriverKind, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}/update`, { method: "POST", baseUrl }),
  /** Installs Node.js first and returns at once. The runtime list tells when it is done. */
  installRuntimeWithNode: (driver: DriverKind, baseUrl?: string) =>
    requestJson<AcpRuntimeInfo>(`/api/runtimes/${driver}/update?installNode=true&background=true`, {
      method: "POST",
      baseUrl,
    }),
  listTools: (baseUrl?: string) => requestJson<ToolInfo[]>("/api/tools", { baseUrl }),
  installTool: (id: string, baseUrl?: string) =>
    requestJson<ToolInfo[]>(`/api/tools/${encodeURIComponent(id)}/install`, { method: "POST", baseUrl }),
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
  historyPage: (id: string, before?: number, baseUrl?: string, signal?: AbortSignal) =>
    requestJson<{ events: ThreadEvent[]; turns: ThreadEvent[]; before: number; commands?: ThreadEvent }>(
      `/api/threads/${encodeURIComponent(id)}/history${before ? "?before=" + before : ""}`,
      { baseUrl, signal: AbortSignal.any([AbortSignal.timeout(20000), ...(signal ? [signal] : [])]) }),
  getThreadEvents: async (id: string, afterSeq?: number, baseUrl?: string, signal?: AbortSignal): Promise<ThreadEvent[]> => {
    const q = afterSeq !== undefined ? `?afterSeq=${afterSeq}` : "";
    const data = await requestJson<ThreadEvent[] | { events: ThreadEvent[] }>(
      `/api/threads/${encodeURIComponent(id)}/events${q}`,
      { baseUrl, signal }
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
      attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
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
  answerForm: (id: string, input: import("@tavcode/shared").FormReply, baseUrl?: string) =>
    requestJson<{ ok: boolean }>(`/api/threads/${encodeURIComponent(id)}/form`, {
      method: "POST", body: JSON.stringify(input), baseUrl,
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
  /** With `automatic`, only what is a few minutes old is read again. */
  refreshUsage: (baseUrl?: string, automatic = false) =>
    requestJson<ProviderUsageSnapshot[]>(`/api/usage/refresh${automatic ? "?automatic=true" : ""}`, { method: "POST", baseUrl }),
  tokenUsage: (days: number, baseUrl?: string) =>
    requestJson<TokenUsageReport>(`/api/usage/tokens?days=${days}`, { baseUrl }),
  /** Reads the logs again first. The first time on a device can take minutes. */
  refreshTokenUsage: (days: number, baseUrl?: string) =>
    requestJson<TokenUsageReport>(`/api/usage/tokens/refresh?days=${days}`, { method: "POST", baseUrl }),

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
  listPeers: () => requestJson<{ local: EnvironmentPeer; peers: EnvironmentPeer[] }>("/api/peers"),
  generatePairCode: () =>
    requestJson<PairingBundle>("/api/peers/pair-code", { method: "POST" }),
  redeemPairCode: async (pairingCode: string) => {
    const result = await requestJson<{ token: string; environmentId: string }>("/api/peers/redeem", {
      method: "POST",
      body: JSON.stringify({ pairingCode }),
    });
    remember([{ id: result.environmentId, token: result.token, urls: [entry()], direct: true }]);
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
    requestJson<{ running?: boolean; hostname?: string; error?: string }>("/api/tunnel/restart", {
      method: "POST",
    }),

  // Settings & Maintenance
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
  getMaintenanceStats: (baseUrl?: string) =>
    requestJson<MaintenanceStats>("/api/maintenance/stats", { baseUrl }),
  runMaintenanceCleanup: (
    options?: { closeIdleAgents?: boolean; cleanTempUploads?: boolean },
    baseUrl?: string,
  ) =>
    requestJson<MaintenanceCleanupResult>("/api/maintenance/cleanup", {
      method: "POST",
      body: JSON.stringify(options ?? {}),
      baseUrl,
    }),

  // Local OS clipboard files fallback (Windows Explorer Ctrl+C -> Ctrl+V)
  readClipboardFiles: () =>
    requestJson<{
      files: Array<{ name: string; mimeType: string; path: string; dataUrl?: string }>;
    }>("/api/clipboard/files"),

  // Save pasted/dropped/picked file to target daemon's temp folder via raw binary stream with progress
  uploadTempFile: (
    file: Blob,
    name: string,
    mimeType: string,
    baseUrl?: string,
    onProgress?: (percent: number) => void,
  ): Promise<{ files: Array<{ name: string; mimeType: string; path: string }> }> => {
    const base = baseUrl ?? getBaseUrl();
    if (base === "offline://device") return Promise.reject(new Error("執行裝置離線"));
    const qs = new URLSearchParams({ name, mimeType: mimeType || "application/octet-stream" });
    const target = `${base}/api/uploads/temp?${qs.toString()}`;
    const token = authFor(baseUrl ?? entry());
    return new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open("POST", target);
      if (token) xhr.setRequestHeader("Authorization", "Bearer " + token);
      xhr.setRequestHeader("Content-Type", "application/octet-stream");
      if (onProgress) {
        xhr.upload.onprogress = (ev) => {
          if (ev.lengthComputable && ev.total > 0) {
            onProgress(Math.min(99, Math.round((ev.loaded / ev.total) * 100)));
          }
        };
      }
      xhr.onload = () => {
        if (xhr.status >= 200 && xhr.status < 300) {
          onProgress?.(100);
          try {
            resolve(JSON.parse(xhr.responseText));
          } catch {
            reject(new Error("伺服器回傳格式錯誤"));
          }
        } else {
          let msg = `${xhr.status} ${xhr.statusText}`;
          try {
            const body = JSON.parse(xhr.responseText) as { error?: string; message?: string };
            if (body.error) msg = body.error;
            else if (body.message) msg = body.message;
          } catch {
            // ignore
          }
          reject(Object.assign(new Error(msg), { status: xhr.status }));
        }
      };
      xhr.onerror = () => reject(new Error("網路錯誤，無法上傳檔案"));
      xhr.onabort = () => reject(new Error("上傳已取消"));
      xhr.send(file);
    });
  },

  uploadTempFiles: (
    files: Array<{ name: string; mimeType: string; dataUrl: string }>,
    baseUrl?: string,
  ) =>
    requestJson<{
      files: Array<{ name: string; mimeType: string; path: string }>;
    }>("/api/uploads/temp", {
      method: "POST",
      body: JSON.stringify({ files }),
      baseUrl,
    }),

  // Voice transcription (runs on target computer's daemon using its Gemini REST settings)
  transcribeVoice: (
    input: { audioBase64: string; mimeType: string; allowEmpty?: boolean },
    baseUrl: string | undefined,
    signal: AbortSignal,
  ) =>
    requestJson<{ text: string }>("/api/voice/transcribe", {
      signal: AbortSignal.any([signal, AbortSignal.timeout(120_000)]),
      method: "POST",
      body: JSON.stringify(input),
      baseUrl,
    }),

  // Filesystem & Media
  /** `typed` asks for an error instead of the home folder when there is no such folder. */
  browseDirectories: (dir?: string, baseUrl?: string, typed = false) => {
    const qs = dir ? `?dir=${encodeURIComponent(dir)}${typed ? "&strict=true" : ""}` : "";
    return requestJson<BrowseDirResponse>(`/api/fs/browse${qs}`, { baseUrl });
  },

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
