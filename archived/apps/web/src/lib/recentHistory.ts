import type { ThreadEvent } from "@tavcode/shared";

export type HistoryPage = { events: ThreadEvent[]; turns: ThreadEvent[]; before: number };
type Snapshot = { events: ThreadEvent[]; saved: number };
let database: Promise<IDBDatabase> | undefined;

function open() {
  return database ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("tavcode-recent", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("threads").createIndex("saved", "saved");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

export async function cachedHistory(key: string): Promise<Snapshot | undefined> {
  try {
    const db = await open();
    const row = await new Promise<Snapshot | undefined>((resolve, reject) => {
      const request = db.transaction("threads").objectStore("threads").get(key);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    if (row && Date.now() - row.saved < 7 * 86400000) return row;
  } catch { /* Private browsing may disable storage. */ }
}

export async function cacheHistory(key: string, page?: ThreadEvent[]) {
  try {
    const db = await open();
    const store = db.transaction("threads", "readwrite").objectStore("threads");
    if (!page) return void store.delete(key);
    // Avoid persisting interactive requests, large attachments and terminal output.
    const events: ThreadEvent[] = [];
    for (let i = page.length - 1; i >= 0 && events.length < 12; i--) {
      const e = page[i];
      if (e.payload.pending || (e.kind !== "assistant_message" && e.kind !== "user_message")) continue;
      events.push({ ...e, payload: { content: e.payload.content, source: e.payload.source } });
    }
    events.reverse();
    if (JSON.stringify(events).length > 500000) return void store.delete(key);
    store.put({events, saved: Date.now()}, key);
    const keys = store.index("saved").getAllKeys();
    keys.onsuccess = () => keys.result.slice(0, -16).forEach(k => store.delete(k));
  } catch { /* Cache failures do not affect live history. */ }
}
