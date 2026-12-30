import { exhaustedResetAt } from "@tavcode/shared";
import { fileName, type ConversationFile } from "../lib/conversationFiles";
import { retainPanes, selectPane, type ChatLayout } from "../lib/chatLayout";
import { ThreadSurfaces } from "../lib/threadSurface";
import { cacheHistory, cachedHistory, type HistoryPage } from "../lib/recentHistory";
import { mergeThreadSnapshot, readThreadHistory, upsertSortedThread } from "../lib/threadSnapshot";
import { mergeEvent } from "../lib/mergeEvent";
import { alternative, entry, failOver, resolvePeers, selectEntry } from "../lib/connections";
import { fitSelection } from "../lib/draftSelection";
import { withoutHistoryReplay } from "../lib/historyReplay";
import {
  popMobileSubagent as popMobileSubagentNav,
  pruneMobileSubagentStack,
  pushMobileSubagent as pushMobileSubagentNav,
  type MobileSubagentEntry,
  type MobileSubagentListRestore,
} from "../lib/mobileSubagentNav";
import {
  localNotificationDeduper,
  recoverWebPushSubscription,
  resolveThreadNotification,
  showLocalWebNotification,
  type NotificationTarget,
} from "../lib/webNotifications";
import { useSyncExternalStore } from "react";
import type {
  AcpRuntimeInfo,
  AppSettings,
  DriverKind,
  EnvironmentPeer,
  Project,
  ProviderInstance,
  ProviderUsageSnapshot,
  TokenUsageReport,
  RuntimeMode,
  ThinkingLevel,
  Thread,
  ThreadEvent,
  TrackedProcess,
  WsServerMessage,
} from "@tavcode/shared";
import { api, getWsUrl } from "../lib/api";
import { TOKEN_DAYS } from "../lib/tokens";
import { DaemonSocket, type WsConnectionState } from "../lib/daemonSocket";
import {
  applyTheme,
  loadLocalThemes,
  mergeThemeLists,
  removeLocalTheme,
  resolveTheme,
  saveLocalTheme,
  type StoredTheme,
} from "../lib/theme";

export type SettingsSection = "general" | "appearance" | "voice" | "providers" | "environments" | "processes";

export type SurfaceTab =
  | { id: "preview"; kind: "preview"; title: string; file: ConversationFile; gallery?: ConversationFile[]; index?: number }
  | { id: "tasks"; kind: "tasks"; title: string }
  | { id: "subagents"; kind: "subagents"; title: string }
  | { id: "diff"; kind: "diff"; title: string }
  | { id: "files"; kind: "files"; title: string }
  | { id: string; kind: "subagent"; threadId: string; title: string };

export interface DraftModelSelection {
  providerInstanceId: string;
  model: string;
  thinkingLevel: ThinkingLevel;
  runtimeMode: RuntimeMode;
}

export interface ThreadFilters {
  query: string;
  environmentId: string | "all";
  status: "all" | "active" | "waiting" | "error";
  includeSubagents: boolean;
  showSettled: boolean;
}

export interface ToastNotice {
  id: string;
  message: string;
  tone: "info" | "success" | "error";
}

interface StoreState extends ChatLayout {
  initialized: boolean;
  loading: boolean;
  needsPairing: boolean;
  connectionState: WsConnectionState;
  error: string | null;

  localEnvironment: EnvironmentPeer | null;
  peers: EnvironmentPeer[];
  settings: AppSettings;
  instances: ProviderInstance[];
  instancesByEnv: Record<string, ProviderInstance[]>;
  autoResumeByEnv: Record<string, boolean>;
  runtimes: AcpRuntimeInfo[];
  projects: Project[];
  threads: Thread[];
  usage: ProviderUsageSnapshot[];
  /** Token statistics by device id, read when the page is opened. */
  tokenReports: Record<string, TokenUsageReport>;
  processes: TrackedProcess[];

  /** Cached per-thread event arrays, updated incrementally to avoid unrelated re-renders. */
  eventsByThread: Record<string, ThreadEvent[]>;
  eventsVersion: Record<string, number>;
  eventsLoading: Record<string, boolean>;

  draftSelection: DraftModelSelection;
  filters: ThreadFilters;
  searchMatches: Record<string, { snippet: string; matchCount: number }>;
  searchLoading: boolean;
  inThreadFindRequest: { threadId: string; query: string; nonce: number } | null;

  surfaceOpen: boolean;
  surfaceExpanded: boolean;
  surfaceTabs: SurfaceTab[];
  activeSurfaceTabId: string | null;
  previewOpenedFromSurface: boolean;
  mobileSubagentStack: MobileSubagentEntry[];
  /** The last send, so its conversation can show the end again. A new object each time. */
  lastSend: { threadId: string } | null;
  pendingSubagentListScroll: MobileSubagentListRestore | null;
  autoResumeOverride: Record<string, { key: string; enabled: boolean }>;

  contextCardOpen: boolean;
  settingsOpen: boolean;
  settingsEnvironmentId?: string;
  settingsSection: SettingsSection;
  usageOpen: boolean;
  draftEnvironment: string;
  newThreadCwd: string;

  themes: StoredTheme[];
  activeThemeId: string;
  resolvedAppearance: "light" | "dark";

  favoriteModels: string[];
  toasts: ToastNotice[];
  composerSeed: {
    threadId: string;
    content: string;
    attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
    nonce: number;
  } | null;
}

const DEFAULT_SETTINGS: AppSettings = {
  environmentName: "Local",
  appearance: "system",
  activeThemeId: "default",
  autoStartDaemon: true,
  closeToTray: true,
  notificationsEnabled: true,
  onlyNotifyWhenNeedsYou: true,
  defaultEditor: "vscode-insiders",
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
  remoteAuthEnabled: false,
};

const FAVORITES_KEY = "tavcode.favoriteModels.v1";
const LAST_CWD_KEY = "tavcode.lastCwd.v1";
const THEME_KEY = "tavcode.activeThemeId.v1";
const APPEARANCE_KEY = "tavcode.appearance.v1";

function loadFavorites(): string[] {
  try {
    const raw = localStorage.getItem(FAVORITES_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function saveFavorites(list: string[]) {
  try {
    localStorage.setItem(FAVORITES_KEY, JSON.stringify(list));
  } catch {
    // ignore
  }
}

function loadSavedAppearance(): "light" | "dark" | "system" {
  try {
    const raw = localStorage.getItem(APPEARANCE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") return raw;
  } catch {
    // ignore
  }
  return "system";
}

function loadSavedThemeId(): string {
  try {
    return localStorage.getItem(THEME_KEY) || "default";
  } catch {
    return "default";
  }
}

function loadLastCwd(): string {
  try {
    return localStorage.getItem(LAST_CWD_KEY) || "";
  } catch {
    return "";
  }
}

const initialLocalThemes = loadLocalThemes();
const initialThemeId = loadSavedThemeId();
const initialAppearance = loadSavedAppearance();
const initialThemes = mergeThemeLists([], initialLocalThemes);
const initialTheme = resolveTheme(initialThemes, initialThemeId).theme;

let state: StoreState = {
  initialized: false,
  loading: false,
  needsPairing: false,
  connectionState: "connecting",
  error: null,

  localEnvironment: null,
  peers: [],
  settings: {
    ...DEFAULT_SETTINGS,
    appearance: initialAppearance,
    activeThemeId: initialThemeId,
  },
  instances: [],
  instancesByEnv: {},
  autoResumeByEnv: {},
  runtimes: [],
  projects: [],
  threads: [],
  usage: [],
  tokenReports: {},
  processes: [],

  eventsByThread: {},
  eventsVersion: {},
  eventsLoading: {},

  activeThreadId: null,
  paneIds: [null],
  draftSelection: {
    providerInstanceId: "",
    model: "",
    thinkingLevel: "medium",
    runtimeMode: "full-access",
  },
  filters: {
    query: "",
    environmentId: "all",
    status: "all",
    includeSubagents: false,
    showSettled: false,
  },
  searchMatches: {},
  searchLoading: false,
  inThreadFindRequest: null,

  surfaceOpen: false,
  surfaceExpanded: false,
  surfaceTabs: [],
  activeSurfaceTabId: null,
  previewOpenedFromSurface: false,
  mobileSubagentStack: [],
  lastSend: null,
  pendingSubagentListScroll: null,
  autoResumeOverride: {},

  contextCardOpen: true,
  settingsOpen: false,
  settingsSection: "general",
  usageOpen: false,
  draftEnvironment: localStorage.getItem("draftEnvironment") || "",
  newThreadCwd: loadLastCwd(),

  themes: initialThemes,
  activeThemeId: initialThemeId,
  resolvedAppearance: typeof document !== "undefined" ? applyTheme(initialTheme, initialAppearance) : "light",

  favoriteModels: loadFavorites(),
  toasts: [],
  composerSeed: null,
};

// Granular listener channels so streaming deltas don't re-render sidebar/modals.
const allListeners = new Set<() => void>();
const threadEventListeners = new Map<string, Set<() => void>>();

let socket: DaemonSocket | null = null;
const peerSockets = new Map<string, DaemonSocket>();
let systemMediaBound = false;

function emitAll() {
  for (const l of allListeners) l();
}

function emitThreadEvents(threadId: string) {
  const set = threadEventListeners.get(threadId);
  if (set) {
    for (const l of set) l();
  }
}

function setState(patch: Partial<StoreState>, silentGlobal = false) {
  state = { ...state, ...patch };
  if (!silentGlobal) emitAll();
}

function pushToast(message: string, tone: ToastNotice["tone"] = "info") {
  const id = `toast_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
  setState({ toasts: [...state.toasts.slice(-3), { id, message, tone }] });
  window.setTimeout(() => {
    setState({ toasts: state.toasts.filter((t) => t.id !== id) });
  }, 3200);
}

/** A notice that stays while something runs, until it is told how that ended. */
function runningToast(message: string) {
  const id = `toast_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
  setState({ toasts: [...state.toasts.slice(-3), { id, message, tone: "info" }] });
  return {
    update(message: string) {
      setState({ toasts: state.toasts.map(t => t.id === id ? { ...t, message } : t) });
    },
    finish(message: string, tone: ToastNotice["tone"]) {
      setState({ toasts: state.toasts.filter(t => t.id !== id) });
      pushToast(message, tone);
    },
  };
}

function upsertThread(thread: Thread) {
  const project = state.projects.find((p) => p.environmentId === thread.environmentId && p.id === thread.projectId);
  if (project?.repoKey) thread = { ...thread, projectName: project.name };
  const threads = upsertSortedThread(state.threads, thread);
  if (threads !== state.threads) setState({ threads });
}

let mobileChatOpen = false;

/** Tells the thread's device that its reply was seen, so every other device shows it read too. */
function markViewedRead() {
  const thread = state.threads.find((t) => t.id === state.activeThreadId);
  if (!thread?.unread || state.settingsOpen || state.usageOpen) return;
  // A phone keeps the last thread selected while it only shows the list.
  if (window.innerWidth < 900 && !mobileChatOpen) return;
  if (document.visibilityState !== "visible" || !document.hasFocus()) return;
  const baseUrl = getPeerBaseUrl(thread.environmentId);
  // Out of reach, it stays unread here as well: the other devices still show it so.
  if (baseUrl === "offline://device") return;
  upsertThread({ ...thread, unread: false });
  api.updateThread(thread.id, { unread: false }, baseUrl).then(upsertThread).catch(() => {});
}

type HistoryWindow = Omit<HistoryPage, "events">;
const windows = new Map<string, HistoryWindow>();
const previews = new Map<string, ThreadEvent[]>();
const olderLoads = new Map<string, AbortController>();
function historyKey(thread: Thread) {
  return JSON.stringify([entry(), thread.environmentId, thread.id]);
}
const MAX_CACHED_THREAD_HISTORIES = 8;
const threadLruOrder: string[] = [];

function touchThreadCache(threadId: string) {
  const idx = threadLruOrder.indexOf(threadId);
  if (idx >= 0) threadLruOrder.splice(idx, 1);
  threadLruOrder.push(threadId);
  if (threadLruOrder.length <= MAX_CACHED_THREAD_HISTORIES) return;

  const pinned = new Set<string>();
  for (const id of state.paneIds) if (id) pinned.add(id);
  for (const tab of state.surfaceTabs) {
    if (tab.kind === "subagent") pinned.add(tab.threadId);
  }
  for (const entry of state.mobileSubagentStack) {
    pinned.add(entry.threadId);
  }
  for (const t of state.threads) {
    if (t.status === "running" || t.status === "needs_approval" || t.status === "waiting_subagent") {
      pinned.add(t.id);
    }
  }

  const nextEventsByThread = { ...state.eventsByThread };
  let evictedAny = false;
  for (let i = 0; i < threadLruOrder.length && threadLruOrder.length > MAX_CACHED_THREAD_HISTORIES; ) {
    const candidate = threadLruOrder[i];
    if (pinned.has(candidate)) {
      i += 1;
      continue;
    }
    threadLruOrder.splice(i, 1);
    if (candidate in nextEventsByThread) {
      delete nextEventsByThread[candidate];
      windows.delete(candidate);
      previews.delete(candidate);
      eventCursor.delete(candidate);
      evictedAny = true;
    }
  }
  if (evictedAny) {
    state = { ...state, eventsByThread: nextEventsByThread };
  }
}

function publishHistory(id: string, events: ThreadEvent[]) {
  state = { ...state, eventsByThread: { ...state.eventsByThread, [id]: events },
    eventsVersion: { ...state.eventsVersion, [id]: (state.eventsVersion[id] ?? 0) + 1 } };
  touchThreadCache(id);
  emitThreadEvents(id);
}
function mergedHistory(events: ThreadEvent[]) {
  const merged: ThreadEvent[] = [];
  for (const event of withoutHistoryReplay(events)) mergeEvent(merged, event);
  return merged;
}
const eventCursor = new Map<string, number>();
const eventLoads = new Map<string, AbortController>();
const modelWrites = new Map<string, Promise<boolean>>();

function stopWatching(threadId: string) {
  olderLoads.get(threadId)?.abort();
  eventLoads.get(threadId)?.abort();
  socket?.unsubscribeThread(threadId);
  for (const ps of peerSockets.values()) ps.unsubscribeThread(threadId);
}

const threadSurfaces = new ThreadSurfaces<SurfaceTab>();

/** Stores the panel of the current conversation and returns the next one's. */
function switchSurface(next: string | null, threads: Thread[]) {
  threadSurfaces.save(state.activeThreadId, state);
  const ids = new Set(threads.map(t => t.id));
  const view = threadSurfaces.restore(next, tab => tab.kind !== "subagent" || ids.has(tab.threadId));
  // On a phone the panel is a sheet covering the conversation, so it never reopens by itself.
  return window.innerWidth < 900 ? { ...view, surfaceOpen: false } : view;
}

function watchedSubagents() {
  return [
    ...state.surfaceTabs.flatMap(tab => tab.kind === "subagent" ? [tab.threadId] : []),
    ...state.mobileSubagentStack.map(entry => entry.threadId),
  ];
}

function forgetThread(threadId: string) {
  threadSurfaces.forget(threadId);
  stopWatching(threadId);
  const index = threadLruOrder.indexOf(threadId);
  if (index >= 0) threadLruOrder.splice(index, 1);
  windows.delete(threadId);
  previews.delete(threadId);
  const thread = state.threads.find(t => t.id === threadId);
  if (thread) void cacheHistory(historyKey(thread));
  eventCursor.delete(threadId);
  const { [threadId]: removed, ...eventsByThread } = state.eventsByThread;
  const { [threadId]: version, ...eventsVersion } = state.eventsVersion;
  const { [threadId]: loading, ...eventsLoading } = state.eventsLoading;
  state = { ...state, eventsByThread, eventsVersion, eventsLoading };
  emitThreadEvents(threadId);
}

function reconcileOpenThreads(threads: Thread[]) {
  const ids = new Set(threads.map(t => t.id));
  for (const t of state.threads) if (!ids.has(t.id)) forgetThread(t.id);
  const panes = retainPanes(state, id => id === null || ids.has(id));
  return {
    threads,
    ...panes,
    ...(panes.activeThreadId === state.activeThreadId
      ? { surfaceTabs: state.surfaceTabs.filter(tab => tab.kind !== "subagent" || ids.has(tab.threadId)) }
      : switchSurface(panes.activeThreadId, threads)),
    mobileSubagentStack: pruneMobileSubagentStack(state.mobileSubagentStack, ids),
  };
}

function watchOpenThreads(environmentId: string) {
  const open = new Set(state.paneIds);
  for (const tab of state.surfaceTabs) if (tab.kind === "subagent") open.add(tab.threadId);
  for (const entry of state.mobileSubagentStack) open.add(entry.threadId);
  for (const thread of state.threads) {
    if (open.has(thread.id) && thread.environmentId === environmentId) void appActions.loadThreadEvents(thread.id);
  }
}

function appendOrPatchEvent(event: ThreadEvent, replay?: ThreadEvent[]) {
  const threadId = event.threadId;

  if (event.seq > 0) {
    if (event.seq <= (eventCursor.get(threadId) ?? 0)) return;
    eventCursor.set(threadId, event.seq);
  }
  const nextList = replay ?? state.eventsByThread[threadId]?.slice() ?? [];
  mergeEvent(nextList, event);
  if (replay) return;
  if (event.kind === "assistant_message" || event.kind === "user_message") {
    const thread = state.threads.find(t => t.id === threadId);
    if (thread) void cacheHistory(historyKey(thread), nextList);
  }
  state = {
    ...state,
    eventsByThread: {
      ...state.eventsByThread,
      [threadId]: nextList,
    },
    eventsVersion: {
      ...state.eventsVersion,
      [threadId]: (state.eventsVersion[threadId] ?? 0) + 1,
    },
  };
  emitThreadEvents(threadId);
}

function getPeerBaseUrl(environmentId: string | undefined): string | undefined {
  if (!environmentId || state.localEnvironment?.id === environmentId) return undefined;
  const peer = state.peers.find((p) => p.id === environmentId);
  if (!peer || peer.isLocal || peer.status !== "online" || !peer.activeUrl) return "offline://device";
  return peer.activeUrl.replace(/\/$/, "");
}

/** Runs on this device and every connected one. Returns the names of those that failed. */
async function onEveryDevice(run: (environmentId: string, baseUrl?: string) => Promise<void>): Promise<string[]> {
  const devices = [
    ...(state.localEnvironment ? [state.localEnvironment] : []),
    ...state.peers.filter((p) => !p.isLocal && p.status === "online" && p.activeUrl),
  ];
  const results = await Promise.allSettled(devices.map((device) => run(device.id, getPeerBaseUrl(device.id))));
  return devices.filter((_, i) => results[i].status === "rejected").map((device) => device.name);
}

/** For older background services, which do not send the reply themselves. */
function latestReplyPreview(threadId: string, maxChars = 48): string {
  const events = state.eventsByThread[threadId];
  if (!events?.length) return "";
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const e = events[i];
    if (e.kind !== "assistant_message" && e.kind !== "assistant_delta") continue;
    const raw = String(e.payload.content ?? e.payload.text ?? "");
    const clean = raw
      .replace(/```[\s\S]*?```/g, " [程式碼] ")
      .replace(/`([^`]+)`/g, "$1")
      .replace(/!\[([^\]]*)\]\([^)]+\)/g, "$1")
      .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
      .replace(/^#{1,6}\s+/gm, "")
      .replace(/[*_~>]+/g, "")
      .replace(/\s+/g, " ")
      .trim();
    if (!clean) continue;
    const chars = Array.from(clean);
    return chars.length > maxChars ? chars.slice(0, maxChars).join("") + "…" : clean;
  }
  return "";
}

let pendingNotificationTarget: NotificationTarget | null = null;

function resolveRemoteEnvironmentName(environmentId: string | undefined): string | undefined {
  if (!environmentId || environmentId === state.localEnvironment?.id) return undefined;
  return state.peers.find((p) => p.id === environmentId)?.name;
}

function notifyQuestion(threadId: string, requestId: string, sourceEnvId?: string) {
  if (!state.settings.notificationsEnabled || window.tavcodeDesktop) return;
  const envId = sourceEnvId ?? state.localEnvironment?.id;
  const thread = findThreadForTarget(threadId, envId) ?? findThreadForTarget(threadId);
  const environmentId = thread?.environmentId ?? envId;
  void showLocalWebNotification({
    threadId,
    environmentId,
    environmentName: resolveRemoteEnvironmentName(environmentId),
    threadTitle: thread?.title,
    body: "有問題等你回答",
    kind: "form_request",
    dedupId: requestId,
    onOpenThread: (id, targetEnvId) => appActions.openThreadFromNotification(id, targetEnvId),
  });
}

function findThreadForTarget(threadId: string, environmentId?: string): Thread | undefined {
  if (environmentId) {
    return state.threads.find((t) => t.id === threadId && t.environmentId === environmentId);
  }
  return state.threads.find((t) => t.id === threadId);
}

function tryFulfillPendingNotificationTarget(): boolean {
  if (!pendingNotificationTarget) return false;
  const target = pendingNotificationTarget;
  const thread = findThreadForTarget(target.threadId, target.environmentId);
  if (!thread) return false;
  pendingNotificationTarget = null;
  appActions.selectThread(thread.id);
  appActions.setSurfaceOpen(false);
  if (typeof window !== "undefined") {
    window.dispatchEvent(new Event("tavcode-open-chat"));
  }
  return true;
}

function handleWsMessage(msg: WsServerMessage, sourceEnvId?: string) {
  switch (msg.type) {
    case "hello":
    case "pong":
      break;
    case "thread_upsert":
      {
        const t = msg.thread;
        const previous = state.threads.find(
          (x) => x.id === t.id && (!t.environmentId || x.environmentId === t.environmentId),
        );
        if (previous && previous.status !== t.status) {
          if (previous.status === "needs_approval") {
            localNotificationDeduper.clearKind(t.id, "needs_approval", t.environmentId);
          }
          if (previous.status === "error") {
            localNotificationDeduper.clearKind(t.id, "error", t.environmentId);
          }
        }
        const notice = resolveThreadNotification(previous?.status, t, state.settings, {
          preview: msg.reply ?? latestReplyPreview(t.id),
        });
        const alreadyAsked = notice?.kind === "needs_approval" &&
          localNotificationDeduper.askedRecently(t.id, t.environmentId);
        if (notice && !alreadyAsked) {
          if (window.tavcodeDesktop) {
            if (!document.hasFocus()) {
              void window.tavcodeDesktop.showNotification(t.title, notice.body);
            }
          } else {
            void showLocalWebNotification({
              threadId: t.id,
              environmentId: t.environmentId,
              environmentName: resolveRemoteEnvironmentName(t.environmentId),
              threadTitle: t.title,
              body: notice.body,
              kind: notice.kind,
              onOpenThread: (id, envId) => appActions.openThreadFromNotification(id, envId),
            });
          }
        }
        upsertThread(t);
        tryFulfillPendingNotificationTarget();
      }
      break;
    case "thread_deleted":
      setState(reconcileOpenThreads(state.threads.filter(t => t.id !== msg.threadId)));
      break;
    case "thread_resync":
      void appActions.loadThreadEvents(msg.threadId, true);
      break;
    case "thread_event":
      appendOrPatchEvent(msg.event);
      if (msg.event.kind === "status_change" && msg.event.payload?.status === "stopped") {
        const envId = sourceEnvId ?? state.localEnvironment?.id;
        const target = findThreadForTarget(msg.event.threadId, envId) ?? findThreadForTarget(msg.event.threadId);
        if (target && (target.status === "running" || target.status === "needs_approval" || target.status === "waiting_subagent")) {
          upsertThread({ ...target, status: "stopped" });
        }
      }
      if (msg.event.kind === "form_request") {
        const requestId = msg.event.payload?.requestId;
        notifyQuestion(msg.event.threadId, typeof requestId === "string" && requestId ? requestId : msg.event.id, sourceEnvId);
      }
      break;
    case "form_requested":
      notifyQuestion(msg.threadId, msg.requestId, sourceEnvId);
      break;
    case "instances_updated":
      if (!sourceEnvId) {
        const localId = state.localEnvironment?.id;
        setState({
          instances: msg.instances,
          ...(localId ? { instancesByEnv: { ...state.instancesByEnv, [localId]: msg.instances } } : {}),
        });
        syncDraftSelection(localId);
      } else {
        setState({
          instancesByEnv: { ...state.instancesByEnv, [sourceEnvId]: msg.instances },
        });
        syncDraftSelection(sourceEnvId);
      }
      break;
    case "runtimes_updated":
      if (!sourceEnvId) {
        setState({ runtimes: msg.runtimes });
      }
      break;
    case "usage_updated": {
      const envId = sourceEnvId ?? state.localEnvironment?.id;
      const kept = state.usage.filter((u) => (envId ? u.environmentId !== envId : false));
      setState({ usage: [...kept, ...msg.usage] });
      break;
    }
    case "processes_updated": {
      const envId = sourceEnvId ?? state.localEnvironment?.id;
      const kept = state.processes.filter((p) => (envId ? p.environmentId !== envId : false));
      setState({ processes: [...kept, ...msg.processes] });
      break;
    }
    case "peers_updated":
      if (!sourceEnvId) {
        syncPeerConnections(msg.peers);
      }
      break;
    case "settings_updated":
      if (!sourceEnvId) {
        setState({ settings: msg.settings });
        applyActiveTheme(msg.settings.activeThemeId, msg.settings.appearance);
      } else {
        setState({ autoResumeByEnv: { ...state.autoResumeByEnv, [sourceEnvId]: msg.settings.autoResumeEnabled !== false } });
      }
      break;
  }
}

const NO_INSTANCES: ProviderInstance[] = [];

/** Accounts of one device. Never those of another device while its own are still unknown. */
function instancesFor(environmentId?: string): ProviderInstance[] {
  return !environmentId || environmentId === state.localEnvironment?.id
    ? state.instances
    : state.instancesByEnv[environmentId] ?? NO_INSTANCES;
}

/** Keeps the new chat's account and model on its own device. `changed` skips updates of other devices. */
function syncDraftSelection(changed?: string) {
  const target = state.draftEnvironment || state.localEnvironment?.id;
  if (changed && changed !== target) return;
  const instances = instancesFor(target);
  if (!instances.length) return;
  const draftSelection = fitSelection(instances, state.draftSelection);
  if (draftSelection !== state.draftSelection) setState({ draftSelection });
}

function applyActiveTheme(themeId: string, appearance: "light" | "dark" | "system") {
  const match = resolveTheme(state.themes, themeId);
  const resolved = applyTheme(match.theme, appearance);
  try {
    localStorage.setItem(THEME_KEY, match.id);
    localStorage.setItem(APPEARANCE_KEY, appearance);
  } catch {
    // ignore
  }
  setState({
    activeThemeId: match.id,
    resolvedAppearance: resolved,
    settings: { ...state.settings, activeThemeId: match.id, appearance },
  });
}

function bindSystemMedia() {
  if (systemMediaBound || typeof window === "undefined" || !window.matchMedia) return;
  systemMediaBound = true;
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  mq.addEventListener("change", () => {
    if (state.settings.appearance === "system") {
      applyActiveTheme(state.activeThemeId, "system");
    }
  });
}

/** Pulls and aggregates threads, usage, and processes from online remote peers. */
let switching = false;
let refreshGeneration = 0;
let selectionGeneration = 0;
let draftGeneration = 0;
let peerGeneration = 0;
const peerOrigins = new Map<string, string>();
const peersToRefresh = new Set<string>();
async function syncPeerConnections(peers: EnvironmentPeer[], refreshId?: string) {
  if (refreshId) peersToRefresh.add(refreshId);
  const generation = ++peerGeneration;
  const live = new Map([...peerOrigins].filter(([id]) => peerSockets.get(id)?.connected));
  try {
    peers = await resolvePeers(peers, live, () => generation === peerGeneration);
  } catch (err) {
    console.warn("無法更新裝置清單", err);
    return;
  }
  if (generation !== peerGeneration) return;
  setState({ peers });
  const draftEnv = state.draftEnvironment;
  if (draftEnv && draftEnv !== state.localEnvironment?.id && !peers.some((p) => p.id === draftEnv)) {
    // The device was removed, and its folder means nothing on this one.
    appActions.setNewThreadCwd("", state.localEnvironment?.id);
  }
  const activeRemoteIds = new Set<string>();

  // One slow device must not hold up the others.
  await Promise.all(peers.map(async (peer) => {
    if (peer.isLocal || peer.status !== "online" || !peer.activeUrl) return;
    activeRemoteIds.add(peer.id);
    const baseUrl = peer.activeUrl.replace(/\/$/, "");

    if (live.get(peer.id) === baseUrl && !peersToRefresh.has(peer.id)) return;

    // Fetch remote snapshot safely
    try {
      const before = state.threads;
      const remote = await api.bootstrap(baseUrl);
      if (generation !== peerGeneration) return;
      if (remote.environment.id !== peer.id) throw new Error("裝置識別碼不符");
      peersToRefresh.delete(peer.id);
      const { threads: remoteThreads, usage: remoteUsage, processes: remoteProcesses } = remote;

      const mergedThreads = mergeThreadSnapshot(peer.id, remoteThreads, before, state.threads);

      const mergedUsage = [...state.usage.filter((u) => u.environmentId !== peer.id), ...remoteUsage];

      const mergedProcesses = [
        ...state.processes.filter((p) => p.environmentId !== peer.id),
        ...remoteProcesses,
      ];

      setState({
        instancesByEnv: { ...state.instancesByEnv, [peer.id]: remote.instances ?? [] },
        autoResumeByEnv: { ...state.autoResumeByEnv, [peer.id]: remote.settings.autoResumeEnabled !== false },
        projects: [...state.projects.filter((p) => p.environmentId !== peer.id), ...(remote.projects ?? [])],
        ...reconcileOpenThreads(mergedThreads),
        usage: mergedUsage,
        processes: mergedProcesses,
      });
      tryFulfillPendingNotificationTarget();
      syncDraftSelection(peer.id);
    } catch {
      if (generation !== peerGeneration) return;
      activeRemoteIds.delete(peer.id);
      setState({ peers: state.peers.map((p) => p.id === peer.id ? { ...p, status: "offline", activeUrl: null } : p) });
      return;
    }
    if (peerOrigins.get(peer.id) !== baseUrl) {
      for (const t of state.threads) if (t.environmentId === peer.id) stopWatching(t.id);
      peerSockets.get(peer.id)?.dispose();
      peerSockets.delete(peer.id);
      peerOrigins.set(peer.id, baseUrl);
    }

    // Open WS for live updates if not already open
    if (!peerSockets.has(peer.id)) {
      const ps = new DaemonSocket({
        url: () => getWsUrl(baseUrl),
        onState: status => {
          // Also after the first connection: updates between the snapshot and
          // the subscription would otherwise never arrive.
          if (status === "connected") void syncPeerConnections(state.peers, peer.id);
        },
        onMessage: (msg) => handleWsMessage(msg, peer.id),
      });
      ps.connect();
      peerSockets.set(peer.id, ps);
    }
    watchOpenThreads(peer.id);
  }));
  if (generation !== peerGeneration) return;

  for (const [id, ps] of peerSockets.entries()) {
    if (!activeRemoteIds.has(id)) {
      ps.dispose();
      peerSockets.delete(id);
      peerOrigins.delete(id);
      peersToRefresh.delete(id);
      for (const t of state.threads) if (t.environmentId === id) stopWatching(t.id);
    }
  }
}

let contentSearchTimer: number | null = null;
let contentSearchSeq = 0;

function scheduleContentSearch(rawQuery: string) {
  if (contentSearchTimer !== null) {
    window.clearTimeout(contentSearchTimer);
    contentSearchTimer = null;
  }
  const q = rawQuery.trim();
  const seq = ++contentSearchSeq;
  if (!q) {
    setState({ searchMatches: {}, searchLoading: false });
    return;
  }
  setState({ searchLoading: true, searchMatches: {} });
  contentSearchTimer = window.setTimeout(async () => {
    contentSearchTimer = null;
    try {
      const onlinePeers = state.peers.filter((p) => !p.isLocal && p.status === "online" && p.activeUrl);
      const results = await Promise.all([
        api.searchThreads(q).catch(() => []),
        ...onlinePeers.map((p) =>
          api.searchThreads(q, p.activeUrl!.replace(/\/$/, "")).catch(() => []),
        ),
      ]);
      if (seq !== contentSearchSeq) return;
      const merged: Record<string, { snippet: string; matchCount: number }> = {};
      for (const list of results) {
        for (const hit of list) {
          merged[hit.threadId] = { snippet: hit.snippet, matchCount: hit.matchCount };
        }
      }
      setState({ searchMatches: merged, searchLoading: false });
    } catch {
      if (seq === contentSearchSeq) setState({ searchLoading: false });
    }
  }, 200);
}

function connectPrimary() {
  // Connect WebSocket with auto-reconnect
  if (!socket) {
    socket = new DaemonSocket({
      url: () => getWsUrl(),
      onState: (connectionState) => {
        if (connectionState === "disconnected" && !window.tavcodeDesktop && !switching) {
          switching = true;
          const current = entry();
          void alternative().then(async (url) => {
            if (state.connectionState === "connected" || current !== entry()) return;
            await appActions.refreshAll(url);
          }).catch(() => {
            // No alternative is online. The socket continues retrying.
          }).finally(() => { switching = false; });
        }
        setState({ connectionState });
        if (connectionState === "connected" && (socket?.reconnected || state.error)) {
          void appActions.refreshAll();
          if (socket?.reconnected && typeof window !== "undefined") {
            window.dispatchEvent(new Event("tavcode:reconnected"));
          }
        }
      },
      onMessage: (msg) => handleWsMessage(msg),
    });
    socket.connect();
  }
}

export const appActions = {
  async init() {
    if (state.initialized) return;
    bindSystemMedia();
    // Any change can bring an unread thread into view: selecting it, a finished reply, a new snapshot.
    subscribeAll(markViewedRead);
    window.addEventListener("focus", markViewedRead);
    document.addEventListener("visibilitychange", markViewedRead);
    setState({ loading: true, error: null, initialized: true });

    const invite = new URLSearchParams(location.hash.slice(1));
    if (invite.has("pair")) selectEntry(invite.get("host") || entry());
    const remoteThemes = await api.listThemes().catch(() => [] as StoredTheme[]);
    const mergedThemes = mergeThemeLists(remoteThemes, loadLocalThemes());
    setState({ themes: mergedThemes });

    const params = new URLSearchParams(window.location.search);
    const pairParam = (new URLSearchParams(location.hash.slice(1)).get("pair") || params.get("pair"))?.trim();
    if (pairParam) {
      try {
        await api.redeemPairCode(pairParam);
        params.delete("pair");
        const nextUrl = `${window.location.pathname}${params.toString() ? `?${params.toString()}` : ""}`;
        window.history.replaceState({}, "", nextUrl);
      } catch {
        // fall through to bootstrap / pairing screen
      }
    }

    try {
      const snap = await api.bootstrap().catch(async (error) => {
        if (pairParam || window.tavcodeDesktop) throw error;
        const next = await alternative().catch(() => null);
        if (!next) throw error;
        const snapshot = await api.bootstrap(next);
        failOver(next);
        return snapshot;
      });
      if (window.tavcodeDesktop?.getAutoStart)
        snap.settings.autoStartDaemon = await window.tavcodeDesktop
          .getAutoStart()
          .catch(() => snap.settings.autoStartDaemon);
      const sortedThreads = [...snap.threads].sort(
        (a, b) => Date.parse(b.lastMessageAt || b.updatedAt) - Date.parse(a.lastMessageAt || a.updatedAt),
      );

      const preferredThemeId = localStorage.getItem(THEME_KEY) || snap.settings.activeThemeId || "default";
      const preferredAppearance = localStorage.getItem(APPEARANCE_KEY)
        ? loadSavedAppearance()
        : snap.settings.appearance;

      setState({
        loading: false,
        needsPairing: false,
        error: null,
        localEnvironment: snap.environment,
        draftEnvironment: state.draftEnvironment || snap.environment.id,
        peers: snap.peers.map((p) => ({ ...p, activeUrl: null, status: "offline" })),
        settings: { ...snap.settings, appearance: preferredAppearance, activeThemeId: preferredThemeId },
        instances: snap.instances,
        instancesByEnv: { [snap.environment.id]: snap.instances },
        runtimes: snap.runtimes,
        projects: snap.projects ?? [],
        threads: sortedThreads,
        usage: snap.usage,
        processes: snap.processes,
      });

      applyActiveTheme(preferredThemeId, preferredAppearance);
      syncDraftSelection(snap.environment.id);

      const expectedUsageCount = snap.instances.filter((i) => i.enabled && i.showInUsage).length;
      if (snap.usage.length < expectedUsageCount || snap.usage.every((u) => !u.windows.length)) {
        void appActions.refreshUsage();
      }

      if (!tryFulfillPendingNotificationTarget()) {
        // Restore first top-level thread if any
        const firstRoot =
          sortedThreads.find((t) => t.id === localStorage.getItem("lastThread")) ??
          sortedThreads.find((t) => !t.parentThreadId) ??
          sortedThreads[0];
        if (firstRoot) {
          appActions.selectThread(firstRoot.id);
        }
      }

      if (!window.tavcodeDesktop) {
        void recoverWebPushSubscription(api, snap.environment.id);
      }

      syncPeerConnections(snap.peers);
    } catch (err) {
      const msg = err instanceof Error ? err.message : "無法連線到 tavcode daemon";
      const isUnauthorized = /401|unauthorized/i.test(msg);
      setState({
        loading: false,
        needsPairing: isUnauthorized,
        error: isUnauthorized ? null : msg,
      });
      // Still apply best available theme
      applyActiveTheme(state.activeThemeId, state.settings.appearance);
    }

    connectPrimary();
  },

  async refreshAll(nextEntry?: string) {
    const generation = ++refreshGeneration;
    const origin = entry();
    const before = state.threads;
    const recovering = !state.localEnvironment;
    try {
      const snap = await api.bootstrap(nextEntry);
      if (window.tavcodeDesktop?.getAutoStart)
        snap.settings.autoStartDaemon = await window.tavcodeDesktop
          .getAutoStart()
          .catch(() => snap.settings.autoStartDaemon);
      if (generation !== refreshGeneration || entry() !== origin) return;
      if (nextEntry) {
        if (socket?.connected) return;
        // Commit failover only after bootstrap succeeds. No old subscriptions
        // or pending requests may follow the socket to a different machine.
        failOver(nextEntry);
        ++peerGeneration;
        for (const id of eventLoads.keys()) stopWatching(id);
        for (const ps of peerSockets.values()) ps.dispose();
        peerSockets.clear();
        peerOrigins.clear();
        socket?.dispose();
        socket = null;
      }
      const remoteIds = new Set(snap.peers.map(p => p.id));
      const keepRemote = (row: { environmentId: string }) => remoteIds.has(row.environmentId);
      const threads = mergeThreadSnapshot(snap.environment.id, snap.threads, before, state.threads, keepRemote);
      setState({
        ...reconcileOpenThreads(threads),
        needsPairing: false,
        error: null,
        localEnvironment: snap.environment,
        draftEnvironment: state.draftEnvironment || snap.environment.id,
        peers: snap.peers.map(p => (!nextEntry && state.peers.find(old => old.id === p.id)) ||
          { ...p, activeUrl: null, status: "offline" }),
        settings: { ...snap.settings, appearance: state.settings.appearance, activeThemeId: state.activeThemeId },
        instances: snap.instances,
        instancesByEnv: { ...state.instancesByEnv, [snap.environment.id]: snap.instances },
        runtimes: snap.runtimes,
        projects: [...(snap.projects ?? []), ...state.projects.filter(keepRemote)],
        threads,
        usage: [...snap.usage, ...state.usage.filter(keepRemote)],
        processes: [...snap.processes, ...state.processes.filter(keepRemote)],
      });
      syncDraftSelection(snap.environment.id);
      if (nextEntry) connectPrimary();
      if (!tryFulfillPendingNotificationTarget() && recovering && !selectionGeneration) {
        const last = localStorage.getItem("lastThread");
        const root = threads.find(t => t.id === last) ?? threads.find(t => !t.parentThreadId) ?? threads[0];
        if (root) appActions.selectThread(root.id);
      }
      if (!window.tavcodeDesktop) {
        void recoverWebPushSubscription(api, snap.environment.id);
      }
      watchOpenThreads(snap.environment.id);
      void syncPeerConnections(snap.peers);
    } catch (err) {
      if (!nextEntry && generation === refreshGeneration) setState({ error: err instanceof Error ? err.message : "同步失敗" });
    }
  },

  async refreshThemes() {
    const remoteThemes = await api.listThemes().catch(() => [] as StoredTheme[]);
    const mergedThemes = mergeThemeLists(remoteThemes, loadLocalThemes());
    setState({ themes: mergedThemes });
    applyActiveTheme(state.activeThemeId, state.settings.appearance);
  },

  selectTheme(themeId: string) {
    applyActiveTheme(themeId, state.settings.appearance);
    api.patchSettings({ activeThemeId: themeId }).catch(() => {});
  },

  setAppearance(appearance: "light" | "dark" | "system") {
    applyActiveTheme(state.activeThemeId, appearance);
    api.patchSettings({ appearance }).catch(() => {});
  },

  toggleAppearance() {
    const next = state.resolvedAppearance === "dark" ? "light" : "dark";
    appActions.setAppearance(next);
  },

  async importTheme(entry: StoredTheme) {
    const nextLocal = saveLocalTheme(entry);
    const merged = mergeThemeLists(state.themes, nextLocal);
    setState({ themes: merged });
    applyActiveTheme(entry.id, state.settings.appearance);
    try {
      await api.importTheme(entry.id, entry.theme);
      pushToast(`已匯入主題「${entry.theme.name}」`, "success");
    } catch {
      pushToast(`已在本機套用主題「${entry.theme.name}」`, "info");
    }
  },

  removeTheme(id: string) {
    const nextLocal = removeLocalTheme(id);
    const merged = state.themes.filter((t) => t.id !== id || t.builtin);
    setState({ themes: mergeThemeLists(merged, nextLocal) });
    if (state.activeThemeId === id) {
      applyActiveTheme("default", state.settings.appearance);
    }
  },

  async loadOlder(threadId: string, through?: number, beforePublish?: () => void) {
    const thread = state.threads.find(t => t.id === threadId);
    const page = windows.get(threadId);
    if (!thread || !page?.before || olderLoads.get(threadId)?.signal.aborted === false) return;
    const load = new AbortController();
    olderLoads.set(threadId, load);
    try {
      const base = getPeerBaseUrl(thread.environmentId);
      let before = page.before;
      const chunks: ThreadEvent[][] = [];
      do {
        const next = await api.historyPage(threadId, before, base, load.signal);
        if (load.signal.aborted || windows.get(threadId) !== page) return;
        if (next.before >= before) throw Error("對話紀錄未往前載入");
        chunks.unshift(next.events);
        before = next.before;
      } while (through !== undefined && before > through);
      const turns = page.turns.filter(t => t.seq < before);

      const older = mergedHistory(chunks.flat());
      const current = state.eventsByThread[threadId] ?? [];
      const command = current[0]?.seq < page.before ? current[0] : undefined;
      if (command && command.seq < before) older.unshift(command);
      beforePublish?.();
      windows.set(threadId, {before, turns});
      publishHistory(threadId, older.concat(command ? current.slice(1) : current));
    } catch (error) {
      if (!load.signal.aborted) pushToast(String(error), "error");
    } finally {
      if (olderLoads.get(threadId) === load) olderLoads.delete(threadId);
    }
  },

  async loadThreadEvents(threadId: string, force = false) {
    const thread = state.threads.find(t => t.id === threadId);
    if (!thread) return;
    const baseUrl = getPeerBaseUrl(thread.environmentId);
    if (baseUrl === "offline://device") return;
    const target = baseUrl ? peerSockets.get(thread.environmentId) : socket;
    const previous = eventLoads.get(threadId);
    if (!force && ((previous && !previous.signal.aborted) || target?.hasThread(threadId))) return;
    previous?.abort();
    const load = new AbortController();
    eventLoads.set(threadId, load);
    state = { ...state, eventsLoading: { ...state.eventsLoading, [threadId]: true } };
    emitThreadEvents(threadId);

    try {
      const cursor = eventCursor.get(threadId);
      if (cursor === undefined) {
        const key = historyKey(thread);
        void cachedHistory(key).then(cached => {
          if (!cached?.events.length || load.signal.aborted || eventLoads.get(threadId) !== load || eventCursor.has(threadId)) return;
          previews.set(threadId, cached.events);
          publishHistory(threadId, state.eventsByThread[threadId] ?? []);
        });
        try {
          const page = await api.historyPage(threadId, undefined, baseUrl, load.signal);
          if (load.signal.aborted) return;
          const list = mergedHistory(page.events);
          if (page.commands) list.unshift(page.commands);
          const latest = page.events.reduce((max, e) => (e.seq > max ? e.seq : max), 0);
          eventCursor.set(threadId, latest);
          previews.delete(threadId);
          windows.set(threadId, { before: page.before, turns: page.turns });
          publishHistory(threadId, list);
          if (page.commands || list.some(e => e.payload.status === "commands")) emitAll();
          void cacheHistory(key, list);
          const current = baseUrl ? peerSockets.get(thread.environmentId) : socket;
          current?.subscribeThread(threadId, latest);
          return;
        } catch (error) {
          if (load.signal.aborted) return;
          const status = (error as {status?:number}).status;
          if (status && status < 500 && ![404, 405, 408].includes(status)) throw error;
          // A peer running the previous daemon still serves forward pages.
          previews.delete(threadId);
        }
      }
      const events = await readThreadHistory(cursor, load.signal,
        (after, signal) => api.getThreadEvents(threadId, after, baseUrl, signal));
      if (load.signal.aborted) return;

      if (events.length) {
        const list = state.eventsByThread[threadId]?.slice() ?? [];
        for (const event of cursor === undefined ? withoutHistoryReplay(events) : events) {
          appendOrPatchEvent(event, list);
        }
        eventCursor.set(threadId, events.at(-1)!.seq);
        publishHistory(threadId, list);
      }
      // init() may have created the primary socket while HTTP was in flight.
      const current = baseUrl ? peerSockets.get(thread.environmentId) : socket;
      current?.subscribeThread(threadId, eventCursor.get(threadId) ?? 0);
    } catch (error) {
      if (!load.signal.aborted) pushToast(String(error), "error");
    } finally {
      if (eventLoads.get(threadId) === load) {
        eventLoads.delete(threadId);
        state = { ...state, eventsLoading: { ...state.eventsLoading, [threadId]: false } };
        emitThreadEvents(threadId);
      }
    }
  },

  selectThread(threadId: string | null) {
    appActions.setChatLayout(selectPane(state, threadId));
  },

  setChatLayout({ paneIds, activeThreadId: threadId }: ChatLayout) {
    pendingNotificationTarget = null;
    ++selectionGeneration;
    if (state.paneIds.includes(null) && !paneIds.includes(null)) ++draftGeneration;
    const switched = state.activeThreadId !== threadId;
    if (switched) appActions.closeSurfaceTab("preview");
    const watched = [...state.paneIds, ...watchedSubagents()];
    const surface = switched ? switchSurface(threadId, state.threads) : {};

    localStorage.setItem("lastThread", threadId ?? "");
    const t = state.threads.find(item => item.id === threadId);
    setState({
      paneIds,
      activeThreadId: threadId,
      ...surface,
      ...(switched ? { mobileSubagentStack: [], pendingSubagentListScroll: null } : {}),
      // Visiting a neighbour must not change the project or device of an open draft.
      ...(t && !paneIds.includes(null) ? { newThreadCwd: t.cwd, draftEnvironment: t.environmentId } : {}),
    });
    syncDraftSelection();
    const watching = new Set([...paneIds, ...watchedSubagents()]);
    for (const id of watched) if (id && !watching.has(id)) stopWatching(id);
    if (switched) for (const id of watchedSubagents()) void appActions.loadThreadEvents(id);
    if (threadId) {
      void appActions.loadThreadEvents(threadId);
    }
  },

  setMobileChatOpen(open: boolean) {
    mobileChatOpen = open;
    markViewedRead();
  },

  openThreadFromNotification(threadId: string, environmentId?: string | null) {
    const cleanThreadId = threadId?.trim();
    if (!cleanThreadId) return;
    const cleanEnvId = environmentId?.trim() || undefined;
    const existing = findThreadForTarget(cleanThreadId, cleanEnvId);
    if (existing) {
      pendingNotificationTarget = null;
      appActions.selectThread(existing.id);
      appActions.setSurfaceOpen(false);
      if (typeof window !== "undefined") {
        window.dispatchEvent(new Event("tavcode-open-chat"));
      }
      return;
    }
    pendingNotificationTarget = { threadId: cleanThreadId, environmentId: cleanEnvId };
    if (state.initialized) {
      if (cleanEnvId && cleanEnvId !== state.localEnvironment?.id && state.peers.some((p) => p.id === cleanEnvId)) {
        void syncPeerConnections(state.peers, cleanEnvId);
      } else {
        void appActions.refreshAll();
      }
    }
  },

  recoverWebPush() {
    if (window.tavcodeDesktop) return;
    void recoverWebPushSubscription(api, state.localEnvironment?.id);
  },

  startNewThread() {
    appActions.selectThread(null);
  },

  setNewThreadCwd(cwd: string, draftEnvironment = state.draftEnvironment) {
    setState({ newThreadCwd: cwd, draftEnvironment });
    localStorage.setItem("draftEnvironment", draftEnvironment);
    try {
      localStorage.setItem(LAST_CWD_KEY, cwd);
    } catch {
      // ignore
    }
    syncDraftSelection();
  },

  setDraftSelection(patch: Partial<DraftModelSelection>) {
    setState({ draftSelection: { ...state.draftSelection, ...patch } });
  },

  setFilters(patch: Partial<ThreadFilters>) {
    const nextFilters = { ...state.filters, ...patch };
    setState({ filters: nextFilters });
    if ("query" in patch) {
      scheduleContentSearch(nextFilters.query);
    }
  },

  requestInThreadFind(threadId: string, query: string) {
    setState({ inThreadFindRequest: { threadId, query, nonce: Date.now() } });
  },

  toggleFavoriteModel(key: string) {
    const exists = state.favoriteModels.includes(key);
    const next = exists ? state.favoriteModels.filter((k) => k !== key) : [...state.favoriteModels, key];
    saveFavorites(next);
    setState({ favoriteModels: next });
  },

  async createDraftThread(params: {
    cwd: string;
    prompt: string;
    autoPull?: boolean;
    environmentId?: string;
    isolation?: "shared" | "worktree";
    attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
    schedule?: { resumeAt?: string; reason?: "limit_reached" | "quota_exhausted" | "manual" };
  }) {
    const selection = selectionGeneration;
    const draft = draftGeneration;
    const sel = state.draftSelection;
    const cwd = params.cwd.trim();
    if (!cwd) {
      pushToast("請先選擇或輸入工作目錄路徑", "error");
      return null;
    }
    if (!sel.providerInstanceId) {
      pushToast("尚未設定可用的服務供應商", "error");
      appActions.openSettings("providers", params.environmentId);
      return null;
    }

    // Pin both requests to the same origin even if failover happens mid-creation.
    const remoteUrl = getPeerBaseUrl(params.environmentId);
    const baseUrl = remoteUrl ?? entry();
    try {
      if (remoteUrl === "offline://device") throw new Error("執行裝置離線，請重新選擇");
      if (remoteUrl && params.environmentId) {
        const [health, instances] = await Promise.all([api.health(baseUrl), api.listInstances(baseUrl)]);
        if (health.environmentId !== params.environmentId) throw new Error("執行裝置不符");
        setState({ instancesByEnv: { ...state.instancesByEnv, [params.environmentId]: instances } });
        if (fitSelection(instances, sel) !== sel) {
          syncDraftSelection(params.environmentId);
          throw new Error("這台電腦沒有剛才選的模型，請重新選擇後再送出");
        }
      }
      if (selectionGeneration === selection) appActions.setNewThreadCwd(cwd, params.environmentId);
      const { schedule } = params;
      let thread = await api.createThread(
        {
          cwd,
          environmentId: params.environmentId,
          isolation: params.isolation ?? "shared",
          providerInstanceId: sel.providerInstanceId,
          model: sel.model || undefined,
          thinkingLevel: sel.thinkingLevel,
          runtimeMode: sel.runtimeMode,
          ...(schedule
            ? { title: params.prompt.trim().slice(0, 60) || "排程對話" }
            : { initialPrompt: params.prompt, attachments: params.attachments }),
          autoPull: params.autoPull,
        },
        baseUrl,
      );
      if (schedule) {
        thread = await api.queueAutoResume(thread.id, {
          content: params.prompt,
          attachments: params.attachments,
          reason: schedule.reason ?? "quota_exhausted",
          resumeAt: schedule.resumeAt,
        }, baseUrl);
        pushToast("已排程於額度重置後送出", "success");
      }
      upsertThread(thread);
      if (draft === draftGeneration && state.paneIds.includes(null)) {
        // The send may finish while the user is typing in another pane.
        appActions.setChatLayout({
          paneIds: state.paneIds.map(id => id ?? thread.id),
          activeThreadId: state.activeThreadId ?? thread.id,
        });
        if (state.activeThreadId !== thread.id) void appActions.loadThreadEvents(thread.id);
      }
      return thread;
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "建立對話失敗", "error");
      return null;
    }
  },

  async queueAutoResume(
    threadId: string,
    content: string,
    options?: {
      attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
      reason?: "limit_reached" | "quota_exhausted" | "manual";
      resumeAt?: string;
    },
  ) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.queueAutoResume(
        threadId,
        {
          content,
          attachments: options?.attachments,
          reason: options?.reason,
          resumeAt: options?.resumeAt,
        },
        baseUrl,
      );
      upsertThread(updated);
      return true;
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "追加排程失敗", "error");
      return false;
    }
  },

  async removeAutoResumeItem(threadId: string, itemId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.removeAutoResumeItem(threadId, itemId, baseUrl);
      upsertThread(updated);
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "移除失敗", "error");
    }
  },

  async editAutoResumeItem(
    threadId: string,
    item: {
      id: string;
      content: string;
      attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
    },
  ) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.removeAutoResumeItem(threadId, item.id, baseUrl);
      upsertThread(updated);
      const validAttachments = (item.attachments ?? []).filter(
        (a) => typeof a.dataUrl === "string" || typeof a.path === "string",
      );
      setState({
        composerSeed: {
          threadId,
          content: item.content,
          attachments: validAttachments.length ? validAttachments : undefined,
          nonce: Date.now(),
        },
      });
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "撤回編輯失敗", "error");
    }
  },

  consumeComposerSeed(nonce: number) {
    if (state.composerSeed?.nonce === nonce) setState({ composerSeed: null });
  },

  async withdrawQueuedMessage(threadId: string, eventId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const res = await api.withdrawQueuedMessage(threadId, eventId, baseUrl);
      const validAttachments = (res.attachments ?? []).filter(
        (a) => typeof a.dataUrl === "string" || typeof a.path === "string",
      );
      setState({
        composerSeed: {
          threadId,
          content: res.content,
          attachments: validAttachments.length ? validAttachments : undefined,
          nonce: Date.now(),
        },
      });
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "訊息已開始處理，無法撤回", "error");
    }
  },

  setAutoResumeOverride(scopeId: string, key: string, enabled: boolean) {
    setState({ autoResumeOverride: { ...state.autoResumeOverride, [scopeId]: { key, enabled } } });
  },

  async cancelAutoResume(threadId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.cancelAutoResume(threadId, baseUrl);
      upsertThread(updated);
      const resetAt = thread ? getQuotaExhaustedResetAt(thread.providerInstanceId, thread.environmentId) : undefined;
      if (thread && resetAt) {
        setState({
          autoResumeOverride: {
            ...state.autoResumeOverride,
            [threadId]: { key: `${thread.providerInstanceId}:${resetAt}`, enabled: false },
          },
        });
      }
      pushToast("已取消自動恢復", "info");
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "取消失敗", "error");
    }
  },

  async triggerAutoResumeNow(threadId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.triggerAutoResumeNow(threadId, baseUrl);
      upsertThread(updated);
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "立即送出失敗", "error");
    }
  },

  async sendMessage(
    threadId: string,
    content: string,
    options?: {
      attachments?: Array<{ name: string; mimeType: string; dataUrl?: string; path?: string }>;
      mode?: "queue" | "steer";
    },
  ) {
    const pending = modelWrites.get(threadId);
    if (pending && !(await pending)) return false;
    const thread = state.threads.find(t => t.id === threadId);
    if (!thread) return false;
    const baseUrl = getPeerBaseUrl(thread.environmentId);
    setState({ lastSend: { threadId } });
    try {
      await api.sendMessage(
        threadId,
        {
          content,
          attachments: options?.attachments,
          mode: options?.mode,
          expectedSelection: {
            model: thread.model,
            thinkingLevel: thread.thinkingLevel,
            runtimeMode: thread.runtimeMode,
            providerInstanceId: thread.providerInstanceId,
          },
        },
        baseUrl,
      );
      return true;
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "傳送訊息失敗", "error");
      return false;
    }
  },

  async stopThread(threadId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      await api.stopThread(threadId, baseUrl);
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "停止失敗", "error");
    }
  },

  async approveTool(
    threadId: string,
    requestId: string,
    decision: "approve" | "approve_always" | "deny" | "deny_always",
    optionId?: string,
  ) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      await api.approveTool(threadId, { requestId, decision, ...(optionId ? { optionId } : {}) }, baseUrl);
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "回應核准失敗", "error");
    }
  },

  async updateThreadModel(
    threadId: string,
    patch: Partial<Pick<Thread, "providerInstanceId" | "model" | "thinkingLevel" | "runtimeMode">>,
  ) {
    const previous = modelWrites.get(threadId);
    const write = async () => {
      if (previous && !(await previous)) return false;
      const thread = state.threads.find(t => t.id === threadId);
      if (!thread) return false;
      const inst = patch.providerInstanceId
        ? instancesFor(thread.environmentId).find((i) => i.id === patch.providerInstanceId)
        : undefined;
      const optimistic: Thread = {
        ...thread,
        ...patch,
        ...(inst
          ? {
              providerInstanceId: inst.id,
              providerInstanceName: inst.displayName || inst.name,
              providerDriver: inst.driver,
              providerBadge: inst.badge,
            }
          : {}),
      };
      upsertThread(optimistic);
      const baseUrl = getPeerBaseUrl(thread.environmentId);
      try {
        const updated = await api.updateThread(threadId, patch, baseUrl);
        if (state.threads.some(t => t.id === threadId)) upsertThread(updated);
        return true;
      } catch (err) {
        if (state.threads.some(t => t.id === threadId)) upsertThread(thread);
        pushToast(err instanceof Error ? err.message : "更新模型設定失敗", "error");
        return false;
      }
    };
    const pending = write();
    modelWrites.set(threadId, pending);
    try {
      await pending;
    } finally {
      if (modelWrites.get(threadId) === pending) modelWrites.delete(threadId);
    }
  },

  async deleteThread(threadId: string) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      await api.deleteThread(threadId, baseUrl);
      setState(reconcileOpenThreads(state.threads.filter(t => t.id !== threadId)));
      pushToast("已刪除對話", "success");
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "刪除對話失敗", "error");
    }
  },

  async organizeThread(
    threadId: string,
    input: { action: "settle" | "unsettle" | "rename"; title?: string },
  ) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      const updated = await api.organizeThread(threadId, input, baseUrl);
      upsertThread(updated);
      if (input.action === "settle") pushToast("已結案收納", "success");
      else if (input.action === "unsettle") pushToast("已重新開啟對話", "success");
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "更新對話狀態失敗", "error");
    }
  },

  async submitSecret(
    threadId: string,
    input: { requestId: string; value?: string; cancelled?: boolean },
  ) {
    const thread = state.threads.find((t) => t.id === threadId);
    const baseUrl = getPeerBaseUrl(thread?.environmentId);
    try {
      await api.submitSecret(threadId, input, baseUrl);
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "提交密鑰失敗", "error");
    }
  },

  openPreview(file: ConversationFile, gallery?: ConversationFile[], index?: number) {
    const list = gallery && gallery.length > 0 ? gallery : undefined;
    const idx = list ? Math.max(0, Math.min(index ?? list.indexOf(file), list.length - 1)) : undefined;
    const current = list && idx !== undefined ? list[idx] : file;
    const tab: SurfaceTab = { id: "preview", kind: "preview", title: fileName(current), file: current, gallery: list, index: idx };
    const openedFromSurface = state.surfaceOpen && state.activeSurfaceTabId !== "preview";
    setState({
      surfaceOpen: true, activeSurfaceTabId: tab.id,
      previewOpenedFromSurface: openedFromSurface,
      surfaceTabs: [...state.surfaceTabs.filter(item => item.kind !== "preview"), tab],
    });
  },

  closeMobilePreview() {
    const nextTabs = state.surfaceTabs.filter((t) => t.id !== "preview");
    const nextActive = state.activeSurfaceTabId === "preview"
      ? (nextTabs[nextTabs.length - 1]?.id ?? null)
      : state.activeSurfaceTabId;
    setState({
      surfaceOpen: false,
      previewOpenedFromSurface: false,
      surfaceTabs: nextTabs,
      activeSurfaceTabId: nextActive,
    });
  },

  setPreviewIndex(index: number) {
    const current = state.surfaceTabs.find((item): item is Extract<SurfaceTab, { kind: "preview" }> => item.kind === "preview");
    if (!current?.gallery?.length) return;
    const nextIdx = (index + current.gallery.length) % current.gallery.length;
    const nextFile = current.gallery[nextIdx];
    const nextTab: SurfaceTab = { ...current, file: nextFile, title: fileName(nextFile), index: nextIdx };
    setState({
      surfaceTabs: state.surfaceTabs.map((item) => (item.kind === "preview" ? nextTab : item)),
    });
  },

  // Surface drawer
  openSurface(kind: "tasks" | "subagents" | "diff" | "files") {
    const titles = { tasks: "背景作業", subagents: "子代理", diff: "變更", files: "檔案" };
    const existing = state.surfaceTabs.find((t) => t.id === kind);
    const nextTabs = existing
      ? state.surfaceTabs
      : [...state.surfaceTabs, { id: kind, kind, title: titles[kind] } as SurfaceTab];
    setState({
      surfaceOpen: true,
      surfaceTabs: nextTabs,
      activeSurfaceTabId: kind,
    });
  },

  openSubagentTab(thread: Thread, options?: { fromList?: boolean; listScrollTop?: number }) {
    const isMobile = typeof window !== "undefined" && window.innerWidth < 900;
    if (isMobile) {
      const next = pushMobileSubagentNav(
        {
          stack: state.mobileSubagentStack,
          surfaceOpen: state.surfaceOpen,
          activeSurfaceTabId: state.activeSurfaceTabId,
          pendingListScroll: state.pendingSubagentListScroll,
        },
        {
          threadId: thread.id,
          fromList: options?.fromList,
          listParentThreadId: thread.parentThreadId || state.activeThreadId || undefined,
          listScrollTop: options?.listScrollTop,
        },
      );
      setState({
        mobileSubagentStack: next.stack,
        surfaceOpen: next.surfaceOpen,
        pendingSubagentListScroll: next.pendingListScroll,
      });
      void appActions.loadThreadEvents(thread.id);
      return;
    }

    const tabId = `sub_${thread.id}`;
    const existing = state.surfaceTabs.find((t) => t.id === tabId);
    const nextTabs = existing
      ? state.surfaceTabs
      : [
          ...state.surfaceTabs,
          {
            id: tabId,
            kind: "subagent",
            threadId: thread.id,
            title: thread.title || thread.id,
          } as SurfaceTab,
        ];
    setState({
      surfaceOpen: true,
      surfaceTabs: nextTabs,
      activeSurfaceTabId: tabId,
    });
    void appActions.loadThreadEvents(thread.id);
  },

  popMobileSubagent() {
    const { next, popped, reopenSubagentList } = popMobileSubagentNav({
      stack: state.mobileSubagentStack,
      surfaceOpen: state.surfaceOpen,
      activeSurfaceTabId: state.activeSurfaceTabId,
      pendingListScroll: state.pendingSubagentListScroll,
    });
    if (!popped) return;
    const stillOpen =
      popped.threadId === state.activeThreadId ||
      next.stack.some((entry) => entry.threadId === popped.threadId) ||
      state.surfaceTabs.some((tab) => tab.kind === "subagent" && tab.threadId === popped.threadId);
    if (!stillOpen) {
      stopWatching(popped.threadId);
    }
    if (reopenSubagentList) {
      const hasSubagentsTab = state.surfaceTabs.some((t) => t.id === "subagents");
      const nextTabs = hasSubagentsTab
        ? state.surfaceTabs
        : [...state.surfaceTabs, { id: "subagents", kind: "subagents", title: "子代理" } as SurfaceTab];
      setState({
        mobileSubagentStack: next.stack,
        surfaceOpen: true,
        surfaceTabs: nextTabs,
        activeSurfaceTabId: "subagents",
        pendingSubagentListScroll: next.pendingListScroll,
      });
    } else {
      setState({
        mobileSubagentStack: next.stack,
        surfaceOpen: next.surfaceOpen,
        pendingSubagentListScroll: null,
      });
    }
  },

  popMobileOverlay() {
    if (state.mobileSubagentStack.length > 0 && state.surfaceOpen) {
      if (state.activeSurfaceTabId === "preview") {
        appActions.closeMobilePreview();
      } else {
        setState({ surfaceOpen: false });
      }
      return;
    }
    if (state.mobileSubagentStack.length > 0) {
      appActions.popMobileSubagent();
      return;
    }
    if (state.surfaceOpen) {
      if (state.activeSurfaceTabId === "preview") {
        appActions.closeMobilePreview();
      } else {
        setState({ surfaceOpen: false });
      }
    }
  },

  clearMobileSubagents() {
    for (const entry of state.mobileSubagentStack) {
      const stillOpen =
        entry.threadId === state.activeThreadId ||
        state.surfaceTabs.some((tab) => tab.kind === "subagent" && tab.threadId === entry.threadId);
      if (!stillOpen) {
        stopWatching(entry.threadId);
      }
    }
    if (state.mobileSubagentStack.length > 0 || state.pendingSubagentListScroll) {
      setState({ mobileSubagentStack: [], pendingSubagentListScroll: null });
    }
  },

  consumePendingSubagentListScroll(parentThreadId: string): number | null {
    const pending = state.pendingSubagentListScroll;
    if (!pending || pending.parentThreadId !== parentThreadId) return null;
    state = { ...state, pendingSubagentListScroll: null };
    return pending.scrollTop;
  },

  closeSurfaceTab(tabId: string) {
    const idx = state.surfaceTabs.findIndex((t) => t.id === tabId);
    if (idx === -1) return;
    const removed = state.surfaceTabs[idx];
    if (removed.kind === "subagent" && !state.paneIds.includes(removed.threadId)) {
      stopWatching(removed.threadId);
    }
    const nextTabs = state.surfaceTabs.filter((t) => t.id !== tabId);
    let nextActive = state.activeSurfaceTabId;
    if (nextActive === tabId) {
      nextActive = nextTabs[Math.min(idx, nextTabs.length - 1)]?.id ?? null;
    }
    setState({
      surfaceTabs: nextTabs,
      activeSurfaceTabId: nextActive,
      surfaceOpen: nextTabs.length > 0 ? state.surfaceOpen : false,
    });
  },

  setActiveSurfaceTab(tabId: string) {
    setState({ activeSurfaceTabId: tabId, surfaceOpen: true });
  },

  toggleSurface() {
    setState({ surfaceOpen: !state.surfaceOpen });
  },

  setSurfaceOpen(open: boolean) {
    setState({ surfaceOpen: open });
  },

  toggleSurfaceExpanded() {
    setState({ surfaceExpanded: !state.surfaceExpanded });
  },

  toggleContextCard() {
    setState({ contextCardOpen: !state.contextCardOpen });
  },

  // Modals
  openSettings(section: SettingsSection = "general", settingsEnvironmentId?: string) {
    setState({ settingsOpen: true, settingsSection: section, settingsEnvironmentId });
  },
  closeSettings() {
    setState({ settingsOpen: false });
  },
  setSettingsSection(section: SettingsSection) {
    setState({ settingsSection: section });
  },

  openUsage() {
    setState({ usageOpen: true });
    void appActions.refreshUsage(true);
  },
  closeUsage() {
    setState({ usageOpen: false });
  },

  /** `automatic` is for a view that opened: quiet, and only for old numbers. */
  async refreshUsage(automatic = false) {
    try {
      const onlinePeers = state.peers.filter((p) => !p.isLocal && p.status === "online" && p.activeUrl);
      const [localUsage, ...peerResults] = await Promise.all([
        api.refreshUsage(undefined, automatic),
        ...onlinePeers.map((p) =>
          api.refreshUsage(p.activeUrl!.replace(/\/$/, ""), automatic).catch(() => null),
        ),
      ]);
      const refreshedPeerIds = new Set<string>();
      const refreshedRemote: ProviderUsageSnapshot[] = [];
      onlinePeers.forEach((p, idx) => {
        const res = peerResults[idx];
        if (res) {
          refreshedPeerIds.add(p.id);
          refreshedRemote.push(...res);
        }
      });
      const localId = state.localEnvironment?.id;
      const keptOther = state.usage.filter(
        (u) => u.environmentId !== localId && !refreshedPeerIds.has(u.environmentId),
      );
      setState({ usage: [...localUsage, ...refreshedRemote, ...keptOther] });
    } catch (err) {
      if (!automatic) pushToast(err instanceof Error ? err.message : "重新整理額度失敗", "error");
    }
  },

  async refreshTokenUsage() {
    const onlinePeers = state.peers.filter((p) => !p.isLocal && p.status === "online" && p.activeUrl);
    const online = new Set([state.localEnvironment?.id, ...onlinePeers.map((p) => p.id)]);
    setState({
      tokenReports: Object.fromEntries(Object.entries(state.tokenReports).filter(([id]) => online.has(id))),
    });
    const keep = (report: TokenUsageReport) =>
      setState({ tokenReports: { ...state.tokenReports, [report.environmentId]: report } });
    // Show what each device already counted, then what it finds in newer logs.
    const results = await Promise.allSettled(
      [undefined, ...onlinePeers.map((p) => p.activeUrl!.replace(/\/$/, ""))].map(async (base) => {
        keep(await api.tokenUsage(TOKEN_DAYS, base));
        keep(await api.refreshTokenUsage(TOKEN_DAYS, base));
      }),
    );
    const failed = results.find((r) => r.status === "rejected");
    if (!failed) return;
    const outdated = (failed.reason as { status?: number }).status === 404;
    pushToast(outdated ? "有裝置的 tavcode 版本太舊，沒有算進 Token 統計"
      : failed.reason instanceof Error ? failed.reason.message : "讀取 Token 統計失敗", "error");
  },

  async redeemPairingCode(code: string) {
    await api.redeemPairCode(code.trim());
    socket?.dispose();
    socket = null;
    setState({ needsPairing: false, error: null });
    state = { ...state, initialized: false };
    await appActions.init();
  },

  async refreshInstances(environmentId?: string) {
    try {
      const localId = state.localEnvironment?.id;
      if (environmentId && environmentId !== localId) {
        const baseUrl = getPeerBaseUrl(environmentId);
        if (!baseUrl || baseUrl === "offline://device") return;
        const remoteInstances = await api.listInstances(baseUrl);
        setState({ instancesByEnv: { ...state.instancesByEnv, [environmentId]: remoteInstances } });
        syncDraftSelection(environmentId);
        return;
      }
      const instances = await api.listInstances();
      setState({
        instances,
        ...(localId ? { instancesByEnv: { ...state.instancesByEnv, [localId]: instances } } : {}),
      });
      syncDraftSelection(localId);
    } catch {
      // ignore
    }
  },

  async refreshRuntimes() {
    try {
      const runtimes = await api.listRuntimes();
      setState({ runtimes });
    } catch {
      // ignore
    }
  },

  async refreshProcesses() {
    await onEveryDevice(async (environmentId, baseUrl) => {
      const listed = await api.listProcesses(baseUrl);
      setState({ processes: [...state.processes.filter((p) => p.environmentId !== environmentId), ...listed] });
    });
  },

  async killOrphans() {
    const withOrphans = new Set(state.processes.filter((p) => p.status === "orphan").map((p) => p.environmentId));
    let killed = 0;
    const failed = await onEveryDevice(async (environmentId, baseUrl) => {
      if (withOrphans.has(environmentId)) killed += (await api.killOrphans(baseUrl)).killed;
    });
    await appActions.refreshProcesses();
    return { killed, failed };
  },

  async refreshPeers() {
    try {
      const { local, peers } = await api.listPeers();
      if (local?.id === state.localEnvironment?.id) setState({ localEnvironment: local });
      await syncPeerConnections(peers);
    } catch {
      // ignore
    }
  },

  async updateSettings(
    patch: Partial<AppSettings> & { tunnelToken?: string | null; voiceApiKey?: string | null },
    environmentId?: string,
  ) {
    try {
      const baseUrl = environmentId ? getPeerBaseUrl(environmentId) : undefined;
      if (baseUrl === "offline://device") throw new Error("目標裝置目前離線");
      if (!baseUrl && patch.autoStartDaemon !== undefined && window.tavcodeDesktop)
        await window.tavcodeDesktop.setAutoStart(patch.autoStartDaemon);
      const updated = await api.patchSettings(patch, baseUrl);
      if (!baseUrl) {
        setState({ settings: updated });
        if (patch.appearance || patch.activeThemeId) {
          applyActiveTheme(updated.activeThemeId, updated.appearance);
        }
      }
      pushToast("已儲存設定", "success");
      return updated;
    } catch (err) {
      pushToast(err instanceof Error ? err.message : "儲存設定失敗", "error");
      return null;
    }
  },

  async transcribeVoice(
    audioBase64: string,
    mimeType: string,
    environmentId: string | undefined,
    signal: AbortSignal,
    allowEmpty?: boolean,
  ) {
    const baseUrl = getPeerBaseUrl(environmentId);
    if (baseUrl === "offline://device") throw new Error("該對話所屬電腦目前離線，無法進行語音轉寫");
    const res = await api.transcribeVoice({ audioBase64, mimeType, allowEmpty }, baseUrl, signal);
    return res.text;
  },

  toast: pushToast,
  runningToast,
  dismissToast(id: string) {
    setState({ toasts: state.toasts.filter((t) => t.id !== id) });
  },

  getPeerBaseUrl(envId: string | undefined) {
    return getPeerBaseUrl(envId);
  },

  getState() {
    return state;
  },
};

export function autoResumeEnabled(environmentId?: string) {
  return environmentId && environmentId !== state.localEnvironment?.id
    ? state.autoResumeByEnv[environmentId] !== false
    : state.settings.autoResumeEnabled !== false;
}

export function getQuotaExhaustedResetAt(providerInstanceId?: string, environmentId?: string): string | undefined {
  if (!providerInstanceId) return undefined;
  const targetEnvId = environmentId || state.draftEnvironment || state.localEnvironment?.id;
  const snap = state.usage.find(
    (u) =>
      u.providerInstanceId === providerInstanceId &&
      (!targetEnvId || u.environmentId === targetEnvId),
  );
  return exhaustedResetAt(snap);
}

function subscribeAll(cb: () => void) {
  allListeners.add(cb);
  return () => allListeners.delete(cb);
}

export function useAppStore(): StoreState {
  return useSyncExternalStore(subscribeAll, () => state);
}

export function useProviderInstances(environmentId?: string) {
  return useSyncExternalStore(subscribeAll, () => instancesFor(environmentId));
}

export function useAutoResumeEnabled(environmentId: string) {
  return useSyncExternalStore(subscribeAll, () => autoResumeEnabled(environmentId));
}

/** Narrow subscription for a single thread's streaming event list. */
export function useThreadEvents(threadId: string | null | undefined): {
  events: ThreadEvent[];
  previewEvents?: ThreadEvent[];
  historyWindow?: HistoryWindow;
  loading: boolean;
} {
  const version = useSyncExternalStore(
    (cb) => {
      if (!threadId) return () => {};
      let set = threadEventListeners.get(threadId);
      if (!set) {
        set = new Set();
        threadEventListeners.set(threadId, set);
      }
      set.add(cb);
      return () => {
        set?.delete(cb);
        if (!set?.size) threadEventListeners.delete(threadId);
      };
    },
    () =>
      threadId ? `${state.eventsVersion[threadId] ?? 0}:${state.eventsLoading[threadId] ? 1 : 0}` : "0:0",
  );
  void version;
  if (!threadId) return { events: EMPTY_EVENTS, loading: false };
  return {
    events: state.eventsByThread[threadId] ?? EMPTY_EVENTS,
    previewEvents: previews.get(threadId),
    historyWindow: windows.get(threadId),
    loading: Boolean(state.eventsLoading[threadId]),
  };
}

const EMPTY_EVENTS: ThreadEvent[] = [];

export function getDriverLabel(driver: DriverKind): string {
  switch (driver) {
    case "claude":
      return "Claude";
    case "codex":
      return "Codex";
    case "antigravity":
      return "Antigravity";
  }
}
