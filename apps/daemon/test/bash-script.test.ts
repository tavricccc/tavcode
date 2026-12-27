import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import bashScript from "../src/bashScript.cjs";

test("Bash guard budgets for UTF-8, escaping and literal backslash pairs", () => {
  assert.equal(bashScript.needsFile("a".repeat(6000)), false);
  assert.equal(bashScript.needsFile("測".repeat(2001)), true);
  assert.equal(bashScript.needsFile("'".repeat(1201)), true);
  assert.equal(bashScript.needsFile("echo \\\\"), true);
  assert.equal(bashScript.needsFile("echo hello"), false);
});

test("Claude hook preserves the script, working shell and approval flow", t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "tav bash's "));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const bash = process.platform === "win32"
    ? path.join(process.env.ProgramFiles!, "Git/bin/bash.exe") : "bash";
  const { PreToolUse } = bashScript.claudeSessionMeta().claudeCode.options.settings.hooks;
  const run = (command: string) => execFileSync(bash, ["-c", PreToolUse[0].hooks[0].command], {
    input: JSON.stringify({ tool_input: { command, timeout: 3000 } }),
    env: { ...process.env, TMP: root, TEMP: root, TMPDIR: root }, encoding: "utf8",
  });
  assert.equal(run("echo short"), "");
  for (const command of ["v='a\\\\b'", "#" + "測".repeat(5000) + "\nv='tail'"]) {
    const output = JSON.parse(run(command)).hookSpecificOutput;
    assert.equal(output.permissionDecision, undefined);
    assert.equal(output.updatedInput.timeout, 3000);
    const result = execFileSync(bash, ["-c", output.updatedInput.command + " && printf %s \"$v\""], { encoding: "utf8" });
    assert.equal(result, command.includes("tail") ? "tail" : "a\\\\b");
  }
});
