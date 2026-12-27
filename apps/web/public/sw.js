// Only cache public shell assets. Never cache API responses or pairing links.
const SHELL_CACHE = "tavcode-shell-v2";

function extractAssets(html) {
  return [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map((m) => m[1]).sort();
}

async function notifyClients(message) {
  const clients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
  for (const client of clients) {
    client.postMessage(message);
  }
}

async function refreshShell(notifyOnChange = false) {
  const cache = await caches.open(SHELL_CACHE);
  const prevResp = await cache.match("/");
  const prevAssets = prevResp ? extractAssets(await prevResp.text()) : [];

  const response = await fetch("/", { cache: "no-store" });
  if (!response.ok) throw new Error("Shell unavailable");
  const html = await response.clone().text();
  const assets = extractAssets(html);
  if (!assets.length) throw new Error("Missing shell assets");

  await cache.addAll([...assets, "/manifest.json", "/fonts/fonts.css"]);
  await cache.put("/", response);
  for (const key of await cache.keys()) {
    const pathname = new URL(key.url).pathname;
    if (pathname.startsWith("/assets/") && !assets.includes(pathname)) {
      await cache.delete(key);
    }
  }

  const changed = prevAssets.length > 0 && prevAssets.join("|") !== assets.join("|");
  if (changed && notifyOnChange) {
    await notifyClients({ type: "TAVCODE_SHELL_UPDATED", assets });
  }
  return changed;
}

self.addEventListener("install", (event) => {
  self.skipWaiting();
  event.waitUntil(refreshShell(false).catch(() => {}));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(names.filter((n) => n !== SHELL_CACHE).map((n) => caches.delete(n)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("message", (event) => {
  if (event.data?.type === "CHECK_UPDATE") {
    event.waitUntil(refreshShell(true).catch(() => {}));
  }
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || event.request.method !== "GET") return;

  if (event.request.mode === "navigate" && url.pathname === "/") {
    // Network-first for HTML shell so iOS/desktop PWA always picks up new deploys immediately when online.
    event.respondWith(
      (async () => {
        try {
          const controller = new AbortController();
          const timer = setTimeout(() => controller.abort(), 4000);
          const fresh = await fetch("/", { cache: "no-store", signal: controller.signal });
          clearTimeout(timer);
          if (fresh.ok) {
            const cache = await caches.open(SHELL_CACHE);
            const html = await fresh.clone().text();
            const assets = extractAssets(html);
            if (assets.length) {
              event.waitUntil(
                cache.addAll([...assets, "/manifest.json", "/fonts/fonts.css"]).then(async () => {
                  await cache.put("/", fresh.clone());
                  for (const key of await cache.keys()) {
                    const p = new URL(key.url).pathname;
                    if (p.startsWith("/assets/") && !assets.includes(p)) await cache.delete(key);
                  }
                }).catch(() => {}),
              );
            }
            return fresh;
          }
        } catch {
          // offline or timed out -> fall back to cached shell
        }
        return (await caches.match("/")) || fetch(event.request);
      })(),
    );
    return;
  }

  if (url.pathname.startsWith("/assets/") || ["/manifest.json", "/fonts/fonts.css"].includes(url.pathname)) {
    event.respondWith(caches.match(event.request).then((cached) => cached || fetch(event.request)));
  }
});
