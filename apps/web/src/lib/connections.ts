import type { EnvironmentPeer } from "@tavcode/shared";

type Access = {
  id: string;
  urls: string[];
  token: string;
  /** This browser entered the pairing code itself. */
  direct?: boolean;
  /** The device that shared its own pairing, and can take it back. */
  via?: string;
};
const storageKey = "tavcode.connections.v1";
const primaryKey = "tavcode.entry";
const defaultEntry = import.meta.env.VITE_TAVCODE_ENTRY || location.origin;
function savedAccess(): Access[] {
  try {
    const items = JSON.parse(localStorage.getItem(storageKey) || "[]");
    return Array.isArray(items) ? items.filter(item => item && typeof item.id === "string" &&
      typeof item.token === "string" && Array.isArray(item.urls) &&
      item.urls.every((url: unknown) => typeof url === "string")) : [];
  } catch (error) {
    console.warn("無法讀取裝置連線設定", error);
    return [];
  }
}
let access = savedAccess();
const loopback = (url: string) => /^https?:\/\/(127\.0\.0\.1|localhost)(:|$)/.test(url);
// A page served by a device belongs to that device. A saved entry only matters
// for a page hosted elsewhere, or it would keep the app on another computer.
const servedByDevice = loopback(location.origin) || access.some((a) => a.urls.includes(location.origin));
let primary = (!servedByDevice && localStorage.getItem(primaryKey)) || defaultEntry;
function usable(url: string) {
  return /^https?:\/\/[^/@?#]+$/.test(url) &&
    (!loopback(url) || loopback(location.origin)) &&
    (location.protocol !== "https:" || url.startsWith("https:"));
}

export function entry() { return primary; }
export function selectEntry(url: string) {
  failOver(url);
  localStorage.setItem(primaryKey, url);
}
/** Uses another device until the page is reopened, without making it the usual one. */
export function failOver(url: string) {
  if (!usable(url)) throw new Error("無法使用此連線網址");
  primary = url;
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
  const controller = new AbortController();
  const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(3500)]);
  try {
    return await Promise.any([...new Set(urls.filter(usable))].map(async url => {
      const res = await fetch(url + "/api/health", { signal, redirect: "error", cache: "no-store" });
      if (!res.ok || (await res.json()).environmentId !== id) throw new Error("裝置識別碼不符");
      return url;
    }));
  } finally {
    controller.abort();
  }
}

export async function alternative() {
  return Promise.any(access.map(async (a) => {
    const url = await reachable(a.id, a.urls.filter(url => url !== primary));
    const res = await fetch(url + "/api/peers", {
      headers: { Authorization: "Bearer " + a.token }, signal: AbortSignal.timeout(4000), redirect: "error",
    });
    if (!res.ok) throw new Error("請重新配對");
    return url;
  }));
}

export async function resolvePeers(peers: EnvironmentPeer[], live: Map<string, string>, current: () => boolean) {
  const res = await fetch(primary + "/api/peers/connections", {
    headers: authFor(primary) ? { Authorization: "Bearer " + authFor(primary) } : {},
    signal: AbortSignal.timeout(5000), redirect: "error",
  });
  if (!res.ok) throw new Error("無法同步裝置授權");
  const grants: Access[] = await res.json();
  if (!current()) return [];
  // Devices paired elsewhere are not on this list, and must stay signed in.
  const via = access.find((a) => a.urls.includes(primary))?.id ?? primary;
  access = access.filter((a) => a.via !== via || peers.some((p) => p.id === a.id));
  remember(grants.map((grant): Access => {
    const own = access.find((a) => a.id === grant.id && (a.direct || a.urls.includes(location.origin)));
    return own ? { ...own, urls: [...new Set([...own.urls, ...grant.urls])] } : { ...grant, via };
  }));
  return Promise.all(peers.map(async (p): Promise<EnvironmentPeer> => {
    try {
      const connected = live.get(p.id);
      const activeUrl = connected && p.urls.includes(connected) ? connected : await reachable(p.id, p.urls);
      return { ...p, activeUrl, status: "online" };
    } catch {
      return { ...p, activeUrl: null, status: "offline" };
    }
  }));
}
