import assert from "node:assert/strict";
import test from "node:test";
import { accountLabel, contextPercent, remainingPercent, usageGroups, windowLabel } from "./src/lib/usage.ts";

test("usage keeps each device and account's own limits and reset times", () => {
  const usage = [
    { driver: "codex", environmentId: "pc", providerInstanceId: "work", windows: [{ id: "primary", usedPercent: 25, resetsAt: "2026-12-28T00:00Z" }] },
    { driver: "codex", environmentId: "pc", providerInstanceId: "home", windows: [{ id: "primary", usedPercent: 39, resetsAt: "2026-12-28T01:00Z" }] },
    { driver: "codex", environmentId: "mac", providerInstanceId: "work", windows: [] },
    { driver: "claude", environmentId: "mac", providerInstanceId: "other", windows: [] },
  ];
  const groups = usageGroups(usage, "all", "all");
  assert.deepEqual(groups[0].accounts, usage.slice(0, 3));
  assert.deepEqual(groups[1].accounts, [usage[3]]);
  assert.deepEqual(usageGroups(usage, "mac", "codex")[0].accounts, [usage[2]]);
  assert.deepEqual(usageGroups(usage, "pc", "claude"), []);
  assert.deepEqual(groups[0].accounts.flatMap(a => a.windows.map(w => remainingPercent(w.usedPercent))), [75, 61]);
});

test("only disambiguate matching account labels on the same device", () => {
  const work = { environmentId: "pc", providerInstanceId: "1", providerInstanceName: "work", displayName: "Codex" };
  const home = { ...work, providerInstanceId: "2", providerInstanceName: "home" };
  const remote = { ...work, environmentId: "mac" };
  assert.equal(accountLabel(work, [work, home, remote]), "Codex · work");
  assert.equal(accountLabel(home, [work, home, remote]), "Codex · home");
  assert.equal(accountLabel(remote, [work, home, remote]), "Codex");
  assert.equal(accountLabel(work, [work, remote]), "Codex");
});

test("context shows used capacity, quota shows remaining capacity", () => {
  assert.equal(contextPercent(84201, 128000), 66);
  assert.equal(contextPercent(0, 128000), 0);
  assert.equal(contextPercent(-1, 128000), null);
  assert.equal(contextPercent(42, 0), null);
  assert.equal(contextPercent(129000, 128000), 100);
  assert.equal(remainingPercent(106), 0);
  assert.equal(remainingPercent(-4), 100);
  assert.equal(windowLabel("weekly Opus"), "每週 Opus");
  assert.equal(windowLabel("Claude and GPT models weekly"), "其他模型 每週");
  assert.equal(windowLabel("Claude and GPT models 5h"), "其他模型 5 小時");
});
