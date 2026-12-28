import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";
import {
  WebNotificationDeduper,
  buildNotificationTag,
  checkWebPushStatus,
  disableWebPush,
  enableWebPush,
  getNotificationCapabilities,
  parseNotificationHash,
  recoverWebPushSubscription,
  resolveThreadNotification,
  sameApplicationServerKey,
  setPushActiveEnvironment,
  showLocalWebNotification,
  urlBase64ToUint8Array,
} from "./src/lib/webNotifications.ts";

function createMemoryStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => { map.set(k, String(v)); },
    removeItem: (k) => { map.delete(k); },
    clear: () => { map.clear(); },
  };
}

function loadServiceWorker(overrides = {}) {
  const handlers = {};
  const shown = [];
  const opened = [];
  const subscribed = [];
  let clients = overrides.clients ?? [];

  const registration = {
    showNotification: async (title, options) => {
      shown.push({ title, options });
    },
    pushManager: {
      subscribe: async (opts) => {
        subscribed.push(opts);
        return { endpoint: "https://fcm.googleapis.com/fcm/send/rotated" };
      },
    },
  };

  const selfObj = {
    location: { origin: "https://pc.example.com" },
    registration,
    clients: {
      matchAll: async () => clients,
      openWindow: async (url) => {
        opened.push(url);
      },
      claim: async () => {},
    },
    skipWaiting: () => {},
    addEventListener: (event, handler) => {
      handlers[event] = handler;
    },
  };

  runInNewContext(readFileSync(new URL("./public/sw.js", import.meta.url), "utf8"), {
    URL,
    URLSearchParams,
    AbortSignal,
    caches: { open: async () => ({}), match: async () => undefined, keys: async () => [] },
    fetch: async () => new Response(""),
    self: selfObj,
  });

  return {
    handlers,
    shown,
    opened,
    subscribed,
    setClients(next) {
      clients = next;
    },
  };
}

test("service worker push suppresses focused foreground, uses env-scoped tag, and handles malformed payloads", async () => {
  const sw = loadServiceWorker();
  const dispatchPush = (data) => {
    let pending;
    sw.handlers.push({ data, waitUntil: (p) => { pending = p; } });
    return pending;
  };

  // Focused visible window suppresses duplicate OS notification
  sw.setClients([{ url: "https://pc.example.com/", visibilityState: "visible", focused: true }]);
  await dispatchPush({ json: () => ({ threadId: "t1", environmentId: "env-a", body: "等待核准", kind: "needs_approval" }) });
  assert.equal(sw.shown.length, 0);

  // Background window shows notification with environment-scoped tag
  sw.setClients([{ url: "https://pc.example.com/", visibilityState: "hidden", focused: false }]);
  await dispatchPush({ json: () => ({ threadId: "t1", environmentId: "env-a", body: "等待核准", kind: "needs_approval" }) });
  assert.equal(sw.shown.length, 1);
  assert.equal(sw.shown[0].title, "Tavcode");
  assert.equal(sw.shown[0].options.tag, "tavcode:env-a:t1");
  assert.deepEqual(
    JSON.parse(JSON.stringify(sw.shown[0].options.data)),
    { threadId: "t1", environmentId: "env-a", kind: "needs_approval" },
  );

  // Malformed payload falls back safely without crashing
  await dispatchPush({ json: () => { throw new Error("bad json"); }, text: () => "" });
  assert.equal(sw.shown.length, 2);
  assert.equal(sw.shown[1].options.body, "有新的狀態更新");
  assert.equal(sw.shown[1].options.tag, "tavcode");
});

test("service worker notificationclick routes to existing window or opens safe hash URL with environmentId", async () => {
  const sw = loadServiceWorker();
  const dispatchClick = (data) => {
    let pending;
    let closed = false;
    sw.handlers.notificationclick({
      notification: { data, close: () => { closed = true; } },
      waitUntil: (p) => { pending = p; },
    });
    assert.equal(closed, true);
    return pending;
  };

  // No open clients -> opens relative hash URL with thread & env
  sw.setClients([]);
  await dispatchClick({ threadId: "thr/1", environmentId: "env-remote" });
  assert.deepEqual(sw.opened, ["/#thread=thr%2F1&env=env-remote"]);

  // Existing same-origin window -> focuses preferred visible window and posts OPEN_THREAD
  const messagesA = [];
  const messagesB = [];
  let focusedB = false;
  sw.setClients([
    { url: "https://other.example.com/", visibilityState: "visible", focused: true, postMessage: () => { throw new Error("wrong origin"); } },
    { url: "https://pc.example.com/old", visibilityState: "hidden", focused: false, postMessage: (m) => messagesA.push(m), focus: async () => {} },
    { url: "https://pc.example.com/", visibilityState: "visible", focused: false, postMessage: (m) => messagesB.push(m), focus: async () => { focusedB = true; } },
  ]);
  await dispatchClick({ threadId: "thr-2", environmentId: "env-2" });
  assert.equal(messagesA.length, 0);
  assert.equal(focusedB, true);
  assert.deepEqual(
    JSON.parse(JSON.stringify(messagesB)),
    [{ type: "OPEN_THREAD", threadId: "thr-2", environmentId: "env-2" }],
  );
});

test("service worker pushsubscriptionchange re-subscribes and notifies clients", async () => {
  const messages = [];
  const sw = loadServiceWorker({
    clients: [{ postMessage: (m) => messages.push(m) }],
  });
  const keyBuf = new Uint8Array([1, 2, 3, 4]).buffer;
  let pending;
  sw.handlers.pushsubscriptionchange({
    oldSubscription: { options: { applicationServerKey: keyBuf } },
    waitUntil: (p) => { pending = p; },
  });
  await pending;
  assert.equal(sw.subscribed.length, 1);
  assert.equal(sw.subscribed[0].userVisibleOnly, true);
  assert.equal(sw.subscribed[0].applicationServerKey, keyBuf);
  assert.deepEqual(JSON.parse(JSON.stringify(messages)), [{ type: "PUSH_SUBSCRIPTION_CHANGED" }]);
});

test("hash parsing, VAPID key comparison, and notification tag helpers", () => {
  assert.deepEqual(parseNotificationHash("#thread=abc&env=dev-1"), { threadId: "abc", environmentId: "dev-1" });
  assert.deepEqual(parseNotificationHash("#thread=abc"), { threadId: "abc", environmentId: undefined });
  assert.equal(parseNotificationHash("#pair=123"), null);
  assert.equal(buildNotificationTag("t1", "env-1"), "tavcode:env-1:t1");
  assert.equal(buildNotificationTag("t1"), "tavcode:t1");

  const sampleKey = "BEl62iUYgUivxIkv69yViEuiBIa-Ib9-SkvMeAtA3LFgDzkrxZJjSgSnfckjBJuBkr3qBUYIHBQFLXYp5Nksh8U";
  const bytes = urlBase64ToUint8Array(sampleKey);
  assert.equal(sameApplicationServerKey(bytes.buffer, sampleKey), true);
  assert.equal(sameApplicationServerKey(bytes.buffer, "A" + sampleKey.slice(1)), false);
  assert.equal(sameApplicationServerKey(null, sampleKey), false);
});

test("resolveThreadNotification and WebNotificationDeduper respect settings, subagents, and distinct approvals", () => {
  const baseThread = { id: "t1", status: "idle", environmentId: "env-a", parentThreadId: null };
  assert.equal(
    resolveThreadNotification("running", baseThread, { notificationsEnabled: false, onlyNotifyWhenNeedsYou: false }),
    null,
  );
  assert.equal(
    resolveThreadNotification("running", baseThread, { notificationsEnabled: true, onlyNotifyWhenNeedsYou: true }),
    null,
  );
  assert.deepEqual(
    resolveThreadNotification("running", baseThread, { notificationsEnabled: true, onlyNotifyWhenNeedsYou: false }, { preview: "完成摘要" }),
    { kind: "completed", body: "完成摘要" },
  );
  assert.equal(
    resolveThreadNotification(
      "running",
      { ...baseThread, parentThreadId: "parent-1" },
      { notificationsEnabled: true, onlyNotifyWhenNeedsYou: false },
    ),
    null,
  );
  assert.deepEqual(
    resolveThreadNotification(
      "running",
      { ...baseThread, parentThreadId: "parent-1", status: "needs_approval" },
      { notificationsEnabled: true, onlyNotifyWhenNeedsYou: true },
    ),
    { kind: "needs_approval", body: "等待核准" },
  );

  let now = 1000;
  const deduper = new WebNotificationDeduper(5000, () => now);
  assert.equal(deduper.shouldEmit("t1", "form_request", "env-a", "req-1"), true);
  assert.equal(deduper.shouldEmit("t1", "form_request", "env-a", "req-1"), false);
  assert.equal(deduper.shouldEmit("t1", "form_request", "env-a", "req-2"), true);
  assert.equal(deduper.shouldEmit("t1", "form_request", "env-b", "req-1"), true);
  assert.equal(deduper.shouldEmit("t1", "needs_approval", "env-a"), true);
  deduper.clearKind("t1", "needs_approval", "env-a");
  assert.equal(deduper.shouldEmit("t1", "needs_approval", "env-a"), true);
  now += 6000;
  assert.equal(deduper.shouldEmit("t1", "form_request", "env-a", "req-1"), true);
});

test("web push lifecycle handles permission denial, stale key rotation, disable fallback, and recovery", async (t) => {
  const storage = createMemoryStorage();
  const key1 = "BEl62iUYgUivxIkv69yViEuiBIa-Ib9-SkvMeAtA3LFgDzkrxZJjSgSnfckjBJuBkr3qBUYIHBQFLXYp5Nksh8U";
  const key2 = "BFl62iUYgUivxIkv69yViEuiBIa-Ib9-SkvMeAtA3LFgDzkrxZJjSgSnfckjBJuBkr3qBUYIHBQFLXYp5Nksh8U";

  let currentServerKey = key1;
  let serverSubs = new Set();
  let networkFailOnDisable = false;
  let currentSub = null;
  let unsubscribedCount = 0;

  const makeSub = (endpoint, key) => ({
    endpoint,
    options: { applicationServerKey: urlBase64ToUint8Array(key).buffer },
    unsubscribe: async () => {
      unsubscribedCount++;
      if (currentSub?.endpoint === endpoint) currentSub = null;
      return true;
    },
  });

  const reg = {
    active: {},
    pushManager: {
      getSubscription: async () => currentSub,
      subscribe: async ({ applicationServerKey }) => {
        const keyStr = sameApplicationServerKey(applicationServerKey, key1) ? key1 : key2;
        currentSub = makeSub(`https://fcm.googleapis.com/fcm/send/${keyStr.slice(0, 8)}`, keyStr);
        return currentSub;
      },
    },
  };

  const pushApi = {
    pushKey: async () => ({ key: currentServerKey }),
    push: async (sub, action) => {
      if (action === "disable" && networkFailOnDisable) throw new Error("offline");
      if (action === "enable") serverSubs.add(sub.endpoint);
      if (action === "disable") serverSubs.delete(sub.endpoint);
      return { enabled: serverSubs.has(sub.endpoint) };
    },
  };

  const FakeNotification = function (title, options) {
    this.title = title;
    this.options = options;
    this.close = () => {};
    FakeNotification.instances.push(this);
  };
  FakeNotification.instances = [];
  FakeNotification.permission = "denied";
  FakeNotification.requestPermission = async () => FakeNotification.permission;

  const origNavigatorDesc = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: {
      userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0.0.0",
      serviceWorker: {},
    },
  });
  Object.assign(globalThis, {
    localStorage: storage,
    Notification: FakeNotification,
    window: {
      isSecureContext: true,
      PushManager: function () {},
      Notification: FakeNotification,
      focus: () => {},
      matchMedia: () => ({ matches: false }),
    },
    document: { visibilityState: "hidden", hasFocus: () => false },
  });
  t.after(() => {
    if (origNavigatorDesc) Object.defineProperty(globalThis, "navigator", origNavigatorDesc);
  });

  setPushActiveEnvironment(null);
  assert.equal(getNotificationCapabilities().permission, "denied");
  await assert.rejects(() => enableWebPush(pushApi, "env-local", async () => reg), /封鎖/);

  // Grant permission and enable push
  FakeNotification.permission = "granted";
  const enabledRes = await enableWebPush(pushApi, "env-local", async () => reg);
  assert.equal(enabledRes.enabled, true);
  assert.equal(storage.getItem("tavcode.webPush.wanted"), "1");

  // Local background notification is suppressed for env-local while Web Push is active,
  // but still fires for a remote peer (env-remote) with env-scoped tag and click routing.
  const opened = [];
  const localSkipped = await showLocalWebNotification({
    threadId: "t1",
    environmentId: "env-local",
    threadTitle: "Local",
    body: "等待核准",
    kind: "needs_approval",
    onOpenThread: (id, env) => opened.push({ id, env }),
    deduper: new WebNotificationDeduper(5000, () => 1000),
    getReg: async () => null,
  });
  assert.equal(localSkipped, false);

  const remoteShown = await showLocalWebNotification({
    threadId: "t1",
    environmentId: "env-remote",
    environmentName: "Mac Mini",
    threadTitle: "Deploy",
    body: "等待核准",
    kind: "needs_approval",
    onOpenThread: (id, env) => opened.push({ id, env }),
    deduper: new WebNotificationDeduper(5000, () => 1000),
    getReg: async () => null,
  });
  assert.equal(remoteShown, true);
  assert.equal(FakeNotification.instances.length, 1);
  assert.equal(FakeNotification.instances[0].title, "Mac Mini · Deploy");
  assert.equal(FakeNotification.instances[0].options.tag, "tavcode:env-remote:t1");
  FakeNotification.instances[0].onclick();
  assert.deepEqual(opened, [{ id: "t1", env: "env-remote" }]);

  // Simulate VAPID key rotation on daemon -> check detects mismatch, recovery re-subscribes with new key
  currentServerKey = key2;
  const status = await checkWebPushStatus(pushApi, "env-local", async () => reg);
  assert.equal(status.enabled, false);
  assert.equal(status.keyMismatch, true);

  const recovered = await recoverWebPushSubscription(pushApi, "env-local", async () => reg);
  assert.equal(recovered, true);
  assert.equal(unsubscribedCount, 1);
  assert.equal(sameApplicationServerKey(currentSub.options.applicationServerKey, key2), true);

  // Disable still unsubscribes locally even if server call fails
  networkFailOnDisable = true;
  const disabled = await disableWebPush(pushApi, async () => reg);
  assert.equal(disabled.enabled, false);
  assert.equal(currentSub, null);
  assert.equal(storage.getItem("tavcode.webPush.wanted"), "0");
});
