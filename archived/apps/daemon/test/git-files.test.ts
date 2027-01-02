import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import {
  GitService,
  generateWorktreeSlug,
  isSensitiveRelativePath,
  parseGitNameStatus,
  parseGitNumstat,
  parseGitStatusPorcelain,
  resolvePersistedDiffCounts,
  resolveSafePath,
} from "../src/git/service.js";
import { parseAgyUsageJson } from "../src/usage/probes.js";

describe("GitService & Usage Parsers", () => {
  it("keeps Unicode and literal filenames relative to a nested workspace", async t => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-diff-"));
    t.after(() => fs.rmSync(root, {recursive:true, force:true}));
    const cwd = path.join(root, "子專案");
    fs.mkdirSync(cwd);
    const run = (...args: string[]) => execFileSync("git", args, {cwd:root, windowsHide:true});
    run("init", "-q");
    fs.writeFileSync(path.join(root, "outside.txt"), "ignore me");
    const name = "報告 [1].txt";
    fs.writeFileSync(path.join(cwd, name), "hello\nworld\n");
    run("add", "--", "子專案");
    fs.writeFileSync(path.join(cwd, "筆記.txt"), "one\n");
    const git = new GitService();
    const result = await git.getDiffSummary(cwd);
    assert.deepEqual(result.files.map(f => [f.path, f.added]), [[name, 2], ["筆記.txt", 1]]);
    assert.match((await git.getFileDiff(cwd, name)).diff, /\+world/);
    assert.match((await git.getFileDiff(cwd, "筆記.txt")).diff, /@@ -0,0 \+1,1 @@\n\+one\n$/);
    fs.symlinkSync(root, path.join(cwd, "external"), "junction");
    assert.throws(() => git.listDirectory(cwd, "external"), /traversal/);
    assert.throws(() => git.readFilePreview(cwd, "external/outside.txt"), /traversal/);
  });

  it("parses NUL-delimited renames with tabs and newlines in paths", () => {
    const name = "新增\nfile\t.txt";
    const record = name + "\0old.txt\0";
    assert.deepEqual(parseGitStatusPorcelain("R  " + record), [{path:name, oldPath:"old.txt", status:"renamed"}]);
    assert.deepEqual(parseGitNumstat("4\t1\t\0old.txt\0" + name + "\0").get(name), {added:4, removed:1});
  });
  it("blocks sensitive files and path traversal", () => {
    assert.equal(isSensitiveRelativePath(".env"), true);
    assert.equal(isSensitiveRelativePath("apps/web/.env.local"), true);
    assert.equal(isSensitiveRelativePath("certs/server.pem"), true);
    assert.equal(isSensitiveRelativePath("keys/private.key"), true);
    assert.equal(isSensitiveRelativePath(".ssh/config"), true);
    assert.equal(isSensitiveRelativePath("src/index.ts"), false);

    const root = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-git-test-"));
    try {
      fs.writeFileSync(path.join(root, ".env"), "SECRET=1", "utf8");
      fs.writeFileSync(path.join(root, "hello.txt"), "hi there", "utf8");
      const git = new GitService();

      const entries = git.listDirectory(root);
      assert.deepEqual(
        entries.map((e) => e.name),
        ["hello.txt"],
      );

      assert.throws(() => resolveSafePath(root, "../outside.txt"), /traversal/);
      assert.throws(() => git.readFilePreview(root, ".env"), /sensitive/);

      const preview = git.readFilePreview(root, "hello.txt");
      assert.equal(preview.content, "hi there");
      assert.equal(preview.binary, false);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  it("parses git status porcelain and numstat output", () => {
    const status = parseGitStatusPorcelain(
      [" M src/a.ts", "?? src/b.ts", "A  src/c.ts", "D  src/old.ts", "R  old.ts -> new.ts"].join("\n"),
    );
    assert.equal(status.length, 5);
    assert.equal(status[0].status, "modified");
    assert.equal(status[1].status, "untracked");
    assert.equal(status[2].status, "added");
    assert.equal(status[3].status, "deleted");
    assert.equal(status[4].status, "renamed");
    assert.equal(status[4].oldPath, "old.ts");

    const numstat = parseGitNumstat("12\t4\tsrc/a.ts\n5\t0\tsrc/c.ts\n");
    assert.deepEqual(numstat.get("src/a.ts"), { added: 12, removed: 4 });
    assert.deepEqual(numstat.get("src/c.ts"), { added: 5, removed: 0 });

    const nameStatus = parseGitNameStatus("M\0src/a.ts\0A\0src/c.ts\0D\0src/old.ts\0R100\0old.ts\0new.ts\0");
    assert.deepEqual(nameStatus, [
      { path: "src/a.ts", status: "modified" },
      { path: "src/c.ts", status: "added" },
      { path: "src/old.ts", status: "deleted" },
      { path: "new.ts", oldPath: "old.ts", status: "renamed" },
    ]);
  });

  it("counts committed and uncommitted changes relative to a thread baseCommit", async t => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-base-diff-"));
    t.after(() => fs.rmSync(root, { recursive: true, force: true }));
    const cwd = path.join(root, "app");
    fs.mkdirSync(cwd);
    const run = (...args: string[]) =>
      execFileSync("git", args, {
        cwd: root,
        windowsHide: true,
        env: {
          ...process.env,
          GIT_AUTHOR_NAME: "Test",
          GIT_AUTHOR_EMAIL: "test@example.com",
          GIT_COMMITTER_NAME: "Test",
          GIT_COMMITTER_EMAIL: "test@example.com",
        },
      });
    run("init", "-q");
    fs.writeFileSync(path.join(cwd, "a.txt"), "line1\nline2\n");
    fs.writeFileSync(path.join(root, "outside.txt"), "root\n");
    run("add", ".");
    run("commit", "-q", "-m", "initial");

    const git = new GitService();
    const baseCommit = await git.getHeadCommit(cwd);
    assert.ok(baseCommit && baseCommit.length >= 7);

    // Mid-thread commit: modify a.txt (+2/-1) and add b.txt (+3), plus outside.txt (should be excluded by --relative)
    fs.writeFileSync(path.join(cwd, "a.txt"), "line1\nchanged\nextra\n");
    fs.writeFileSync(path.join(cwd, "b.txt"), "b1\nb2\nb3\n");
    fs.writeFileSync(path.join(root, "outside.txt"), "root\nchanged\n");
    run("add", ".");
    run("commit", "-q", "-m", "mid-thread work");

    // Uncommitted staged/unstaged edit on b.txt (+1) and untracked c.txt (+2)
    fs.writeFileSync(path.join(cwd, "b.txt"), "b1\nb2\nb3\nb4\n");
    fs.writeFileSync(path.join(cwd, "c.txt"), "c1\nc2\n");

    const summary = await git.getDiffSummary(cwd, baseCommit);
    assert.equal(summary.source, "base_commit");
    assert.equal(summary.added, 8); // a.txt(+2) + b.txt(+4) + c.txt(+2)
    assert.equal(summary.removed, 1); // a.txt(-1)
    assert.deepEqual(
      summary.files.map((f) => [f.path, f.status, f.added, f.removed]).sort(),
      [
        ["a.txt", "modified", 2, 1],
        ["b.txt", "added", 4, 0],
        ["c.txt", "untracked", 2, 0],
      ],
    );

    // Committed file diff still shows against baseCommit
    const aDiff = await git.getFileDiff(cwd, "a.txt", baseCommit);
    assert.match(aDiff.diff, /\+changed/);
    assert.match(aDiff.diff, /-line2/);

    // Invalid baseCommit falls back to working-tree diff vs HEAD,
    // while resolvePersistedDiffCounts preserves the stored thread counts.
    const fallback = await git.getDiffSummary(cwd, "0000000000000000000000000000000000000000");
    assert.equal(fallback.source, "working_tree");
    assert.equal(fallback.added, 3); // b.txt(+1 unstaged) + c.txt(+2 untracked)
    assert.equal(fallback.removed, 0);
    assert.deepEqual(
      resolvePersistedDiffCounts({ diffAdded: 8, diffRemoved: 1, baseCommit }, fallback),
      { diffAdded: 8, diffRemoved: 1 },
    );
    // Missing directory / deleted worktree reports unavailable and preserves stored counts
    const missing = await git.getDiffSummary(path.join(root, "deleted-worktree"), baseCommit);
    assert.equal(missing.source, "unavailable");
    assert.deepEqual(
      resolvePersistedDiffCounts({ diffAdded: 8, diffRemoved: 1, baseCommit }, missing),
      { diffAdded: 8, diffRemoved: 1 },
    );
    assert.deepEqual(
      resolvePersistedDiffCounts({ diffAdded: 8, diffRemoved: 1, baseCommit: null }, missing),
      { diffAdded: 8, diffRemoved: 1 },
    );
    // Valid base_commit diff updates stored counts normally
    assert.deepEqual(
      resolvePersistedDiffCounts({ diffAdded: 0, diffRemoved: 0, baseCommit }, summary),
      { diffAdded: 8, diffRemoved: 1 },
    );
  });

  it("creates word-slug worktrees with env/node_modules hydration and cleans up safely", async t => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-wt-test-"));
    const worktreesDir = path.join(root, "worktrees");
    const repoDir = path.join(root, "repo");
    t.after(() => fs.rmSync(root, { recursive: true, force: true }));
    fs.mkdirSync(repoDir);

    const run = (cwd: string, ...args: string[]) =>
      execFileSync("git", args, {
        cwd,
        windowsHide: true,
        env: {
          ...process.env,
          GIT_AUTHOR_NAME: "Test",
          GIT_AUTHOR_EMAIL: "test@example.com",
          GIT_COMMITTER_NAME: "Test",
          GIT_COMMITTER_EMAIL: "test@example.com",
        },
      });

    run(repoDir, "init", "-q");
    fs.writeFileSync(path.join(repoDir, ".gitignore"), "node_modules/\n.env\n.worktreeinclude\ncustom-cache/\nlocal.cfg\n");
    fs.writeFileSync(path.join(repoDir, "index.ts"), "export const x = 1;\n");
    run(repoDir, "add", ".");
    run(repoDir, "commit", "-q", "-m", "init");

    // Host-only files & dirs to hydrate into worktrees
    fs.mkdirSync(path.join(repoDir, "node_modules", "pkg"), { recursive: true });
    fs.writeFileSync(path.join(repoDir, "node_modules", "pkg", "index.js"), "module.exports = 1;\n");
    fs.writeFileSync(path.join(repoDir, ".env"), "API_KEY=secret\n");
    fs.mkdirSync(path.join(repoDir, "custom-cache"), { recursive: true });
    fs.writeFileSync(path.join(repoDir, "custom-cache", "data.txt"), "cached\n");
    fs.writeFileSync(path.join(repoDir, "local.cfg"), "mode=dev\n");
    fs.writeFileSync(path.join(repoDir, ".worktreeinclude"), "# extra items\ncustom-cache/\nlocal.cfg\n../escape\n");

    assert.match(generateWorktreeSlug(), /^[a-z]+-[a-z]+$/);

    const git = new GitService();
    const wt = await git.createWorktree(repoDir, worktreesDir, "thr_fallback");
    assert.match(wt.branch, /^tavcode\/[a-z]+-[a-z]+$/);
    assert.equal(path.basename(wt.worktreePath), wt.branch.slice("tavcode/".length));

    // Hydrated files and junctions
    assert.equal(fs.readFileSync(path.join(wt.worktreePath, ".env"), "utf8"), "API_KEY=secret\n");
    assert.equal(fs.readFileSync(path.join(wt.worktreePath, "local.cfg"), "utf8"), "mode=dev\n");
    assert.equal(fs.lstatSync(path.join(wt.worktreePath, "node_modules")).isSymbolicLink(), true);
    assert.equal(fs.readFileSync(path.join(wt.worktreePath, "node_modules", "pkg", "index.js"), "utf8"), "module.exports = 1;\n");
    assert.equal(fs.lstatSync(path.join(wt.worktreePath, "custom-cache")).isSymbolicLink(), true);

    // Dirty worktree is NOT removed
    fs.writeFileSync(path.join(wt.worktreePath, "dirty.txt"), "unsaved\n");
    const dirtyRes = await git.cleanupWorktree(repoDir, wt.worktreePath, wt.branch);
    assert.equal(dirtyRes.worktreeRemoved, false);
    assert.equal(dirtyRes.skippedReason, "dirty");
    fs.unlinkSync(path.join(wt.worktreePath, "dirty.txt"));

    // Unmerged commit is NOT removed
    fs.writeFileSync(path.join(wt.worktreePath, "index.ts"), "export const x = 2;\n");
    run(wt.worktreePath, "add", "index.ts");
    run(wt.worktreePath, "commit", "-q", "-m", "worktree change");
    const unmergedRes = await git.cleanupWorktree(repoDir, wt.worktreePath, wt.branch);
    assert.equal(unmergedRes.worktreeRemoved, false);
    assert.equal(unmergedRes.skippedReason, "unmerged");

    // Once merged into HEAD, cleanup removes worktree + branch without touching repoDir/node_modules
    run(repoDir, "merge", "-q", wt.branch);
    const cleaned = await git.cleanupWorktree(repoDir, wt.worktreePath, wt.branch);
    assert.equal(cleaned.worktreeRemoved, true);
    assert.equal(cleaned.branchDeleted, true);
    assert.equal(fs.existsSync(wt.worktreePath), false);
    assert.equal(fs.readFileSync(path.join(repoDir, "node_modules", "pkg", "index.js"), "utf8"), "module.exports = 1;\n");
    assert.equal(fs.readFileSync(path.join(repoDir, "custom-cache", "data.txt"), "utf8"), "cached\n");
  });

  it("parses agy usage JSON buckets into session and weekly windows", () => {
    const windows = parseAgyUsageJson(
      JSON.stringify({
        groups: [
          {
            name: "Gemini",
            buckets: [
              { id: "g_5h", label: "5h window", usedPercent: 22.5, resetsAt: "2026-12-27T12:00:00Z" },
              { id: "g_week", label: "Weekly quota", remainingFraction: 0.4 },
            ],
          },
        ],
      }),
    );
    assert.equal(windows.length, 2);
    assert.equal(windows[0].kind, "session");
    assert.equal(windows[0].usedPercent, 22.5);
    assert.equal(windows[1].kind, "weekly");
    assert.equal(windows[1].usedPercent, 60);
  });
});
