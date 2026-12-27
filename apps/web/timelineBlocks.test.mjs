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
  assert.equal(blocks[3].timing, undefined);
  assert.deepEqual(blocks[3].events, work.slice(3));
  assert.equal(timelineBlocks([...work, event("assistant_delta", "10")], true)[1].timing.end, "10");
});

test("completed output and later status retain the first chunk time", () => {
  const events = [...start, event("assistant_message", "15", { _streamStartedAt: "10" }),
    event("status_change", "16", { status: "idle" })];
  assert.deepEqual(timelineBlocks(events, false)[1].timing, { start: "0", end: "10", live: false });
});
