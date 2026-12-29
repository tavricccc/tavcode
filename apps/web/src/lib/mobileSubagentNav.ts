export type MobileSubagentReturnTo = "list" | "direct";

export interface MobileSubagentEntry {
  threadId: string;
  returnTo: MobileSubagentReturnTo;
  listParentThreadId?: string;
  listScrollTop?: number;
}

export interface MobileSubagentListRestore {
  parentThreadId: string;
  scrollTop: number;
}

export interface MobileSubagentNavState {
  stack: MobileSubagentEntry[];
  surfaceOpen: boolean;
  activeSurfaceTabId: string | null;
  pendingListScroll: MobileSubagentListRestore | null;
}

export interface PushMobileSubagentOptions {
  threadId: string;
  fromList?: boolean;
  listParentThreadId?: string;
  listScrollTop?: number;
}

export function pushMobileSubagent(
  state: MobileSubagentNavState,
  options: PushMobileSubagentOptions,
): MobileSubagentNavState {
  const top = state.stack[state.stack.length - 1];
  if (top?.threadId === options.threadId) {
    return {
      ...state,
      surfaceOpen: false,
      pendingListScroll: null,
    };
  }

  const fromList = Boolean(options.fromList);
  const entry: MobileSubagentEntry = fromList
    ? {
        threadId: options.threadId,
        returnTo: "list",
        listParentThreadId: options.listParentThreadId,
        listScrollTop: Math.max(0, Math.round(options.listScrollTop ?? 0)),
      }
    : {
        threadId: options.threadId,
        returnTo: "direct",
      };

  return {
    stack: [...state.stack, entry],
    surfaceOpen: false,
    activeSurfaceTabId: state.activeSurfaceTabId,
    pendingListScroll: null,
  };
}

export function popMobileSubagent(state: MobileSubagentNavState): {
  next: MobileSubagentNavState;
  popped: MobileSubagentEntry | null;
  reopenSubagentList: boolean;
} {
  if (state.stack.length === 0) {
    return { next: state, popped: null, reopenSubagentList: false };
  }

  const popped = state.stack[state.stack.length - 1];
  const nextStack = state.stack.slice(0, -1);

  if (nextStack.length > 0) {
    return {
      next: {
        stack: nextStack,
        surfaceOpen: false,
        activeSurfaceTabId: state.activeSurfaceTabId,
        pendingListScroll: null,
      },
      popped,
      reopenSubagentList: false,
    };
  }

  if (popped.returnTo === "list") {
    const pendingListScroll =
      popped.listParentThreadId !== undefined
        ? {
            parentThreadId: popped.listParentThreadId,
            scrollTop: Math.max(0, Math.round(popped.listScrollTop ?? 0)),
          }
        : null;
    return {
      next: {
        stack: [],
        surfaceOpen: true,
        activeSurfaceTabId: "subagents",
        pendingListScroll,
      },
      popped,
      reopenSubagentList: true,
    };
  }

  return {
    next: {
      stack: [],
      surfaceOpen: false,
      activeSurfaceTabId: state.activeSurfaceTabId,
      pendingListScroll: null,
    },
    popped,
    reopenSubagentList: false,
  };
}

export function computeMobileOverlayDepth(state: {
  surfaceOpen: boolean;
  stack: MobileSubagentEntry[];
}): number {
  if (state.stack.length > 0) {
    const base = state.stack[0].returnTo === "list" ? 1 : 0;
    const overlay = state.surfaceOpen ? 1 : 0;
    return base + state.stack.length + overlay;
  }
  return state.surfaceOpen ? 1 : 0;
}

export function popMobileOverlayStep(state: MobileSubagentNavState): {
  next: MobileSubagentNavState;
  closePreview: boolean;
  reopenSubagentList: boolean;
  changed: boolean;
} {
  if (state.stack.length > 0 && state.surfaceOpen) {
    return {
      next: {
        ...state,
        surfaceOpen: false,
      },
      closePreview: state.activeSurfaceTabId === "preview",
      reopenSubagentList: false,
      changed: true,
    };
  }

  if (state.stack.length > 0) {
    const { next, popped, reopenSubagentList } = popMobileSubagent(state);
    return {
      next,
      closePreview: false,
      reopenSubagentList,
      changed: popped !== null,
    };
  }

  if (state.surfaceOpen) {
    return {
      next: {
        ...state,
        surfaceOpen: false,
      },
      closePreview: state.activeSurfaceTabId === "preview",
      reopenSubagentList: false,
      changed: true,
    };
  }

  return {
    next: state,
    closePreview: false,
    reopenSubagentList: false,
    changed: false,
  };
}

export function pruneMobileSubagentStack(
  stack: MobileSubagentEntry[],
  existingThreadIds: ReadonlySet<string>,
): MobileSubagentEntry[] {
  if (stack.length === 0) return stack;
  const next = stack.filter((entry) => existingThreadIds.has(entry.threadId));
  return next.length === stack.length ? stack : next;
}

export interface HistoryLike {
  readonly state: unknown;
  pushState(data: unknown, unused: string, url?: string | URL | null): void;
  go(delta?: number): void;
}

const HISTORY_DEPTH_KEY = "tavcodeMobileDepth";

export function readMobileHistoryDepth(state: unknown): number {
  if (!state || typeof state !== "object") return 0;
  const value = (state as Record<string, unknown>)[HISTORY_DEPTH_KEY];
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0;
}

export function createMobileHistorySync(
  historyObj: HistoryLike,
  onSystemBack: (steps: number) => void,
) {
  let syncedDepth = readMobileHistoryDepth(historyObj.state);
  let pendingSyntheticPops = 0;

  return {
    syncDepth(targetDepth: number) {
      const safeTarget = Math.max(0, Math.floor(targetDepth));
      if (safeTarget > syncedDepth) {
        const baseState =
          historyObj.state && typeof historyObj.state === "object"
            ? { ...(historyObj.state as Record<string, unknown>) }
            : {};
        for (let depth = syncedDepth + 1; depth <= safeTarget; depth += 1) {
          historyObj.pushState({ ...baseState, [HISTORY_DEPTH_KEY]: depth }, "");
        }
        syncedDepth = safeTarget;
      } else if (safeTarget < syncedDepth) {
        const delta = safeTarget - syncedDepth;
        syncedDepth = safeTarget;
        pendingSyntheticPops += 1;
        historyObj.go(delta);
      }
    },

    handlePopState(nextState: unknown) {
      if (pendingSyntheticPops > 0) {
        pendingSyntheticPops -= 1;
        return;
      }
      const nextDepth = readMobileHistoryDepth(nextState);
      if (nextDepth < syncedDepth) {
        const steps = syncedDepth - nextDepth;
        syncedDepth = nextDepth;
        onSystemBack(steps);
      } else {
        syncedDepth = nextDepth;
      }
    },

    getSyncedDepth() {
      return syncedDepth;
    },
  };
}
