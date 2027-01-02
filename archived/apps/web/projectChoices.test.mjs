import assert from "node:assert/strict";
import test from "node:test";
import { collectProjectChoices, locateProject } from "./src/lib/projectChoices.ts";

test("managed worktrees cannot become project locations through saved projects or old chats", () => {
  const repo = { name: "org/repo", environmentId: "pc", path: "C:\\repo", repoKey: "org/repo" };
  const choices = collectProjectChoices([
    { ...repo, path: "C:\\repo\\.claude\\worktrees\\agent-a" },
    repo,
    { ...repo, environmentId: "mac", path: "/src/repo" },
    { ...repo, path: "/home/me/.codex/worktrees/abc/repo", repoKey: undefined },
  ], [
    { environmentId: "pc", cwd: "C:\\home\\.Tavcode/worktrees/thr_123" },
    { environmentId: "mac", cwd: "/src/repo/.claude/worktrees/agent-b/src" },
    { environmentId: "pc", cwd: "C:\\repo", worktreePath: "C:\\scratch" },
    { environmentId: "mac", cwd: "/src/worktrees/demo" },
    { environmentId: "mac", cwd: "/src/.claude/worktrees-old" },
  ]);
  assert.deepEqual(choices.map(c => c.locations.map(l => l.path)), [
    ["C:\\repo", "/src/repo"], ["/src/worktrees/demo"], ["/src/.claude/worktrees-old"],
  ]);
});

test("the chosen device wins over any other device that has the project", () => {
  const locations = [{ environmentId: "laptop", path: "L" }, { environmentId: "pc", path: "P" }];
  const online = (id) => id === "laptop";
  assert.equal(locateProject(locations, "pc", online).path, "P");
  assert.equal(locateProject(locations, "pc", () => true).path, "P");
  assert.equal(locateProject(locations, "phone", online).path, "L");
});

test("folders missing from their device are not offered, even through old chats", () => {
  const gone = { name: "repo", environmentId: "pc", path: "C:\\Users\\laptop\\repo", missing: true };
  const choices = collectProjectChoices(
    [gone, { ...gone, environmentId: "laptop", missing: undefined }],
    [{ environmentId: "pc", cwd: gone.path }],
  );
  assert.deepEqual(choices.flatMap(c => c.locations.map(l => l.environmentId)), ["laptop"]);
});
