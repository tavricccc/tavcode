// null represents the single unsent new-chat draft.
export type PaneId = string | null;
export interface ChatLayout {
  paneIds: PaneId[];
  activeThreadId: PaneId;
}

export const MIN_PANE_WIDTH = 420;
export const MAX_PANES = 4;
export const THREAD_DRAG_TYPE = "application/x-tavcode-thread";

export function paneCapacity(width: number) {
  return Math.min(MAX_PANES, Math.max(1, Math.floor(width / MIN_PANE_WIDTH)));
}

export function selectPane({ paneIds, activeThreadId }: ChatLayout, id: PaneId): ChatLayout {
  return {
    paneIds: paneIds.includes(id) ? paneIds : paneIds.map(p => p === activeThreadId ? id : p),
    activeThreadId: id,
  };
}

export function insertPane({ paneIds }: ChatLayout, id: PaneId, target: PaneId, after: boolean, limit: number): ChatLayout | null {
  if (!paneIds.includes(target) || (!paneIds.includes(id) && paneIds.length >= limit)) return null;
  if (target === id) return { paneIds, activeThreadId: id };
  const next = paneIds.filter(p => p !== id);
  next.splice(next.indexOf(target) + Number(after), 0, id);
  return { paneIds: next, activeThreadId: id };
}

export function retainPanes({ paneIds, activeThreadId }: ChatLayout, keep: (id: PaneId) => boolean): ChatLayout {
  const next = paneIds.filter(keep);
  if (!next.length) return { paneIds: [null], activeThreadId: null };
  const index = Math.min(paneIds.indexOf(activeThreadId), next.length - 1);
  return { paneIds: next, activeThreadId: next.includes(activeThreadId) ? activeThreadId : next[index] };
}

// Keep the same neighbours when focus changes within a narrowed workspace.
export function firstVisiblePane(active: number, count: number, capacity: number, start: number) {
  return Math.max(0, active - capacity + 1, Math.min(start, active, count - capacity));
}

export function resizePair(widths: number[], index: number, delta: number) {
  const next = widths.slice();
  const shift = Math.max(MIN_PANE_WIDTH - widths[index], Math.min(delta, widths[index + 1] - MIN_PANE_WIDTH));
  next[index] += shift;
  next[index + 1] -= shift;
  return next;
}
