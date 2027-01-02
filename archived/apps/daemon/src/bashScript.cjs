// Also runs standalone as Claude's Bash PreToolUse hook.
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { randomUUID } = require("node:crypto");

function needsFile(command) {
  // MSYS quoting expands these characters before bash -c receives its input.
  const escapes = command.match(/['"\\]/g)?.length ?? 0;
  return command.includes("\\\\") || Buffer.byteLength(command) + escapes * 4 > 6000;
}

function quote(value) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

function prepareBash(command, root = os.tmpdir()) {
  if (typeof command !== "string" || !command.trim() || command.includes("\0")) {
    throw new Error("Expected a non-empty Bash script without NUL characters");
  }
  const dir = path.join(root, "tavcode-bash");
  fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
  const cutoff = Date.now() - 86400000;
  for (const name of fs.readdirSync(dir)) {
    if (!/^cmd-[a-f0-9-]{36}\.sh$/.test(name)) continue;
    const old = path.join(dir, name);
    const stat = fs.lstatSync(old, { throwIfNoEntry: false });
    if (stat?.isFile() && stat.mtimeMs < cutoff) fs.rmSync(old, { force: true });
  }
  const file = path.join(dir, "cmd-" + randomUUID() + ".sh");
  fs.writeFileSync(file, command.replaceAll("\r\n", "\n") + "\n", { flag: "wx", mode: 0o600 });
  return { file, command: "source " + quote(file.split(path.sep).join("/")) };
}

function claudeSessionMeta() {
  const hook = path.join(__dirname, "bashScript.cjs").replaceAll("\\", "/");
  const node = process.execPath.replaceAll("\\", "/");
  const command = quote(node) + " " + quote(hook);
  const PreToolUse = [{ matcher: "^Bash$", hooks: [{ type: "command", command, timeout: 10 }] }];
  return { claudeCode: { options: { settings: { hooks: { PreToolUse } } } } };
}

module.exports = { needsFile, prepareBash, claudeSessionMeta };

if (require.main === module) {
  const emit = fields => console.log(JSON.stringify({
    hookSpecificOutput: { hookEventName: "PreToolUse", ...fields },
  }));
  try {
    const { tool_input: input } = JSON.parse(fs.readFileSync(0, "utf8"));
    if (needsFile(input.command)) {
      const { command } = prepareBash(input.command);
      emit({ updatedInput: { ...input, command } });
    }
  } catch (error) {
    emit({ permissionDecision: "deny", permissionDecisionReason: String(error) });
  }
}
