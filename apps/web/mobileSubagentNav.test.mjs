import assert from "node:assert/strict";
import test from "node:test";
import {
  computeMobileOverlayDepth,
  createMobileHistorySync,
  popMobileOverlayStep,
  popMobileSubagent,
  pruneMobileSubagentStack,
  pushMobileSubagent,
} from "./src/lib/mobileSubagentNav.ts";

function createFakeHistory() {
  const entries = [null];
  let index = 0;
  let onPopState = null;

  const history = {
    get state() {
      return entries[index];
    },
    get length() {
      return entries.length;
    },
    get index() {
      return index;
    },
    setPopStateListener(fn) {
      onPopState = fn;
    },
    pushState(data) {
      entries.splice(index + 1);
      entries.push(data);
      index = entries.length - 1;
    },
    go(delta = 0) {
      const next = Math.max(0, Math.min(entries.length - 1, index + delta));
      if (next === index) return;
      index = next;
      onPopState?.(entries[index]);
    },
    systemBack() {
      this.go(-1);
    },
  };

  return history;
}

test("opening subagent from list closes sheet, then back restores list and scroll, second back closes list", () => {
  let state = {
    stack: [],
    surfaceOpen: true,
    activeSurfaceTabId: "subagents",
    pendingListScroll: null,
  };
  assert.equal(computeMobileOverlayDepth(state), 1);

  state = pushMobileSubagent(state, {
    threadId: "sub-1",
    fromList: true,
    listParentThreadId: "parent-1",
    listScrollTop: 342.6,
  });
  assert.equal(state.surfaceOpen, false);
  assert.equal(state.stack.length, 1);
  assert.equal(state.stack[0].returnTo, "list");
  assert.equal(state.stack[0].listScrollTop, 343);
  assert.equal(computeMobileOverlayDepth(state), 2);

  // First back restores subagent list sheet and saved scroll position
  const firstBack = popMobileSubagent(state);
  assert.equal(firstBack.reopenSubagentList, true);
  assert.equal(firstBack.next.stack.length, 0);
  assert.equal(firstBack.next.surfaceOpen, true);
  assert.equal(firstBack.next.activeSurfaceTabId, "subagents");
  assert.deepEqual(firstBack.next.pendingListScroll, {
    parentThreadId: "parent-1",
    scrollTop: 343,
  });
  assert.equal(computeMobileOverlayDepth(firstBack.next), 1);

  // Second back closes the subagent list sheet
  const secondBack = popMobileOverlayStep(firstBack.next);
  assert.equal(secondBack.changed, true);
  assert.equal(secondBack.next.surfaceOpen, false);
  assert.equal(computeMobileOverlayDepth(secondBack.next), 0);
});

test("direct entry from timeline or background strip opens full page and back returns directly to parent", () => {
  let state = {
    stack: [],
    surfaceOpen: false,
    activeSurfaceTabId: null,
    pendingListScroll: null,
  };
  assert.equal(computeMobileOverlayDepth(state), 0);

  state = pushMobileSubagent(state, { threadId: "sub-direct", fromList: false });
  assert.equal(state.surfaceOpen, false);
  assert.equal(state.stack.length, 1);
  assert.equal(state.stack[0].returnTo, "direct");
  assert.equal(computeMobileOverlayDepth(state), 1);

  const back = popMobileSubagent(state);
  assert.equal(back.reopenSubagentList, false);
  assert.equal(back.next.stack.length, 0);
  assert.equal(back.next.surfaceOpen, false);
  assert.equal(back.next.pendingListScroll, null);
  assert.equal(computeMobileOverlayDepth(back.next), 0);
});

test("nested subagents unwind step by step and preserve original list return and scroll", () => {
  let state = {
    stack: [],
    surfaceOpen: true,
    activeSurfaceTabId: "subagents",
    pendingListScroll: null,
  };

  state = pushMobileSubagent(state, {
    threadId: "sub-1",
    fromList: true,
    listParentThreadId: "parent-1",
    listScrollTop: 210,
  });
  // Duplicate push of same top thread is idempotent
  const dup = pushMobileSubagent(state, { threadId: "sub-1", fromList: false });
  assert.equal(dup.stack.length, 1);

  // Open nested child sub-2 from inside sub-1
  state = pushMobileSubagent(state, { threadId: "sub-2", fromList: false });
  assert.deepEqual(state.stack.map((e) => e.threadId), ["sub-1", "sub-2"]);
  assert.equal(computeMobileOverlayDepth(state), 3);

  // Back from sub-2 returns to sub-1 without opening sheet
  const backToSub1 = popMobileSubagent(state);
  assert.equal(backToSub1.reopenSubagentList, false);
  assert.equal(backToSub1.next.surfaceOpen, false);
  assert.deepEqual(backToSub1.next.stack.map((e) => e.threadId), ["sub-1"]);
  assert.equal(computeMobileOverlayDepth(backToSub1.next), 2);

  // Back from sub-1 restores parent's subagent list with original scrollTop
  const backToList = popMobileSubagent(backToSub1.next);
  assert.equal(backToList.reopenSubagentList, true);
  assert.equal(backToList.next.surfaceOpen, true);
  assert.deepEqual(backToList.next.pendingListScroll, {
    parentThreadId: "parent-1",
    scrollTop: 210,
  });
  assert.equal(computeMobileOverlayDepth(backToList.next), 1);
});

test("file preview opened from subagent closes back to that subagent without losing stack", () => {
  let state = {
    stack: [],
    surfaceOpen: false,
    activeSurfaceTabId: null,
    pendingListScroll: null,
  };

  state = pushMobileSubagent(state, {
    threadId: "sub-1",
    fromList: true,
    listParentThreadId: "parent-1",
    listScrollTop: 180,
  });
  // Open file preview sheet on top of sub-1
  state = { ...state, surfaceOpen: true, activeSurfaceTabId: "preview" };
  assert.equal(computeMobileOverlayDepth(state), 3);

  // Pop overlay closes preview and keeps sub-1 active
  const closedPreview = popMobileOverlayStep(state);
  assert.equal(closedPreview.changed, true);
  assert.equal(closedPreview.closePreview, true);
  assert.equal(closedPreview.next.surfaceOpen, false);
  assert.deepEqual(closedPreview.next.stack.map((e) => e.threadId), ["sub-1"]);
  assert.equal(computeMobileOverlayDepth(closedPreview.next), 2);
});

test("browser history sync aligns system back and UI back across list -> subagent -> preview flows", () => {
  const history = createFakeHistory();
  let state = {
    stack: [],
    surfaceOpen: false,
    activeSurfaceTabId: null,
    pendingListScroll: null,
  };

  const sync = createMobileHistorySync(history, (steps) => {
    for (let i = 0; i < steps; i += 1) {
      const res = popMobileOverlayStep(state);
      state = res.next;
    }
  });
  history.setPopStateListener((nextState) => sync.handlePopState(nextState));

  const applyAndSync = (nextState) => {
    state = nextState;
    sync.syncDepth(computeMobileOverlayDepth(state));
  };

  // 1. Open subagent list sheet (depth 0 -> 1)
  applyAndSync({ ...state, surfaceOpen: true, activeSurfaceTabId: "subagents" });
  assert.equal(history.index, 1);
  assert.equal(sync.getSyncedDepth(), 1);

  // 2. Tap subagent from list (depth 1 -> 2)
  applyAndSync(
    pushMobileSubagent(state, {
      threadId: "sub-1",
      fromList: true,
      listParentThreadId: "parent-1",
      listScrollTop: 150,
    }),
  );
  assert.equal(history.index, 2);
  assert.equal(sync.getSyncedDepth(), 2);

  // 3. Open file preview inside subagent (depth 2 -> 3)
  applyAndSync({ ...state, surfaceOpen: true, activeSurfaceTabId: "preview" });
  assert.equal(history.index, 3);

  // 4. Close file preview via UI button (depth 3 -> 2, synthetic history.go(-1) must not double-pop)
  applyAndSync({ ...state, surfaceOpen: false, activeSurfaceTabId: "subagents" });
  assert.equal(history.index, 2);
  assert.equal(state.stack.length, 1);
  assert.equal(state.stack[0].threadId, "sub-1");

  // 5. System back returns to subagent list sheet with saved scroll (depth 2 -> 1)
  history.systemBack();
  sync.syncDepth(computeMobileOverlayDepth(state));
  assert.equal(history.index, 1);
  assert.equal(state.stack.length, 0);
  assert.equal(state.surfaceOpen, true);
  assert.deepEqual(state.pendingListScroll, { parentThreadId: "parent-1", scrollTop: 150 });

  // 6. Second system back closes subagent list sheet (depth 1 -> 0)
  history.systemBack();
  sync.syncDepth(computeMobileOverlayDepth(state));
  assert.equal(history.index, 0);
  assert.equal(state.surfaceOpen, false);
});

test("pruneMobileSubagentStack removes deleted threads while keeping valid entries", () => {
  const stack = [
    { threadId: "sub-1", returnTo: "list", listParentThreadId: "p", listScrollTop: 90 },
    { threadId: "sub-deleted", returnTo: "direct" },
  ];
  const pruned = pruneMobileSubagentStack(stack, new Set(["sub-1", "p"]));
  assert.deepEqual(pruned.map((e) => e.threadId), ["sub-1"]);

  // Returns original array reference when nothing was pruned
  const unchanged = pruneMobileSubagentStack(pruned, new Set(["sub-1", "p"]));
  assert.strictEqual(unchanged, pruned);
});
