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

  if (event.request.mode === "navigate" && url.pathname === "/") {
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

self.addEventListener("push", event => {
  const { threadId, body } = event.data.json();
  event.waitUntil(self.registration.showNotification("Tavcode", {
    body, tag: threadId, data: { threadId }, icon: "/icon-192.png",
  }));
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  const { threadId } = event.notification.data;
  event.waitUntil((async () => {
    const [client] = await self.clients.matchAll({ type: "window" });
    if (!client) return self.clients.openWindow("/#thread=" + encodeURIComponent(threadId));
    client.postMessage({ type: "OPEN_THREAD", threadId });
    return client.focus();
  })());
});
