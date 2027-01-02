import { failureNotice } from "@tavcode/shared";
import * as push from "web-push";
import type { DaemonStore } from "./db/store.js";
import type { Thread } from "@tavcode/shared";

export type WebPushKind = "needs_approval" | "error" | "completed" | "form_request";

export interface WebPushPayload {
  threadId: string;
  body: string;
  environmentId: string;
  kind: WebPushKind;
  tag: string;
  timestamp: number;
}

export type WebPushSender = (
  subscription: push.PushSubscription,
  payload: string,
  options: push.RequestOptions,
) => Promise<unknown>;

export interface WebNotificationsOptions {
  sender?: WebPushSender;
  now?: () => number;
  dedupWindowMs?: number;
}

export const MAX_PUSH_SUBSCRIPTIONS = 50;
const DEFAULT_DEDUP_WINDOW_MS = 5_000;

export function validSubscription(s: push.PushSubscription) {
  if (typeof s?.endpoint !== "string" || s.endpoint.length > 2048 || !URL.canParse(s.endpoint)) return false;
  const u = new URL(s.endpoint);
  return u.protocol === "https:" && !u.port && !u.username && !u.password &&
    /^(?:fcm\.googleapis\.com|updates\.push\.services\.mozilla\.com|(?:[a-z0-9-]+\.)*push\.apple\.com|(?:[a-z0-9-]+\.)*notify\.windows\.com)$/.test(u.hostname) &&
    typeof s.keys?.auth === "string" && /^[\w-]{22}$/.test(s.keys.auth) &&
    typeof s.keys.p256dh === "string" && /^[\w-]{87}$/.test(s.keys.p256dh);
}

export function resolveVapidSubject(tunnelHostname?: string | null, envSubject = process.env.TAVCODE_VAPID_SUBJECT): string {
  const tryValid = (raw?: string | null): string | null => {
    const trimmed = raw?.trim();
    if (!trimmed || !URL.canParse(trimmed)) return null;
    const u = new URL(trimmed);
    if ((u.protocol !== "https:" && u.protocol !== "mailto:") || u.hostname === "localhost") return null;
    return u.protocol === "https:" ? u.origin : trimmed;
  };
  const fromEnv = tryValid(envSubject);
  if (fromEnv) return fromEnv;
  if (tunnelHostname?.trim()) {
    const host = tunnelHostname.trim().replace(/^https?:\/\//i, "").replace(/\/+$/, "");
    const fromTunnel = tryValid(`https://${host}`);
    if (fromTunnel) return fromTunnel;
  }
  return "https://github.com/tavricccc/tavcode";
}

export class WebNotifications {
  private states = new Map<string, string>();
  private recentSends = new Map<string, number>();
  private readonly sender: WebPushSender;
  private readonly now: () => number;
  private readonly dedupWindowMs: number;

  constructor(private store: DaemonStore, options?: WebNotificationsOptions) {
    this.sender = options?.sender ?? ((sub, payload, opts) => push.sendNotification(sub, payload, opts));
    this.now = options?.now ?? (() => Date.now());
    this.dedupWindowMs = options?.dedupWindowMs ?? DEFAULT_DEDUP_WINDOW_MS;
    for (const t of store.listThreads()) this.states.set(t.id, t.status);
  }
  keys() {
    const keys = this.store.getKv<push.VapidKeys | null>("pushKeys", null);
    if (keys) return keys;
    const generated = push.generateVAPIDKeys();
    this.store.setKv("pushKeys", generated);
    return generated;
  }
  subscriptions() {
    return this.store.getKv<push.PushSubscription[]>("pushSubscriptions", []);
  }
  update(endpoint: string, sub?: push.PushSubscription) {
    let list = this.subscriptions().filter(s => s.endpoint !== endpoint);
    if (sub) list.push({endpoint, keys: {auth: sub.keys.auth, p256dh: sub.keys.p256dh}});
    if (list.length > MAX_PUSH_SUBSCRIPTIONS) list = list.slice(-MAX_PUSH_SUBSCRIPTIONS);
    this.store.setKv("pushSubscriptions", list);
  }
  removed(threadId: string) {
    this.states.delete(threadId);
    const prefix = `${threadId}:`;
    for (const key of this.recentSends.keys()) {
      if (key.startsWith(prefix)) this.recentSends.delete(key);
    }
  }
  changed(t: Thread) {
    const previous = this.states.get(t.id);
    this.states.set(t.id, t.status);
    if (previous === t.status) return;
    if (previous === "needs_approval") this.clearDedup(t.id, "needs_approval");
    if (previous === "error") this.clearDedup(t.id, "error");
    if (t.status === "needs_approval") this.send(t.id, "等待核准", "needs_approval");
    if (t.status === "error") this.send(t.id, failureNotice(t.autoResume), "error");
    if (
      t.status === "idle" &&
      previous === "running" &&
      !t.parentThreadId &&
      !this.store.getAppSettings().onlyNotifyWhenNeedsYou
    ) {
      this.send(t.id, "已完成", "completed");
    }
  }
  notifyFormRequest(threadId: string, requestId?: string) {
    this.send(threadId, "有問題等你回答", "form_request", requestId);
  }
  private clearDedup(threadId: string, kind: WebPushKind) {
    const prefix = `${threadId}:${kind}`;
    for (const key of this.recentSends.keys()) {
      if (key === prefix || key.startsWith(`${prefix}:`)) this.recentSends.delete(key);
    }
  }
  send(threadId: string, body: string, kind: WebPushKind = "needs_approval", dedupId?: string) {
    const settings = this.store.getAppSettings();
    if (!settings.notificationsEnabled) return;
    const subs = this.subscriptions();
    if (!subs.length) return;

    const timestamp = this.now();
    const dedupKey = dedupId ? `${threadId}:${kind}:${dedupId}` : `${threadId}:${kind}`;
    const lastSentAt = this.recentSends.get(dedupKey);
    if (lastSentAt !== undefined && timestamp - lastSentAt < this.dedupWindowMs) return;
    this.recentSends.set(dedupKey, timestamp);
    if (this.recentSends.size > 200) {
      for (const [key, sentAt] of this.recentSends) {
        if (timestamp - sentAt >= this.dedupWindowMs) this.recentSends.delete(key);
      }
    }

    const environmentId = this.store.getEnvironmentId();
    const subject = resolveVapidSubject(settings.tunnelHostname);
    const payload = JSON.stringify({
      threadId,
      body,
      environmentId,
      kind,
      tag: `tavcode:${environmentId}:${threadId}`,
      timestamp,
    } satisfies WebPushPayload);
    for (const sub of subs) {
      void Promise.resolve().then(() => this.sender(sub, payload, {
        TTL: 600, timeout: 10000,
        vapidDetails: {subject, ...this.keys()},
      })).catch(error => {
        const statusCode = typeof error === "object" && error !== null && "statusCode" in error
          ? Number((error as { statusCode?: unknown }).statusCode)
          : undefined;
        const rawCode = typeof error === "object" && error !== null && "code" in error
          ? String((error as { code?: unknown }).code ?? "")
          : "";
        const safeCode = /^[A-Z0-9_-]{1,32}$/i.test(rawCode) ? rawCode : undefined;
        if (statusCode === 404 || statusCode === 410) this.update(sub.endpoint);
        else console.warn("Web Push failed", Number.isFinite(statusCode) ? statusCode : (safeCode ?? "unknown"));
      });
    }
  }
}

