import assert from "node:assert/strict";
import test from "node:test";
import { matchCommands, slashCommands } from "./src/lib/slashCommands.ts";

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

test("command names outrank description hits and exact matches lead", () => {
  const commands = [
    { name: "review", description: "Review a commit" },
    { name: "compact", description: "" },
    { name: "com", description: "" },
  ];
  assert.deepEqual(matchCommands(commands, "com").map(c => c.name), ["com", "compact"]);
  assert.deepEqual(matchCommands(commands, "commit"), [commands[0]]);
  assert.deepEqual(matchCommands(commands, ""), commands);
});

test("legacy commands require a matching live session and ignore malformed and duplicate entries", () => {
  const events = [{ kind: "status_change", payload: { status: "commands", commands: [
    { name: "Review", input: { hint: "branch" } }, { name: "review" }, null, { name: "bad/name" },
  ] } }];
  assert.equal(slashCommands(events, "a", true).length, 6);
  const menu = slashCommands(events, "a", true, true);
  assert.equal(menu.length, 7);
  assert.equal(matchCommands(menu, "branch")[0].name, "Review");
  events[0].payload.providerInstanceId = "b";
  assert.equal(slashCommands(events, "a", true, true).length, 6);
});
