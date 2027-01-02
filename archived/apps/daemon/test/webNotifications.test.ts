import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import type { Thread } from "@tavcode/shared";
import { DaemonStore } from "../src/db/store.js";
import { DaemonServer } from "../src/server.js";
import {
  MAX_PUSH_SUBSCRIPTIONS,
  WebNotifications,
  resolveVapidSubject,
  validSubscription,
  type WebPushPayload,
} from "../src/webNotifications.js";

function makeSubscription(endpoint: string, p256dh = "b".repeat(87), auth = "a".repeat(22)) {
  return { endpoint, keys: { auth, p256dh } };
}

function makeThread(overrides: Partial<Thread> = {}): Thread {
  const now = new Date().toISOString();
  return {
    id: "thr-1",
    title: "Secret Project Password Refactor",
    cwd: "C:/repo",
    environmentId: "env-local",
    providerInstanceId: "inst-1",
    providerDriver: "claude",
    providerBadge: "Claude",
    model: "claude-sonnet",
    mode: "agent",
    status: "running",
    unread: false,
    parentThreadId: null,
    subagentCount: 0,
    activeSubagentCount: 0,
    createdAt: now,
    updatedAt: now,
    lastMessageAt: now,
    ...overrides,
  };
}

test("resolveVapidSubject prefers env, then tunnelHostname, then default", () => {
  assert.equal(resolveVapidSubject("pc.example.com", "mailto:ops@example.com"), "mailto:ops@example.com");
  assert.equal(resolveVapidSubject("https://pc.example.com/", ""), "https://pc.example.com");
  assert.equal(resolveVapidSubject("pc.example.com", undefined), "https://pc.example.com");
  assert.equal(resolveVapidSubject("", ""), "https://github.com/tavricccc/tavcode");
  assert.equal(resolveVapidSubject("localhost", "http://insecure.example.com"), "https://github.com/tavricccc/tavcode");
});

test("validSubscription rejects SSRF hosts, ports, credentials, and malformed keys", () => {
  assert.equal(validSubscription(makeSubscription("https://fcm.googleapis.com/fcm/send/abc")), true);
  assert.equal(validSubscription(makeSubscription("https://updates.push.services.mozilla.com/wpush/v2/abc")), true);
  assert.equal(validSubscription(makeSubscription("https://web.push.apple.com/abc")), true);
  assert.equal(validSubscription(makeSubscription("https://wns2-bn3p.notify.windows.com/w/abc")), true);

  assert.equal(validSubscription(makeSubscription("http://fcm.googleapis.com/fcm/send/abc")), false);
  assert.equal(validSubscription(makeSubscription("https://fcm.googleapis.com:8443/fcm/send/abc")), false);
  assert.equal(validSubscription(makeSubscription("https://user:pass@fcm.googleapis.com/fcm/send/abc")), false);
  assert.equal(validSubscription(makeSubscription("https://evil.example.com/push")), false);
  assert.equal(validSubscription(makeSubscription("https://fcm.googleapis.com/abc", "short", "a".repeat(22))), false);
  assert.equal(validSubscription(makeSubscription("https://fcm.googleapis.com/abc", "b".repeat(87), "short")), false);
});

test("push subscriptions are per endpoint, revocable, authenticated remotely, and restricted to push services", async t => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-push-"));
  const daemon = new DaemonServer({appDataDir: dir, port: 0, enableBackgroundTimers: false});
  const { url } = await daemon.start();
  t.after(async () => {
    await daemon.close();
    rmSync(dir, {force:true, recursive:true});
  });
  const key = async () => (await (await fetch(url + "/api/push/key")).json()).key;
  const publicKey = await key();
  assert.equal(publicKey.length, 87);
  assert.equal(await key(), publicKey);
  const post = (action: string, endpoint = "https://web.push.apple.com/test", headers: Record<string, string> = {}) =>
    fetch(url + "/api/push", { method:"POST", headers:{"Content-Type":"application/json", ...headers},
      body:JSON.stringify({action, subscription:{endpoint, keys:{auth:"a".repeat(22), p256dh:publicKey}}}) });
  assert.equal((await post("enable", "https://localhost/")).status, 400);
  for (const [action, enabled] of [["enable",true],["check",true],["disable",false],["check",false]] as const)
    assert.deepEqual(await (await post(action)).json(), {enabled});

  // Remote forwarded requests must be authenticated for both /api/push/key and /api/push
  const remoteHeaders = { "x-forwarded-for": "203.0.113.10" };
  assert.equal((await fetch(url + "/api/push/key", { headers: remoteHeaders })).status, 401);
  assert.equal((await post("enable", "https://web.push.apple.com/test", remoteHeaders)).status, 401);
});

test("WebNotifications filters by settings, skips subagent completion, deduplicates bursts, and omits private content", async t => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-push-logic-"));
  const store = new DaemonStore(join(dir, "state.db"));
  t.after(() => {
    store.close();
    rmSync(dir, { force: true, recursive: true });
  });

  let now = 1_000;
  const sent: Array<{ endpoint: string; payload: WebPushPayload }> = [];
  const notifications = new WebNotifications(store, {
    now: () => now,
    dedupWindowMs: 5_000,
    sender: async (sub, rawPayload) => {
      sent.push({ endpoint: sub.endpoint, payload: JSON.parse(rawPayload) as WebPushPayload });
    },
  });
  const sub = makeSubscription("https://fcm.googleapis.com/fcm/send/dev-1", notifications.keys().publicKey);
  notifications.update(sub.endpoint, sub);

  // With onlyNotifyWhenNeedsYou=true, idle completion is suppressed
  store.updateAppSettings({ notificationsEnabled: true, onlyNotifyWhenNeedsYou: true });
  const thread = makeThread({ id: "thr-1", status: "running", title: "TOP_SECRET_TOKEN_TITLE" });
  notifications.changed(thread);
  notifications.changed({ ...thread, status: "idle" });
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 0, "idle completion should be suppressed when onlyNotifyWhenNeedsYou is true");

  // needs_approval notifies, includes environmentId in tag, and does NOT leak thread title
  notifications.changed({ ...thread, status: "needs_approval" });
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 1);
  assert.equal(sent[0].payload.threadId, "thr-1");
  assert.equal(sent[0].payload.environmentId, store.getEnvironmentId());
  assert.equal(sent[0].payload.kind, "needs_approval");
  assert.equal(sent[0].payload.tag, `tavcode:${store.getEnvironmentId()}:thr-1`);
  assert.equal(sent[0].payload.body, "等待核准");
  assert.equal(JSON.stringify(sent[0].payload).includes("TOP_SECRET_TOKEN_TITLE"), false);

  // Back-to-back distinct approvals within 5s (needs_approval -> running -> needs_approval) are NOT dropped
  notifications.changed({ ...thread, status: "running" });
  notifications.changed({ ...thread, status: "needs_approval" });
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 2);

  // Duplicate form_request with same requestId is deduplicated, while a distinct requestId within 5s is NOT dropped
  notifications.notifyFormRequest("thr-1", "req-1");
  notifications.notifyFormRequest("thr-1", "req-1");
  notifications.notifyFormRequest("thr-1", "req-2");
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 4);
  assert.equal(sent[2].payload.kind, "form_request");
  assert.equal(sent[3].payload.kind, "form_request");

  // After dedup window expires, same requestId can notify again
  now += 6_000;
  notifications.notifyFormRequest("thr-1", "req-1");
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 5);

  // When onlyNotifyWhenNeedsYou=false, root thread running -> idle notifies, subagent running -> idle does not
  store.updateAppSettings({ onlyNotifyWhenNeedsYou: false });
  notifications.changed({ ...thread, status: "running" });
  notifications.changed({ ...thread, status: "idle" });
  const child = makeThread({ id: "thr-child", parentThreadId: "thr-1", status: "running" });
  notifications.changed(child);
  notifications.changed({ ...child, status: "idle" });
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 6);
  assert.equal(sent[5].payload.threadId, "thr-1");
  assert.equal(sent[5].payload.kind, "completed");

  // Subagent needing approval STILL notifies
  notifications.changed({ ...child, status: "needs_approval" });
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 7);
  assert.equal(sent[6].payload.threadId, "thr-child");
  assert.equal(sent[6].payload.kind, "needs_approval");

  // Disabling notificationsEnabled suppresses everything
  store.updateAppSettings({ notificationsEnabled: false });
  notifications.changed({ ...thread, status: "error" });
  notifications.notifyFormRequest("thr-1", "req-3");
  await new Promise(r => setImmediate(r));
  assert.equal(sent.length, 7);

  // removed() cleans up state tracking
  notifications.removed("thr-1");
});

test("WebNotifications removes 404/410 expired subscriptions, keeps transient 500, avoids logging endpoint secrets, and caps stored subscriptions", async t => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-push-cleanup-"));
  const store = new DaemonStore(join(dir, "state.db"));
  const warns: unknown[][] = [];
  const origWarn = console.warn;
  console.warn = (...args: unknown[]) => { warns.push(args); };
  t.after(() => {
    console.warn = origWarn;
    store.close();
    rmSync(dir, { force: true, recursive: true });
  });

  const goneUrl = "https://fcm.googleapis.com/fcm/send/gone";
  const flakyUrl = "https://fcm.googleapis.com/fcm/send/secret-endpoint-token-xyz";
  const notifications = new WebNotifications(store, {
    dedupWindowMs: 0,
    sender: async (sub) => {
      if (sub.endpoint === goneUrl) throw Object.assign(new Error("Gone"), { statusCode: 410 });
      if (sub.endpoint === flakyUrl) throw new Error(`Request to ${flakyUrl} failed`);
    },
  });
  const pub = notifications.keys().publicKey;
  notifications.update(goneUrl, makeSubscription(goneUrl, pub));
  notifications.update(flakyUrl, makeSubscription(flakyUrl, pub));
  assert.equal(notifications.subscriptions().length, 2);

  notifications.send("thr-x", "等待核准", "needs_approval");
  await new Promise(r => setTimeout(r, 20));
  assert.deepEqual(notifications.subscriptions().map(s => s.endpoint), [flakyUrl]);
  assert.equal(warns.length, 1);
  assert.equal(JSON.stringify(warns).includes("secret-endpoint-token-xyz"), false);

  // Cap check
  for (let i = 0; i < MAX_PUSH_SUBSCRIPTIONS + 10; i++) {
    const ep = `https://fcm.googleapis.com/fcm/send/cap-${i}`;
    notifications.update(ep, makeSubscription(ep, pub));
  }
  assert.equal(notifications.subscriptions().length, MAX_PUSH_SUBSCRIPTIONS);
  assert.equal(
    notifications.subscriptions().at(-1)?.endpoint,
    `https://fcm.googleapis.com/fcm/send/cap-${MAX_PUSH_SUBSCRIPTIONS + 9}`,
  );
});
