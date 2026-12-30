import test from "node:test";
import assert from "node:assert/strict";
import { backgroundTasks } from "./src/lib/backgroundTasks.ts";

test("AGY commands become background work when the assistant speaks before completion", () => {
  const call = { kind: "tool_call", payload: { kind: "execute", status: "in_progress",
    rawInput: { CommandLine: "test", WaitMsBeforeAsync: 500 } } };
  const reply = { kind: "assistant_message", payload: { content: "started" } };
  assert.deepEqual(backgroundTasks([call]), []);
  assert.equal(backgroundTasks([call, reply])[0].label, "test");
  assert.deepEqual(backgroundTasks([call, { kind: "user_message", payload: {} }, reply]), []);
  call.payload.status = "completed";
  assert.deepEqual(backgroundTasks([call, reply]), []);
});
