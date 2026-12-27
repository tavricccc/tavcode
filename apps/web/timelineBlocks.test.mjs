import assert from "node:assert/strict";
import test from "node:test";
import { timelineBlocks } from "./src/lib/timelineBlocks.ts";

const event = (kind, createdAt, payload = {}) => ({ kind, createdAt, payload });
const start = [event("user_message", "0"), event("tool_call", "1")];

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
