// Only cache public shell assets. Never cache API responses or pairing links.
const shell = "tavcode-shell-v1";
async function refreshShell() {
  const response = await fetch("/", { cache: "no-store" });
  if (!response.ok) throw new Error("Shell unavailable");
  const html = await response.clone().text();
  const assets = [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map((m) => m[1]);
  if (!assets.length) throw new Error("Missing shell assets");
  const cache = await caches.open(shell);
  await cache.addAll([...assets, "/manifest.json", "/fonts/fonts.css"]);
  await cache.put("/", response);
  for (const key of await cache.keys()) {
    const path = new URL(key.url).pathname;
    if (path.startsWith("/assets/") && !assets.includes(path)) await cache.delete(key);
  }
}
self.addEventListener("install", (event) => event.waitUntil(refreshShell()));
self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || event.request.method !== "GET") return;
  if (event.request.mode === "navigate" && url.pathname === "/") {
    event.respondWith(caches.match("/").then((cached) => cached || fetch(event.request)));
    event.waitUntil(refreshShell());
  } else if (url.pathname.startsWith("/assets/") || ["/manifest.json", "/fonts/fonts.css"].includes(url.pathname)) {
    event.respondWith(caches.match(event.request).then((cached) => cached || fetch(event.request)));
  }
});
