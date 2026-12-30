import assert from "node:assert/strict";
import test from "node:test";
import { collectProjectChoices } from "./src/lib/projectChoices.ts";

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
