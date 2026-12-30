import { failureNotice } from "@tavcode/shared";
import type { AppSettings, Thread } from "@tavcode/shared";

export type NotificationPermissionState = "granted" | "denied" | "default" | "unsupported";
export type WebNotificationKind = "needs_approval" | "error" | "completed" | "form_request";

export interface NotificationCapabilities {
  isDesktopApp: boolean;
  isSecureContext: boolean;
  hasNotificationApi: boolean;
  hasServiceWorker: boolean;
  hasPushManager: boolean;
  isIosBrowserNotStandalone: boolean;
  permission: NotificationPermissionState;
  canUseWebNotifications: boolean;
  canUseWebPush: boolean;
}

export interface NotificationTarget {
  threadId: string;
  environmentId?: string;
}

export interface PushApiClient {
  pushKey: () => Promise<{ key: string }>;
  push: (subscription: PushSubscription, action: "enable" | "disable" | "check") => Promise<{ enabled: boolean }>;
}

const PUSH_WANTED_KEY = "tavcode.webPush.wanted";
const PUSH_ENV_KEY = "tavcode.webPush.envId";
const DEFAULT_DEDUP_WINDOW_MS = 5_000;

let activePushEnvironmentId: string | null = null;

function readStorage(key: string): string | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage.getItem(key) : null;
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string | null): void {
  try {
    if (typeof localStorage === "undefined") return;
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // ignore storage quota / private mode errors
  }
}

export function buildNotificationTag(threadId: string, environmentId?: string): string {
  if (!threadId) return "tavcode";
  return environmentId ? `tavcode:${environmentId}:${threadId}` : `tavcode:${threadId}`;
}

export function parseNotificationHash(hash: string): NotificationTarget | null {
  const clean = hash.startsWith("#") ? hash.slice(1) : hash;
  if (!clean) return null;
  const params = new URLSearchParams(clean);
  const threadId = params.get("thread")?.trim();
  if (!threadId) return null;
  const environmentId = params.get("env")?.trim() || undefined;
  return { threadId, environmentId };
}

export function urlBase64ToUint8Array(base64String: string): Uint8Array<ArrayBuffer> {
  const trimmed = base64String.trim();
  const padding = "=".repeat((4 - (trimmed.length % 4)) % 4);
  const base64 = (trimmed + padding).replace(/-/g, "+").replace(/_/g, "/");
  const raw = atob(base64);
  const bytes = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i++) {
    bytes[i] = raw.charCodeAt(i);
  }
  return bytes;
}

export function sameApplicationServerKey(
  existingKey: ArrayBuffer | ArrayBufferView | null | undefined,
  expectedBase64Url: string,
): boolean {
  if (!existingKey || !expectedBase64Url) return false;
  try {
    const expected = urlBase64ToUint8Array(expectedBase64Url);
    const actual = existingKey instanceof ArrayBuffer
      ? new Uint8Array(existingKey)
      : new Uint8Array(existingKey.buffer, existingKey.byteOffset, existingKey.byteLength);
    if (actual.length !== expected.length) return false;
    for (let i = 0; i < actual.length; i++) {
      if (actual[i] !== expected[i]) return false;
    }
    return true;
  } catch {
    return false;
  }
}

export function getNotificationCapabilities(): NotificationCapabilities {
  const hasWindow = typeof window !== "undefined";
  const hasNavigator = typeof navigator !== "undefined";
  const isDesktopApp = Boolean(hasWindow && (window as unknown as { tavcodeDesktop?: unknown }).tavcodeDesktop);
  const isSecureContext = hasWindow ? window.isSecureContext !== false : false;
  const hasNotificationApi = hasWindow && "Notification" in window;
  const hasServiceWorker = hasNavigator && "serviceWorker" in navigator;
  const hasPushManager = hasWindow && "PushManager" in window;

  const ua = hasNavigator ? navigator.userAgent || "" : "";
  const isIos = /iPad|iPhone|iPod/.test(ua) ||
    (hasNavigator && navigator.platform === "MacIntel" && (navigator.maxTouchPoints ?? 0) > 1);
  const isStandalone = hasWindow && (
    Boolean((navigator as unknown as { standalone?: boolean }).standalone) ||
    Boolean(window.matchMedia?.("(display-mode: standalone)").matches)
  );
  const isIosBrowserNotStandalone = isIos && !isStandalone;

  const permission: NotificationPermissionState = hasNotificationApi
    ? (Notification.permission as NotificationPermissionState)
    : "unsupported";

  const canUseWebNotifications = !isDesktopApp && hasNotificationApi;
  const canUseWebPush =
    canUseWebNotifications &&
    isSecureContext &&
    hasServiceWorker &&
    hasPushManager &&
    !isIosBrowserNotStandalone;

  return {
    isDesktopApp,
    isSecureContext,
    hasNotificationApi,
    hasServiceWorker,
    hasPushManager,
    isIosBrowserNotStandalone,
    permission,
    canUseWebNotifications,
    canUseWebPush,
  };
}

export function resolveThreadNotification(
  previousStatus: Thread["status"] | undefined,
  thread: Thread,
  settings: Pick<AppSettings, "notificationsEnabled" | "onlyNotifyWhenNeedsYou">,
  options?: { preview?: string },
): { kind: WebNotificationKind; body: string } | null {
  if (!settings.notificationsEnabled) return null;
  if (!previousStatus || previousStatus === thread.status) return null;
  if (thread.status === "needs_approval") {
    return { kind: "needs_approval", body: "等待核准" };
  }
  if (thread.status === "error") {
    return { kind: "error", body: failureNotice(thread.autoResume) };
  }
  if (
    thread.status === "idle" &&
    previousStatus === "running" &&
    !thread.parentThreadId &&
    !settings.onlyNotifyWhenNeedsYou
  ) {
    return { kind: "completed", body: options?.preview || "已完成" };
  }
  return null;
}

export class WebNotificationDeduper {
  private recent = new Map<string, number>();
  private readonly dedupWindowMs: number;
  private readonly now: () => number;

  constructor(
    dedupWindowMs = DEFAULT_DEDUP_WINDOW_MS,
    now: () => number = () => Date.now(),
  ) {
    this.dedupWindowMs = dedupWindowMs;
    this.now = now;
  }

  clearKind(threadId: string, kind: WebNotificationKind, environmentId?: string): void {
    const prefix = `${environmentId ?? ""}:${threadId}:${kind}`;
    for (const key of this.recent.keys()) {
      if (key === prefix || key.startsWith(`${prefix}:`)) this.recent.delete(key);
    }
  }

  /** A question also makes the conversation wait. Its own notification already said so. */
  askedRecently(threadId: string, environmentId?: string): boolean {
    const prefix = `${environmentId ?? ""}:${threadId}:form_request`;
    const now = this.now();
    return [...this.recent].some(([key, sentAt]) => key.startsWith(prefix) && now - sentAt < this.dedupWindowMs);
  }

  shouldEmit(threadId: string, kind: WebNotificationKind, environmentId?: string, dedupId?: string): boolean {
    const timestamp = this.now();
    const key = dedupId
      ? `${environmentId ?? ""}:${threadId}:${kind}:${dedupId}`
      : `${environmentId ?? ""}:${threadId}:${kind}`;
    const prev = this.recent.get(key);
    if (prev !== undefined && timestamp - prev < this.dedupWindowMs) return false;
    this.recent.set(key, timestamp);
    if (this.recent.size > 200) {
      for (const [k, sentAt] of this.recent) {
        if (timestamp - sentAt >= this.dedupWindowMs) this.recent.delete(k);
      }
    }
    return true;
  }
}

export const localNotificationDeduper = new WebNotificationDeduper();

export function setPushActiveEnvironment(environmentId: string | null): void {
  activePushEnvironmentId = environmentId;
  writeStorage(PUSH_ENV_KEY, environmentId);
}

export function getPushActiveEnvironment(): string | null {
  if (activePushEnvironmentId !== null) return activePushEnvironmentId;
  return readStorage(PUSH_ENV_KEY);
}

export function isPushActiveForEnvironment(environmentId?: string): boolean {
  if (!environmentId) return false;
  if (readStorage(PUSH_WANTED_KEY) !== "1") return false;
  return getPushActiveEnvironment() === environmentId;
}

export async function getServiceWorkerRegistration(timeoutMs = 5_000): Promise<ServiceWorkerRegistration | null> {
  if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return null;
  if (typeof window !== "undefined" && window.isSecureContext === false) return null;

  let reg = await navigator.serviceWorker.getRegistration("/").catch(() => undefined);
  if (!reg) {
    reg = await navigator.serviceWorker.register("/sw.js", { updateViaCache: "none" }).catch(() => undefined);
  }
  if (!reg) return null;

  if (reg.active) return reg;

  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const ready = await Promise.race([
      navigator.serviceWorker.ready,
      new Promise<null>((resolve) => {
        timer = setTimeout(() => resolve(null), timeoutMs);
      }),
    ]);
    return ready ?? reg;
  } catch {
    return reg;
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function checkWebPushStatus(
  pushApi: PushApiClient,
  environmentId?: string,
  getReg: () => Promise<ServiceWorkerRegistration | null> = getServiceWorkerRegistration,
): Promise<{ enabled: boolean; permission: NotificationPermissionState; keyMismatch: boolean }> {
  const caps = getNotificationCapabilities();
  if (!caps.canUseWebPush) {
    return { enabled: false, permission: caps.permission, keyMismatch: false };
  }
  const reg = await getReg();
  const sub = await reg?.pushManager?.getSubscription().catch(() => null);
  if (!sub) {
    setPushActiveEnvironment(null);
    return { enabled: false, permission: caps.permission, keyMismatch: false };
  }

  let keyMismatch = false;
  try {
    const { key } = await pushApi.pushKey();
    keyMismatch = !sameApplicationServerKey(sub.options?.applicationServerKey, key);
  } catch {
    // keep checking server state
  }

  if (keyMismatch) {
    setPushActiveEnvironment(null);
    return { enabled: false, permission: caps.permission, keyMismatch: true };
  }

  const { enabled } = await pushApi.push(sub, "check");
  setPushActiveEnvironment(enabled ? (environmentId ?? null) : null);
  return { enabled, permission: caps.permission, keyMismatch: false };
}

export async function enableWebPush(
  pushApi: PushApiClient,
  environmentId?: string,
  getReg: () => Promise<ServiceWorkerRegistration | null> = getServiceWorkerRegistration,
): Promise<{ enabled: boolean }> {
  const caps = getNotificationCapabilities();
  if (!caps.canUseWebPush) {
    if (caps.isIosBrowserNotStandalone) throw new Error("iPhone / iPad 請先加入主畫面後再開啟推播");
    if (!caps.isSecureContext) throw new Error("需要 HTTPS 或本機連線才能使用推播");
    throw new Error("此瀏覽器不支援背景推播");
  }

  const permission = Notification.permission === "granted"
    ? "granted"
    : await Notification.requestPermission();
  if (permission !== "granted") {
    throw new Error(
      permission === "denied"
        ? "通知權限已被封鎖，請至瀏覽器網站設定允許通知"
        : "尚未允許通知權限",
    );
  }

  const reg = await getReg();
  if (!reg?.pushManager) throw new Error("背景服務尚未就緒，請重新整理後再試");

  const { key } = await pushApi.pushKey();
  let sub = await reg.pushManager.getSubscription();
  if (sub && !sameApplicationServerKey(sub.options?.applicationServerKey, key)) {
    await sub.unsubscribe().catch(() => {});
    sub = null;
  }
  if (!sub) {
    sub = await reg.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: urlBase64ToUint8Array(key),
    });
  }

  const res = await pushApi.push(sub, "enable");
  writeStorage(PUSH_WANTED_KEY, res.enabled ? "1" : "0");
  setPushActiveEnvironment(res.enabled ? (environmentId ?? null) : null);
  return res;
}

export async function disableWebPush(
  pushApi: PushApiClient,
  getReg: () => Promise<ServiceWorkerRegistration | null> = getServiceWorkerRegistration,
): Promise<{ enabled: boolean }> {
  writeStorage(PUSH_WANTED_KEY, "0");
  setPushActiveEnvironment(null);
  const reg = await getReg();
  const sub = await reg?.pushManager?.getSubscription().catch(() => null);
  if (sub) {
    try {
      await pushApi.push(sub, "disable");
    } catch {
      // Still unsubscribe locally so the user is never stuck unable to disable push.
    }
    await sub.unsubscribe().catch(() => {});
  }
  return { enabled: false };
}

export async function recoverWebPushSubscription(
  pushApi: PushApiClient,
  environmentId?: string,
  getReg: () => Promise<ServiceWorkerRegistration | null> = getServiceWorkerRegistration,
): Promise<boolean> {
  if (readStorage(PUSH_WANTED_KEY) !== "1") return false;
  const caps = getNotificationCapabilities();
  if (!caps.canUseWebPush) return false;
  if (caps.permission !== "granted") {
    writeStorage(PUSH_WANTED_KEY, "0");
    setPushActiveEnvironment(null);
    return false;
  }
  try {
    const status = await checkWebPushStatus(pushApi, environmentId, getReg);
    if (status.enabled && !status.keyMismatch) return true;
    const reg = await getReg();
    if (!reg?.pushManager) return false;
    const { key } = await pushApi.pushKey();
    let sub = await reg.pushManager.getSubscription();
    if (sub && !sameApplicationServerKey(sub.options?.applicationServerKey, key)) {
      await sub.unsubscribe().catch(() => {});
      sub = null;
    }
    if (!sub) {
      sub = await reg.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: urlBase64ToUint8Array(key),
      });
    }
    const res = await pushApi.push(sub, "enable");
    setPushActiveEnvironment(res.enabled ? (environmentId ?? null) : null);
    return res.enabled;
  } catch {
    return false;
  }
}

export async function requestLocalNotificationPermission(): Promise<NotificationPermissionState> {
  const caps = getNotificationCapabilities();
  if (!caps.canUseWebNotifications) return "unsupported";
  if (Notification.permission === "granted") return "granted";
  if (Notification.permission === "denied") return "denied";
  return (await Notification.requestPermission()) as NotificationPermissionState;
}

export interface LocalWebNotificationInput {
  threadId: string;
  environmentId?: string;
  environmentName?: string;
  threadTitle?: string;
  body: string;
  kind: WebNotificationKind;
  dedupId?: string;
  onOpenThread: (threadId: string, environmentId?: string) => void;
  deduper?: WebNotificationDeduper;
  getReg?: () => Promise<ServiceWorkerRegistration | null>;
}

export async function showLocalWebNotification(input: LocalWebNotificationInput): Promise<boolean> {
  const caps = getNotificationCapabilities();
  if (!caps.canUseWebNotifications || caps.permission !== "granted") return false;
  if (typeof document !== "undefined" && document.visibilityState === "visible" && document.hasFocus()) {
    return false;
  }
  if (isPushActiveForEnvironment(input.environmentId)) {
    return false;
  }
  const deduper = input.deduper ?? localNotificationDeduper;
  if (!deduper.shouldEmit(input.threadId, input.kind, input.environmentId, input.dedupId)) {
    return false;
  }

  const baseTitle = input.threadTitle?.trim() || "Tavcode";
  const title = input.environmentName?.trim()
    ? `${input.environmentName.trim()} · ${baseTitle}`
    : baseTitle;
  const tag = buildNotificationTag(input.threadId, input.environmentId);
  const data = {
    threadId: input.threadId,
    environmentId: input.environmentId ?? "",
    kind: input.kind,
  };

  if (caps.hasServiceWorker && caps.isSecureContext) {
    const getReg = input.getReg ?? (() => navigator.serviceWorker.getRegistration("/").then(r => r ?? null).catch(() => null));
    const reg = await getReg();
    if (reg?.active && typeof reg.showNotification === "function") {
      try {
        await reg.showNotification(title, {
          body: input.body,
          tag,
          data,
          icon: "/icon-192.png",
          badge: "/icon-192.png",
        });
        return true;
      } catch {
        // fall through to window Notification
      }
    }
  }

  try {
    const notification = new Notification(title, {
      body: input.body,
      tag,
      data,
      icon: "/icon-192.png",
    });
    notification.onclick = () => {
      try { window.focus(); } catch { /* ignore */ }
      notification.close();
      input.onOpenThread(input.threadId, input.environmentId);
    };
    return true;
  } catch {
    return false;
  }
}
