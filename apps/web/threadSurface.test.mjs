import assert from "node:assert/strict";
import test from "node:test";
import { ThreadSurfaces } from "./src/lib/threadSurface.ts";

const open = {
  surfaceOpen: true,
  surfaceTabs: [{ id: "diff", kind: "diff" }, { id: "sub_x", kind: "subagent", threadId: "x" }],
  activeSurfaceTabId: "sub_x",
};
const closed = { surfaceOpen: false, surfaceTabs: [], activeSurfaceTabId: null };
const all = () => true;

test("another conversation starts without the previous conversation's subagent panel", () => {
  const surfaces = new ThreadSurfaces();
  surfaces.save("a", open);
  assert.deepEqual(surfaces.restore("b", all), closed);
  assert.deepEqual(surfaces.restore(null, all), closed);
  assert.deepEqual(surfaces.restore("a", all), open);
});

test("tabs that no longer exist are dropped when returning", () => {
  const surfaces = new ThreadSurfaces();
  surfaces.save("a", open);
  assert.deepEqual(surfaces.restore("a", tab => tab.kind !== "subagent"),
    { surfaceOpen: true, surfaceTabs: [open.surfaceTabs[0]], activeSurfaceTabId: "diff" });
  assert.deepEqual(surfaces.restore("a", () => false), closed);
  surfaces.forget("a");
  assert.deepEqual(surfaces.restore("a", all), closed);
});
