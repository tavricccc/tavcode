import assert from "node:assert/strict";
import test from "node:test";
import {
  firstVisiblePane, insertPane, paneCapacity, resizePair, retainPanes, selectPane,
} from "./src/lib/chatLayout.ts";

const pair = { paneIds: ["a", "b"], activeThreadId: "b" };

test("usable width sets a one to four column limit", () => {
  assert.deepEqual([0, 839, 840, 1259, 1260, 1679, 1680, 3840].map(paneCapacity),
    [1, 1, 2, 2, 3, 3, 4, 4]);
});

test("sidebar selection focuses an open conversation or replaces only the focused pane", () => {
  const left = selectPane(pair, "a");
  assert.deepEqual(left, { ...pair, activeThreadId: "a" });
  assert.deepEqual(selectPane(left, "c"), { paneIds: ["c", "b"], activeThreadId: "c" });
  const draft = selectPane(left, null);
  assert.deepEqual(selectPane(selectPane(draft, "b"), null), draft);
});

test("drops insert on the requested side and move an existing thread even at capacity", () => {
  assert.deepEqual(insertPane(pair, "c", "a", false, 3), { paneIds: ["c", "a", "b"], activeThreadId: "c" });
  assert.deepEqual(insertPane(pair, null, "a", true, 3), { paneIds: ["a", null, "b"], activeThreadId: null });
  assert.equal(insertPane(pair, "c", "b", true, 2), null);
  assert.deepEqual(insertPane(pair, "a", "b", true, 2), { paneIds: ["b", "a"], activeThreadId: "a" });
  assert.deepEqual(insertPane(pair, "b", "b", true, 2), pair);
  assert.deepEqual(pair.paneIds, ["a", "b"]);
});

test("closing panes keeps the draft or selects an adjacent thread and never leaves a blank workspace", () => {
  const draft = insertPane(pair, null, "a", true, 3);
  assert.deepEqual(retainPanes(draft, id => id !== "a"), { paneIds: [null, "b"], activeThreadId: null });
  assert.deepEqual(retainPanes(draft, id => id !== null), pair);
  assert.deepEqual(retainPanes(pair, id => id !== "b"), { paneIds: ["a"], activeThreadId: "a" });
  assert.deepEqual(retainPanes(pair, () => false), { paneIds: [null], activeThreadId: null });
});

test("folding keeps the focused pane visible and does not shift neighbours on focus", () => {
  for (let count = 1; count <= 4; count++) {
    for (let capacity = 1; capacity <= 4; capacity++) {
      for (let active = 0; active < count; active++) {
        for (let previous = 0; previous <= 3; previous++) {
          const start = firstVisiblePane(active, count, capacity, previous);
          assert.ok(start >= 0 && start <= active && start + capacity > active);
          assert.ok(start <= Math.max(0, count - capacity));
          for (let i = start; i < Math.min(count, start + capacity); i++)
            assert.equal(firstVisiblePane(i, count, capacity, start), start);
        }
      }
    }
  }
});

test("resizing changes only the adjacent pair and respects minimum widths", () => {
  const widths = [450, 600, 550, 480];
  assert.deepEqual(resizePair(widths, 1, 100), [450, 700, 450, 480]);
  assert.deepEqual(resizePair(widths, 1, 500), [450, 730, 420, 480]);
  assert.deepEqual(resizePair(widths, 1, -500), [450, 420, 730, 480]);
});
