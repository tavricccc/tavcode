import assert from "node:assert/strict";
import test from "node:test";
import { slashCommands } from "./src/lib/slashCommands.ts";

test("agent commands replace previous announcements and take precedence over local shortcuts", () => {
  const update = commands => ({ kind: "status_change", payload: { status: "commands", providerInstanceId: "a", commands } });
  const events = [update([{ name: "old" }]), update([{ name: "diff", input: { hint: "path" } }, { name: "review" }])];
  const list = slashCommands(events, "a", true);
  assert.equal(list.filter(c => c.name === "diff").length, 1);
  assert.equal(list[0].input.hint, "path");
  assert.equal(list[0].action, undefined);
  assert.ok(!list.some(c => c.name === "old"));
  assert.ok(!slashCommands(events, "b", true).some(c => c.name === "review"));
  assert.ok(!slashCommands(events, "a", false).some(c => c.action === "tasks"));
  assert.equal(slashCommands([], "a", true).find(c => c.name === "tasks").action, "tasks");
});
