import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { repository, pullIfClean, serializeStart } from "../src/git/project.js";

test("repository identity includes host but excludes transport and credentials", () => {
  const repo = repository("git@github.com:tav/123.git");
  assert.deepEqual(repo, { name: "tav/123", repoKey: "github.com/tav/123" });
  assert.deepEqual(repo, repository("https://github.com/tav/123"));
  assert.notDeepEqual(repo, repository("https://other.example/tav/123"));
  assert.equal(repository("../123"), undefined);
});

test("only clean checkouts fast-forward, with starts serialized per checkout", async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "tav-pull-"));
  const clone = path.join(root, "clone");
  const git = (cwd: string, ...args: string[]) => execFileSync("git", [
    "-c", "user.name=Test", "-c", "user.email=test@example.org", "-c", "commit.gpgsign=false", ...args,
  ], { cwd, encoding: "utf8", windowsHide: true });
  try {
    git(root, "init", "-q");
    git(root, "commit", "-qm", "base", "--allow-empty");
    git(root, "clone", "-q", ".", "clone");
    git(root, "commit", "-qm", "next", "--allow-empty");
    const dirty = path.join(clone, "local");
    fs.writeFileSync(dirty, "keep");
    assert.match(await pullIfClean(clone) ?? "", /未提交/);
    assert.notEqual(git(root, "rev-parse", "HEAD"), git(clone, "rev-parse", "HEAD"));
    fs.unlinkSync(dirty);
    const results = await Promise.all([1, 2].map(() => serializeStart(clone, async () => {
      await pullIfClean(clone);
      return git(clone, "rev-parse", "HEAD");
    })));
    assert.deepEqual(results, Array(2).fill(git(root, "rev-parse", "HEAD")));
    git(root, "commit", "-qm", "upstream", "--allow-empty");
    git(clone, "commit", "-qm", "local", "--allow-empty");
    await assert.rejects(pullIfClean(clone), /Auto Pull/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
