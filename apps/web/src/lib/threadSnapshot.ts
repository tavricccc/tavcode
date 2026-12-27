import type { Thread } from "@tavcode/shared";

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
