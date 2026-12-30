import assert from "node:assert/strict";
import test from "node:test";
import { timelineBlocks } from "./src/lib/timelineBlocks.ts";

const event = (kind, createdAt, payload = {}) => ({ kind, createdAt, payload });
const start = [event("user_message", "0"), event("tool_call", "1")];

test("all tool batches in the current turn stay active until the reply finishes", () => {
  const events = [...start, event("user_message", "2"), event("tool_call", "3", { status: "completed" }),
    event("system_notice", "4"), event("tool_call", "5"), event("assistant_delta", "6")];
  const active = running => timelineBlocks(events, running).filter(b => b.type === "work").map(b => b.active);
  assert.deepEqual(active(true), [false, true, true]);
  assert.deepEqual(active(false), [false, false, false]);
});

test("streaming pauses timing and further tools resume the same turn", () => {
  const progress = [...start, event("assistant_delta", "3")];
  assert.deepEqual(timelineBlocks(progress, true)[1].timing, { start: "0", end: "3", live: false });
  const work = [...progress, event("tool_call", "5"), event("tool_call", "6")];
  const blocks = timelineBlocks(work, true);
  assert.equal(blocks[1].timing.live, true);
  assert.equal(blocks.length, 2);
  assert.deepEqual(blocks[1].items, [
    { type: "batch", events: start.slice(1) },
    { type: "event", event: progress[2] },
    { type: "batch", events: work.slice(3) },
  ]);
  const reply = event("assistant_delta", "10");
  const result = timelineBlocks([...work, reply], true);
  assert.equal(result[1].timing.end, "10");
  assert.deepEqual(result[2], { type: "event", event: reply });
});

test("approval stays visible and a new prompt starts its own group", () => {
  const approval = event("approval_request", "2");
  const blocks = timelineBlocks([...start, approval, event("tool_call", "3"), ...start], true);
  assert.equal(blocks[2].event, approval);
  assert.equal(blocks[3].timing, undefined);
  assert.equal(blocks[1].timing.live, false);
  assert.equal(blocks[5].timing.live, true);
});

test("completed output and later status retain the first chunk time", () => {
  const events = [...start, event("assistant_message", "15", { _streamStartedAt: "10" }),
    event("status_change", "16", { status: "idle" })];
  assert.deepEqual(timelineBlocks(events, false)[1].timing, { start: "0", end: "10", live: false });
});

test("the outer group stays active through streaming and folds all progress on completion", () => {
  const progress = event("assistant_message", "1");
  const final = event("assistant_delta", "4");
  const events = [start[0], progress, start[1], final];
  assert.equal(timelineBlocks(events, true)[1].active, true);
  const blocks = timelineBlocks(events, false);
  assert.equal(blocks[1].active, false);
  assert.equal(blocks[1].items[0].event, progress);
  assert.equal(blocks[2].event, final);
});
import { backgroundTasks } from "./src/lib/backgroundTasks.ts";

test("only explicit agent tasks count, never processes or foreground calls", () => {
  const tasks = backgroundTasks([
    event("tool_call", "1", { rawInput: { command: "node" }, pid: 123 }),
    event("tool_call", "2", { rawInput: { run_in_background: true, command: "build" } }),
    event("tool_call", "3", { background: true, status: "completed" }),
  ]);
  assert.deepEqual(tasks.filter(t => t.active).map(t => t.label), ["build"]);
  assert.equal(tasks.length, 2);
});

test("only a finished turn's final report gets actions", () => {
  const events = [...start, event("assistant_message", "2"), event("tool_call", "3"),
    event("assistant_message", "4", { stopReason: "end_turn" })];
  assert.equal(timelineBlocks(events, true).at(-1).final, undefined);
  const done = timelineBlocks(events, false);
  assert.equal(done[1].items[1].final, undefined);
  assert.equal(done.at(-1).final, true);
  assert.equal(timelineBlocks([...events, ...start], true)[2].final, true);
});

test("show each child result once, retaining metadata and later runs", () => {
  const spawn = event("subagent_spawned", "2026-12-29T13:55:00Z", { childThreadId: "c", title: "check" });
  const done = event("subagent_completed", "2026-12-29T13:55:02Z", { childThreadId: "c", outcome: "error" });
  const next = event("subagent_spawned", "2026-12-29T13:55:03Z", { childThreadId: "c" });
  const blocks = timelineBlocks([...start, spawn, done, next], true);
  assert.equal(blocks.length, 4);
  assert.deepEqual(blocks[1].items, [{ type: "batch", events: start.slice(1) }]);
  assert.deepEqual(blocks[2].event.payload, { ...done.payload, title: "check", durationMs: 2000 });
  assert.equal(blocks[3].items[0].event, next);
  assert.equal(timelineBlocks([spawn, done], false).length, 1);
  assert.equal(timelineBlocks([done], false)[0].event, done);
  assert.equal(done.payload.title, undefined);
});

test("legacy replies have actions only after uninterrupted completion", () => {
  const reply = event("assistant_message", "2", { content: "old reply" });
  const events = [...start, reply];
  assert.equal(timelineBlocks(events, false).at(-1).final, true);
  assert.equal(timelineBlocks(events, true).at(-1).final, undefined);
  assert.equal(timelineBlocks([...events, ...start], true)[2].final, true);
  for (const next of [
    event("tool_call", "3"), event("error", "3"), event("status_change", "3", { status: "stopped" }),
    event("assistant_delta", "3"), event("assistant_message", "3", { stopReason: "cancelled" }),
  ]) {
    assert.equal(timelineBlocks([...events, next], false).some(block => block.final), false);
  }
});

import { mergeEvent } from "./src/lib/mergeEvent.ts";

test("ACP plan snapshots replace only the current plan and preserve pending prompts", () => {
  const rows = [];
  const push = (kind, id, payload) => mergeEvent(rows, { ...event(kind, id, payload), id });
  push("user_message", "1");
  push("plan", "2", { entries: [{ content: "a" }] });
  push("user_message", "3", { pending: true });
  push("plan", "4", { entries: [{ content: "b" }] });
  assert.deepEqual(rows.map(e => e.id), ["1", "2", "3"]);
  assert.equal(rows[1].payload.entries[0].content, "b");
  push("status_change", "5", { messageId: "3", status: "started" });
  push("plan", "6", { entries: [] });
  assert.equal(rows.length, 4);
  assert.equal(timelineBlocks(rows, true).at(-1).items[0].events[0].id, "6");
});

test("tool IDs can repeat across sessions and status updates never hide output", () => {
  const rows = [];
  const push = (kind, payload) => mergeEvent(rows, event(kind, "1", { toolCallId: "id", ...payload }));
  push("tool_call", { title: "old", status: "completed" });
  push("tool_call", { title: "new" });
  push("tool_update", { rawOutput: "output" });
  push("tool_update", { status: "completed" });
  assert.equal(rows.length, 2);
  assert.equal(rows[0].payload.rawOutput, undefined);
  assert.equal(rows[1].payload.terminalOutput, undefined);
  assert.equal(rows[1].payload.rawOutput, "output");
  for (const data of ["abc", "def"]) push("tool_update", { _meta: { terminal_output_delta: { data } } });
  assert.equal(rows[1].payload.terminalOutput, "abcdef");
});

import { editPaths } from "./src/lib/editPaths.ts";

test("ACP tool_call_update preserves existing fields when optional fields are null or empty placeholders", () => {
  const rows = [];
  const push = (kind, payload) => mergeEvent(rows, event(kind, "1", { toolCallId: "t1", ...payload }));
  push("tool_call", { title: "Terminal", kind: "execute", rawInput: {}, content: [] });
  push("tool_update", { title: "git status", rawInput: { command: "git status" }, locations: [{ path: "/repo/a.ts" }] });
  push("tool_update", { title: "Terminal", rawInput: {}, locations: [], content: [], status: "completed", _meta: { terminal_output: { data: "clean\n" } } });
  assert.equal(rows[0].payload.title, "git status");
  assert.equal(rows[0].payload.kind, "execute");
  assert.deepEqual(rows[0].payload.rawInput, { command: "git status" });
  assert.deepEqual(rows[0].payload.locations, [{ path: "/repo/a.ts" }]);
  assert.equal(rows[0].payload.terminalOutput, "clean\n");
  assert.equal(rows[0].payload.status, "completed");
});

test("editPaths prioritizes ACP diff content and mutating ToolCallKind locations", () => {
  assert.deepEqual(editPaths({ kind: "delete", locations: [{ path: "/repo/old.ts" }] }), ["/repo/old.ts"]);
  assert.deepEqual(editPaths({ kind: "move", locations: [{ path: "/repo/moved.ts" }] }), ["/repo/moved.ts"]);
  assert.deepEqual(
    editPaths({ kind: "read", locations: [{ path: "/repo/read.ts" }], rawInput: { patch: "*** Update File: /x" } }),
    [],
  );
  assert.deepEqual(
    editPaths({ kind: "other", content: [{ type: "diff", path: "/repo/diff.ts" }] }),
    ["/repo/diff.ts"],
  );
});

test("live chunks, replay, final snapshot and queued delivery converge", async () => {
  const { mergeEvent } = await import("./src/lib/mergeEvent.ts");
  const rows = [];
  const add = (id, kind, payload, seq = 0) => mergeEvent(rows, { id, kind, payload, seq });
  const chunk = { _streamKey: "a", _chunk: 1, text: "好" };
  add("a", "assistant_delta", chunk);
  add("a", "assistant_delta", chunk);
  assert.equal(rows[0].payload.text, "好");
  add("q", "user_message", { pending: true }, 1);
  add("a", "assistant_delta", { ...chunk, _chunk: 2 });
  assert.equal(rows[0].payload.text, "好好");
  add("t", "tool_call", {}, 2);
  add("a", "assistant_delta", { ...chunk, _snapshot: true });
  add("a", "assistant_message", { _streamKey: "a", content: "好好" }, 3);
  add("a", "assistant_delta", chunk);
  add("d", "status_change", { messageId: "q", status: "delivered" }, 4);
  assert.deepEqual(rows.map(e => e.id), ["a", "t", "q"]);
  assert.equal(rows[0].payload.content, "好好");
  assert.equal(rows[2].payload.pending, false);
});
