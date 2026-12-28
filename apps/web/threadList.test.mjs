import assert from "node:assert/strict";
import test from "node:test";
import { filterThreadList, formatShortAutoResume, scheduleKind, schedulePause } from "./src/lib/threadList.ts";

const ar = { providerInstanceId: "p", reason: "quota_exhausted", resumeAt: "2026-12-29T06:00:00Z" };
const queued = { id: "queued", providerInstanceId: "p", status: "stopped", autoResume: ar };
const interrupted = { id: "interrupted", status: "error", autoResume: {
  ...ar, reason: "limit_reached", resumeAt: "2026-12-29T05:00:00Z",
} };
const list = (rows, status = "all", patch = {}) => filterThreadList(rows,
  { status, query: "", environmentId: "all", ...patch }, {}).map(t => t.id);

test("a schedule supersedes the last turn, orders by due time and respects explicit filters", () => {
  const rows = [{ id: "running", status: "running" }, queued, { id: "error", status: "error" },
    interrupted, { ...queued, id: "manual", status: "error", autoResume: { ...ar, reason: "manual" } }];
  assert.deepEqual(list(rows), ["interrupted", "queued", "manual", "running", "error"]);
  assert.deepEqual(list(rows, "waiting"), ["interrupted", "queued", "manual"]);
  assert.deepEqual(list(rows, "error"), ["interrupted", "error"]);
  assert.deepEqual(list(rows, "active"), ["running"]);
  assert.deepEqual(list(rows, "all", { query: "manual" }), ["manual"]);
  assert.deepEqual(list(rows, "all", { environmentId: "other" }), []);
  assert.deepEqual(list([{ ...queued, autoResume: null }], "waiting"), []);
});

test("one-off schedules respect provider changes, automatic schedules also respect settings", () => {
  assert.ok(schedulePause(queued, false));
  const manual = { ...queued, autoResume: { ...ar, reason: "manual" } };
  assert.equal(schedulePause(manual, false), undefined);
  assert.ok(schedulePause({ ...manual, providerInstanceId: "other" }, true));
  assert.ok(schedulePause({ ...queued, autoResume: { ...ar, resumeAt: "?" } }, true));
  assert.equal(scheduleKind(manual.autoResume), "queued");
  assert.equal(scheduleKind(ar), "queued");
  assert.equal(scheduleKind(interrupted.autoResume), "interrupted");
  assert.equal(scheduleKind({ ...ar, retryCount: 1 }), "retry");
});

test("countdown distinguishes pending delivery from recovery near the deadline", () => {
  const due = Date.parse(ar.resumeAt);
  assert.equal(formatShortAutoResume(ar.resumeAt, due - 3_660_000, false), "1h 1m");
  assert.equal(formatShortAutoResume(ar.resumeAt, due - 60_000, true), "即將送出");
  assert.equal(formatShortAutoResume(ar.resumeAt, due + 1, false), "即將恢復");
});
