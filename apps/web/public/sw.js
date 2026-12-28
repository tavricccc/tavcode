// Only cache public shell assets. Never cache API responses or pairing links.
const SHELL_CACHE = "tavcode-shell-v2";

function extractAssets(html) {
  return [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map(m => m[1]).sort();
}

// A navigation, a foreground check and another tab can all request the same
// shell. Publish the new HTML only when its asset set is available offline.
let pending;
function refreshShell() {
  if (pending) return pending;
  const response = fetch("/", { cache: "no-store", signal: AbortSignal.timeout(4000) }).then(fresh => {
    if (!fresh.ok) throw new Error("Shell unavailable");
    return fresh;
  });
  const ready = response.then(cacheShell).finally(() => { pending = undefined; });
  pending = { response, ready };
  return pending;
}

async function cacheShell(response) {
  const html = await response.clone().text();
  const assets = extractAssets(html);
  if (!assets.length) throw new Error("Missing shell assets");
  const cache = await caches.open(SHELL_CACHE);
  const previous = await cache.match("/");
  const previousHtml = previous && await previous.text();
  const changed = html !== previousHtml;
  const keys = await cache.keys();
  const cached = new Set(keys.map(key => new URL(key.url).pathname));
  const missing = assets.filter(path => !cached.has(path));
  for (const path of ["/manifest.json", "/fonts/fonts.css"]) {
    if (changed || !cached.has(path)) missing.push(path);
  }
  if (missing.length) await cache.addAll(missing);
  if (changed) await cache.put("/", response.clone());
  for (const key of keys) {
    const path = new URL(key.url).pathname;
    if (path.startsWith("/assets/") && !assets.includes(path)) await cache.delete(key);
  }
  return { assets, changed: !!previous && changed };
}

self.addEventListener("install", event => {
  self.skipWaiting();
  event.waitUntil(refreshShell().ready.catch(() => {}));
});

self.addEventListener("activate", event => {
  event.waitUntil((async () => {
    const names = await caches.keys();
    await Promise.all(names.filter(n => n.startsWith("tavcode-shell-") && n !== SHELL_CACHE).map(n => caches.delete(n)));
    await self.clients.claim();
  })());
});

self.addEventListener("message", event => {
  if (event.data?.type !== "CHECK_UPDATE") return;
  event.waitUntil(refreshShell().ready.then(async ({ assets, changed }) => {
    const message = { type: "TAVCODE_SHELL_UPDATED", assets };
    if (changed) {
      const clients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      for (const client of clients) client.postMessage(message);
    } else if (event.data.running && !assets.includes(event.data.running)) {
      event.source?.postMessage(message);
    }
  }).catch(() => {}));
});

self.addEventListener("fetch", event => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || event.request.method !== "GET") return;

  if (event.request.mode === "navigate") {
    const { ready, response } = refreshShell();
    event.waitUntil(ready.catch(() => {}));
    event.respondWith(response.then(fresh => fresh.clone())
      .catch(async () => (await caches.match("/")) || fetch(event.request)));
    return;
  }
  if (url.pathname.startsWith("/assets/") || ["/manifest.json", "/fonts/fonts.css"].includes(url.pathname)) {
    event.respondWith(caches.match(event.request).then(cached => cached || fetch(event.request)));
  }
});

function parsePushPayload(data) {
  if (!data) return {};
  try {
    const parsed = data.json();
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    try {
      const text = data.text();
      return text ? { body: text } : {};
    } catch {
      return {};
    }
  }
}

function buildThreadTargetUrl(threadId, environmentId) {
  if (typeof threadId !== "string" || !threadId) return "/";
  const params = new URLSearchParams();
  params.set("thread", threadId);
  if (typeof environmentId === "string" && environmentId) params.set("env", environmentId);
  return "/#" + params.toString();
}

self.addEventListener("push", event => {
  const payload = parsePushPayload(event.data);
  const threadId = typeof payload.threadId === "string" ? payload.threadId : "";
  const environmentId = typeof payload.environmentId === "string" ? payload.environmentId : "";
  const kind = typeof payload.kind === "string" ? payload.kind : "";
  const title = typeof payload.title === "string" && payload.title.trim() ? payload.title.trim() : "Tavcode";
  const body = typeof payload.body === "string" && payload.body.trim() ? payload.body.trim() : "有新的狀態更新";
  const tag = typeof payload.tag === "string" && payload.tag.trim()
    ? payload.tag.trim()
    : (threadId ? (environmentId ? "tavcode:" + environmentId + ":" + threadId : "tavcode:" + threadId) : "tavcode");

  event.waitUntil((async () => {
    const clients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    const focused = clients.some(client => client.visibilityState === "visible" && client.focused);
    if (focused) return;
    await self.registration.showNotification(title, {
      body,
      tag,
      renotify: true,
      data: { threadId, environmentId, kind },
      icon: "/icon-192.png",
      badge: "/icon-192.png",
    });
  })());
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  const data = event.notification.data && typeof event.notification.data === "object" ? event.notification.data : {};
  const threadId = typeof data.threadId === "string" ? data.threadId : "";
  const environmentId = typeof data.environmentId === "string" ? data.environmentId : "";
  const targetUrl = buildThreadTargetUrl(threadId, environmentId);

  event.waitUntil((async () => {
    const clients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    const sameOrigin = clients.filter(c => {
      try { return !c.url || new URL(c.url).origin === self.location.origin; }
      catch { return false; }
    });
    const client =
      sameOrigin.find(c => c.focused) ||
      sameOrigin.find(c => c.visibilityState === "visible") ||
      sameOrigin[0];
    if (!client) return self.clients.openWindow(targetUrl);
    if (threadId) {
      client.postMessage({ type: "OPEN_THREAD", threadId, environmentId: environmentId || undefined });
    }
    return client.focus ? client.focus() : undefined;
  })());
});

self.addEventListener("pushsubscriptionchange", event => {
  event.waitUntil((async () => {
    const key = event.oldSubscription?.options?.applicationServerKey;
    if (key && self.registration?.pushManager?.subscribe) {
      try {
        await self.registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
      } catch {
        // The foreground app will recover the subscription on next open/reconnect.
      }
    }
    const clients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    for (const client of clients) {
      client.postMessage({ type: "PUSH_SUBSCRIPTION_CHANGED" });
    }
  })());
});
