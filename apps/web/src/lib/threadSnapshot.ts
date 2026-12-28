import type { Thread, ThreadEvent } from "@tavcode/shared";

// Subscribe to live events only after a complete history read. A temporary
// failure on a later page must not cost another download of all earlier pages.
export async function readThreadHistory(
  afterSeq: number | undefined,
  signal: AbortSignal,
  fetchPage: (cursor: number | undefined, signal: AbortSignal) => Promise<ThreadEvent[]>,
) {
  const events: ThreadEvent[] = [];
  const delays = [800, 2000, 5000];
  let retries = 0;
  while (true) {
    signal.throwIfAborted();
    let page: ThreadEvent[];
    try {
      page = await fetchPage(afterSeq, AbortSignal.any([signal, AbortSignal.timeout(20_000)]));
    } catch (error) {
      signal.throwIfAborted();
      const status = (error as { status?: number })?.status;
      const temporary = error instanceof TypeError || (error instanceof DOMException && error.name === "TimeoutError")
        || status === 408 || (status !== undefined && status >= 500);
      if (!temporary || retries === delays.length) throw error;
      await new Promise<void>(resolve => {
        const done = () => {
          clearTimeout(timer);
          signal.removeEventListener("abort", done);
          resolve();
        };
        const timer = setTimeout(done, delays[retries++]);
        signal.addEventListener("abort", done, { once: true });
      });
      continue;
    }
    signal.throwIfAborted();
    if (!page.length) return events;
    const last = page.at(-1)!.seq;
    if (!(last > (afterSeq ?? 0))) throw new Error("對話紀錄未向前更新");
    events.push(...page);
    if (page.length < 500) return events;
    afterSeq = last;
    retries = 0;
  }
}

// Reconcile one device's HTTP snapshot with WS updates received while it was
// loading. Other devices, including temporarily offline ones, keep their rows.
export function mergeThreadSnapshot(
  environmentId: string,
  incoming: Thread[],
  before: Thread[],
  current: Thread[],
  keepOther: (thread: Thread) => boolean = () => true,
) {
  const previous = new Map(before.filter(t => t.environmentId === environmentId).map(t => [t.id, t]));
  const merged = new Map(incoming.map(t => [t.id, t]));
  for (const thread of current) {
    if (thread.environmentId !== environmentId) {
      if (keepOther(thread)) merged.set(thread.id, thread);
      continue;
    }
    const snapshot = merged.get(thread.id);
    if (thread !== previous.get(thread.id) && (!snapshot || thread.updatedAt >= snapshot.updatedAt)) {
      merged.set(thread.id, thread);
    }
    previous.delete(thread.id);
  }
  for (const deleted of previous.keys()) merged.delete(deleted);
  return [...merged.values()].sort(
    (a, b) => Date.parse(b.lastMessageAt || b.updatedAt) - Date.parse(a.lastMessageAt || a.updatedAt),
  );
}

// Snapshots are already sorted. Most updates only change status or counts.
export function upsertSortedThread(threads: Thread[], incoming: Thread) {
  const index = threads.findIndex(t => t.id === incoming.id);
  const prior = threads[index];
  if (prior && prior.updatedAt > incoming.updatedAt) return threads;
  const thread = prior ? { ...prior, ...incoming } : incoming;
  const next = threads.slice();
  const timestamp = thread.lastMessageAt || thread.updatedAt;
  if (prior && timestamp === (prior.lastMessageAt || prior.updatedAt)) {
    next[index] = thread;
    return next;
  }
  if (prior) next.splice(index, 1);
  const time = Date.parse(timestamp);
  let low = 0, high = next.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    const other = Date.parse(next[mid].lastMessageAt || next[mid].updatedAt);
    // Keep the previous stable order for ties. A new thread wins ties.
    if (other > time || (other === time && mid < index)) low = mid + 1;
    else high = mid;
  }
  next.splice(low, 0, thread);
  return next;
}
