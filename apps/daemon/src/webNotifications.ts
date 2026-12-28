import { failureNotice } from "@tavcode/shared";
import * as push from "web-push";
import type { DaemonStore } from "./db/store.js";
import type { Thread } from "@tavcode/shared";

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
  constructor(private store: DaemonStore) {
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
    const list = this.subscriptions().filter(s => s.endpoint !== endpoint);
    if (sub) list.push({endpoint, keys: {auth: sub.keys.auth, p256dh: sub.keys.p256dh}});
    this.store.setKv("pushSubscriptions", list);
  }
  changed(t: Thread) {
    const previous = this.states.get(t.id);
    this.states.set(t.id, t.status);
    if (previous === t.status) return;
    if (t.status === "needs_approval") this.send(t.id, "等待核准");
    if (t.status === "error") this.send(t.id, failureNotice(t.autoResume));
    if (t.status === "idle" && previous === "running" && !this.store.getAppSettings().onlyNotifyWhenNeedsYou)
      this.send(t.id, "已完成");
  }
  send(threadId: string, body: string) {
    const settings = this.store.getAppSettings();
    if (!settings.notificationsEnabled) return;
    const subject = resolveVapidSubject(settings.tunnelHostname);
    for (const sub of this.subscriptions()) {
      const payload = JSON.stringify({threadId, body});
      void Promise.resolve().then(() => push.sendNotification(sub, payload, {
        TTL: 600, timeout: 10000,
        vapidDetails: {subject, ...this.keys()},
      })).catch(error => {
        if ([404,410].includes(error.statusCode)) this.update(sub.endpoint);
        else console.warn("Web Push failed", error.statusCode ?? error.code);
      });
    }
  }
}

