import type { EnvironmentPeer } from "@tavcode/shared";

type Access = { id: string; urls: string[]; token: string };
const storageKey = "tavcode.connections.v1";
const primaryKey = "tavcode.entry";
const defaultEntry = import.meta.env.VITE_TAVCODE_ENTRY || location.origin;
const savedEntry = localStorage.getItem(primaryKey);
let primary = savedEntry && savedEntry !== location.origin ? savedEntry : defaultEntry;
let access: Access[] = JSON.parse(localStorage.getItem(storageKey) || "[]");
const loopback = (url: string) => /^https?:\/\/(127\.0\.0\.1|localhost)(:|$)/.test(url);
function usable(url: string) {
  return /^https?:\/\/[^/@?#]+$/.test(url) &&
    (!loopback(url) || loopback(location.origin)) &&
    (location.protocol !== "https:" || url.startsWith("https:"));
}

export function entry() { return primary; }
export function selectEntry(url: string) {
  if (!usable(url)) throw new Error("無法使用此連線網址");
  primary = url;
  localStorage.setItem(primaryKey, url);
}

export function authFor(origin: string) {
  return access.find((a) => a.urls.includes(origin))?.token;
}

export function remember(items: Access[]) {
  access = [...access.filter((a) => !items.some((b) => a.id === b.id)), ...items.map((a) => ({
    ...a, urls: a.urls.filter(usable),
  }))];
  localStorage.setItem(storageKey, JSON.stringify(access));
}

export async function reachable(id: string, urls: string[]) {
  return Promise.any([...new Set(urls.filter(usable))].map(async (url) => {
    const res = await fetch(url + "/api/health", {
      signal: AbortSignal.timeout(3500), redirect: "error", cache: "no-store",
    });
    if (!res.ok || (await res.json()).environmentId !== id) throw new Error("裝置識別碼不符");
    return url;
  }));
}

export async function alternative() {
  return Promise.any(access.filter((a) => !a.urls.includes(primary)).map(async (a) => {
    const url = await reachable(a.id, a.urls);
    const res = await fetch(url + "/api/peers", {
      headers: { Authorization: "Bearer " + a.token }, signal: AbortSignal.timeout(4000), redirect: "error",
    });
    if (!res.ok) throw new Error("請重新配對");
    return url;
  }));
}

export async function resolvePeers(peers: EnvironmentPeer[]) {
  const res = await fetch(primary + "/api/peers/connections", {
    headers: authFor(primary) ? { Authorization: "Bearer " + authFor(primary) } : {},
    signal: AbortSignal.timeout(5000), redirect: "error",
  });
  if (!res.ok) throw new Error("無法同步裝置授權");
  const grants: Access[] = await res.json();
  access = access.filter((a) => a.urls.includes(primary) || peers.some((p) => p.id === a.id));
  remember(grants.filter((a) => !access.some((old) => old.id === a.id && old.urls.includes(location.origin))));
  return Promise.all(peers.map(async (p): Promise<EnvironmentPeer> => {
    try {
      const activeUrl = await reachable(p.id, p.urls);
      return { ...p, activeUrl, status: "online" };
    } catch {
      return { ...p, activeUrl: null, status: "offline" };
    }
  }));
}
