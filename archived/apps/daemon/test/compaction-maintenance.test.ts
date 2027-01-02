import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DaemonStore } from "../src/db/store.js";
import {
  buildCompactToolPayload,
  clipHeadTail,
  compareSemver,
  compactToolPayload,
  createToolCompactState,
  foldIntoToolCompactState,
} from "../src/db/compaction.js";
import { DaemonServer } from "../src/server.js";
import { cleanExpiredTempUploads, getTempUploadsDir } from "../src/util/maintenance.js";

describe("DB compaction, version migration & maintenance", () => {
  it("compares semver versions accurately", () => {
    assert.equal(compareSemver(null, "0.2.0"), -1);
    assert.equal(compareSemver("0.1.0", "0.2.0"), -1);
    assert.equal(compareSemver("0.2.0", "0.2.0"), 0);
    assert.equal(compareSemver("0.2.1", "0.2.0"), 1);
    assert.equal(compareSemver("1.0.0", "0.2.0"), 1);
  });

  it("compacts bulky tool payloads while keeping command, head+tail output, metadata, and paths", () => {
    const compacted = compactToolPayload({
      toolCallId: "tc_big",
      kind: "execute",
      title: "Run command",
      status: "completed",
      rawInput: {
        CommandLine: "npm run test -- " + "x".repeat(200),
        description: "Run test suite",
        new_string: "huge code body ".repeat(500),
      },
      terminalOutput: "START_MARKER\n" + "log line\n".repeat(500) + "END_MARKER",
      content: [
        { type: "diff", path: "src/app.ts", oldText: "a".repeat(5000), newText: "b".repeat(5000) },
        { type: "content", content: { type: "image", mimeType: "image/png", data: "A".repeat(20000) } },
      ],
      rawOutput: { image_path: "C:/tmp/out.png", huge: "z".repeat(50000) },
    });

    assert.equal(compacted.toolCallId, "tc_big");
    assert.equal(compacted.kind, "execute");
    assert.equal(compacted.status, "completed");
    assert.equal(compacted.compacted, true);
    assert.ok(String(compacted.title).length <= 205);
    assert.ok(String(compacted.command).startsWith("npm run test -- "));
    assert.ok(String(compacted.output).includes("START_MARKER"));
    assert.ok(String(compacted.output).includes("END_MARKER"));
    assert.ok(String(compacted.output).length <= 1550);
    assert.ok(!("rawOutput" in compacted));
    assert.ok(!("terminalOutput" in compacted));
    assert.ok(!("content" in compacted));
    const compactInput = compacted.rawInput as Record<string, unknown>;
    assert.equal(compactInput.description, "Run test suite");
    assert.equal("new_string" in compactInput, false);
    const locs = compacted.locations as Array<{ path: string }>;
    assert.ok(locs.some((l) => l.path === "src/app.ts"));
    assert.ok(locs.some((l) => l.path === "C:/tmp/out.png"));
    assert.ok(JSON.stringify(compacted).length < 3000);
  });

  it("preserves skill name and replaces Claude pre-exec Bash description with real console output", () => {
    // 1. Claude Skill: initial tool_call has empty input, refinement adds skill name
    const skillState = createToolCompactState({
      toolCallId: "tc_skill",
      kind: "other",
      title: "Load skill",
      status: "pending",
      rawInput: {},
    });
    foldIntoToolCompactState(skillState, {
      toolCallId: "tc_skill",
      rawInput: { skill: "tavui" },
    });
    foldIntoToolCompactState(skillState, {
      toolCallId: "tc_skill",
      status: "completed",
    });
    const skillCompact = buildCompactToolPayload(skillState);
    assert.equal(skillCompact.title, "Load skill: tavui");
    assert.deepEqual(skillCompact.rawInput, { skill: "tavui" });

    // 2. Claude Bash: refinement carries description in content, result carries ```console output
    const bashState = createToolCompactState({
      toolCallId: "tc_bash",
      kind: "execute",
      title: "Terminal",
      status: "pending",
      rawInput: {},
      content: [],
    });
    foldIntoToolCompactState(bashState, {
      toolCallId: "tc_bash",
      title: "git status",
      kind: "execute",
      rawInput: { command: "git status", description: "Check git status" },
      content: [{ type: "content", content: { type: "text", text: "Check git status" } }],
    });
    foldIntoToolCompactState(bashState, {
      toolCallId: "tc_bash",
      status: "completed",
      content: [{ type: "content", content: { type: "text", text: "```console\nOn branch main\nnothing to commit\n```" } }],
    });
    const bashCompact = buildCompactToolPayload(bashState);
    assert.equal(bashCompact.title, "git status");
    assert.equal(bashCompact.command, "git status");
    assert.equal(bashCompact.output, "On branch main\nnothing to commit");
    assert.equal((bashCompact.rawInput as Record<string, unknown>).description, "Check git status");

    // 3. Head+tail clipping keeps both beginning and end
    const clipped = clipHeadTail("FIRST_OP\n" + "mid\n".repeat(400) + "LAST_OP", 200);
    assert.ok(clipped.startsWith("FIRST_OP"));
    assert.ok(clipped.endsWith("LAST_OP"));
  });

  it("compacts only previous turns before a cutoff seq while leaving the current turn untouched", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-prev-turn-"));
    const dbPath = path.join(dir, "tavcode.db");
    const store = new DaemonStore(dbPath);
    try {
      const inst = store.getProviderInstance("claude")!;
      const thread = store.createThread({
        environmentId: store.getEnvironmentId(),
        environmentName: "local",
        title: "Two turns",
        cwd: dir,
        providerInstanceId: inst.id,
        providerInstanceName: inst.name,
        providerDriver: inst.driver,
        providerBadge: inst.badge,
        model: "claude-sonnet",
        thinkingLevel: "medium",
        runtimeMode: "auto",
      });

      // Turn 1
      store.appendEvent(thread.id, "user_message", { content: "Turn 1" });
      store.appendEvent(thread.id, "tool_call", {
        toolCallId: "tc_t1",
        kind: "execute",
        title: "echo turn1",
        rawInput: { command: "echo turn1", new_string: "B".repeat(5000) },
        terminalOutput: "turn1 output",
        status: "completed",
      });
      store.appendEvent(thread.id, "assistant_message", { content: "Done 1" });

      // Start of Turn 2: compact everything before Turn 2's events
      const turn2User = store.appendEvent(thread.id, "user_message", { content: "Turn 2" });
      store.compactThreadEventsBefore(thread.id, turn2User.seq + 1, true);

      // Turn 2 tool call persists uncompacted
      store.appendEvent(thread.id, "tool_call", {
        toolCallId: "tc_t2",
        kind: "execute",
        title: "echo turn2",
        rawInput: { command: "echo turn2", extra: "keep-full" },
        terminalOutput: "turn2 full output",
        status: "completed",
      });

      const events = store.getThreadEvents(thread.id);
      const t1 = events.find((e) => e.payload.toolCallId === "tc_t1")!;
      const t2 = events.find((e) => e.payload.toolCallId === "tc_t2")!;
      assert.equal(t1.payload.compacted, true);
      assert.equal(t1.payload.command, "echo turn1");
      assert.equal(t1.payload.output, "turn1 output");
      assert.equal(t2.payload.compacted, undefined);
      assert.equal(t2.payload.terminalOutput, "turn2 full output");
    } finally {
      store.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("migrates legacy bloated DB once on 0.2.0 upgrade and shrinks file size via VACUUM", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-compact-test-"));
    const dbPath = path.join(dir, "tavcode.db");
    const store = new DaemonStore(dbPath);
    try {
      const inst = store.getProviderInstance("claude")!;
      const thread = store.createThread({
        environmentId: store.getEnvironmentId(),
        environmentName: "local",
        title: "Bloated thread",
        cwd: dir,
        providerInstanceId: inst.id,
        providerInstanceName: inst.name,
        providerDriver: inst.driver,
        providerBadge: inst.badge,
        model: "claude-sonnet",
        thinkingLevel: "medium",
        runtimeMode: "auto",
      });

      // Legacy Base64 image attachment in user_message
      const fakeBase64 = "data:image/png;base64," + "A".repeat(120_000);
      store.appendEvent(thread.id, "user_message", {
        content: "Look at this screenshot",
        attachments: [{ name: "screen.png", mimeType: "image/png", dataUrl: fakeBase64, path: "C:/tmp/screen.png" }],
      });

      // Duplicate commands status_change
      store.appendEvent(thread.id, "status_change", { status: "commands", commands: [{ name: "compact" }] });
      store.appendEvent(thread.id, "status_change", { status: "commands", commands: [{ name: "compact" }, { name: "help" }] });

      // Fragmented thinking_delta
      store.appendEvent(thread.id, "thinking_delta", { text: "First " });
      store.appendEvent(thread.id, "thinking_delta", { text: "thought." });

      // Bulky tool_call + many tool_update rows
      store.appendEvent(thread.id, "tool_call", {
        toolCallId: "tc_1",
        kind: "execute",
        title: "Run tests",
        rawInput: { command: "npm test", extra: "E".repeat(10_000) },
      });
      for (let i = 0; i < 60; i += 1) {
        store.appendEvent(thread.id, "tool_update", {
          toolCallId: "tc_1",
          status: i === 59 ? "completed" : "in_progress",
          _meta: { terminal_output_delta: { data: `chunk ${i} ${"D".repeat(4000)}\n` } },
        });
      }

      // Fragmented assistant_delta followed by assistant_message
      store.appendEvent(thread.id, "assistant_delta", { text: "All " });
      store.appendEvent(thread.id, "assistant_delta", { text: "done!" });
      store.appendEvent(thread.id, "assistant_message", { content: "All done!", stopReason: "end_turn" });

      // Turn 2: orphaned assistant_delta (e.g. crashed turn with no assistant_message) must not lose text
      store.appendEvent(thread.id, "user_message", { content: "Second turn" });
      store.appendEvent(thread.id, "assistant_delta", { text: "Partial " });
      store.appendEvent(thread.id, "assistant_delta", { text: "reply" });

      // Also attach legacy Base64 in auto_resume_json
      store.updateThread(thread.id, {
        autoResume: {
          resumeAt: new Date(Date.now() + 60_000).toISOString(),
          reason: "limit_reached",
          providerInstanceId: inst.id,
          items: [
            {
              id: "ar_1",
              content: "retry",
              attachments: [{ name: "img.png", mimeType: "image/png", dataUrl: fakeBase64, path: "C:/tmp/img.png" }],
              createdAt: new Date().toISOString(),
            },
          ],
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
        },
      });

      const firstRun = store.runVersionMigrationIfNeeded();
      assert.equal(firstRun.ran, true);
      assert.ok(firstRun.report);
      assert.ok(firstRun.report.eventsRemoved >= 63);
      assert.ok(firstRun.report.afterDbBytes < firstRun.report.beforeDbBytes);
      assert.equal(firstRun.report.imagesStripped, 2);

      const events = store.getThreadEvents(thread.id);
      assert.equal(events.filter((e) => e.kind === "tool_update").length, 0);
      assert.equal(events.filter((e) => e.kind === "assistant_delta").length, 0);
      assert.equal(events.filter((e) => e.kind === "thinking_delta").length, 1);
      assert.equal(events.find((e) => e.kind === "thinking_delta")?.payload.text, "First thought.");
      assert.equal(events.filter((e) => e.kind === "status_change" && e.payload.status === "commands").length, 1);

      const userMsg = events.find((e) => e.kind === "user_message")!;
      const atts = userMsg.payload.attachments as Array<Record<string, unknown>>;
      assert.equal(atts.length, 1);
      assert.equal(atts[0].path, "C:/tmp/screen.png");
      assert.equal("dataUrl" in atts[0], false);

      const toolCall = events.find((e) => e.kind === "tool_call")!;
      assert.equal(toolCall.payload.compacted, true);
      assert.equal(toolCall.payload.kind, "execute");
      assert.equal(toolCall.payload.status, "completed");

      const assistantMsgs = events.filter((e) => e.kind === "assistant_message");
      assert.equal(assistantMsgs.length, 2);
      assert.equal(assistantMsgs[0].payload.content, "All done!");
      assert.equal(assistantMsgs[1].payload.content, "Partial reply");

      const refreshed = store.getThread(thread.id)!;
      assert.equal("dataUrl" in (refreshed.autoResume!.items[0].attachments![0] as Record<string, unknown>), false);

      // Second run must be a no-op because version is already 0.2.0
      const secondRun = store.runVersionMigrationIfNeeded();
      assert.equal(secondRun.ran, false);
    } finally {
      store.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("cleans only expired temp upload directories", () => {
    const baseDir = getTempUploadsDir();
    fs.mkdirSync(baseDir, { recursive: true });
    const oldDir = path.join(baseDir, `test-old-${Date.now()}`);
    const freshDir = path.join(baseDir, `test-fresh-${Date.now()}`);
    fs.mkdirSync(oldDir, { recursive: true });
    fs.mkdirSync(freshDir, { recursive: true });
    const oldFile = path.join(oldDir, "old.bin");
    const freshFile = path.join(freshDir, "fresh.bin");
    fs.writeFileSync(oldFile, Buffer.alloc(4096, 1));
    fs.writeFileSync(freshFile, Buffer.alloc(1024, 2));
    const oldTime = new Date(Date.now() - 10 * 3_600_000);
    fs.utimesSync(oldFile, oldTime, oldTime);
    fs.utimesSync(oldDir, oldTime, oldTime);

    try {
      const res = cleanExpiredTempUploads(4);
      assert.ok(res.removedCount >= 1);
      assert.ok(res.reclaimedBytes >= 4096);
      assert.equal(fs.existsSync(oldDir), false);
      assert.equal(fs.existsSync(freshDir), true);
    } finally {
      fs.rmSync(oldDir, { recursive: true, force: true });
      fs.rmSync(freshDir, { recursive: true, force: true });
    }
  });

  it("exposes maintenance stats, cleanup API, and synced settings defaults", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-maint-api-"));
    const daemon = new DaemonServer({ appDataDir: dir, port: 0, enableBackgroundTimers: false });
    const { url } = await daemon.start();
    try {
      const settingsRes = await fetch(`${url}/api/settings`);
      assert.equal(settingsRes.status, 200);
      const settings = (await settingsRes.json()) as Record<string, unknown>;
      assert.equal(settings.agentIdleShutdownMinutes, 60);
      assert.equal(settings.compactCompletedTurns, true);
      assert.equal(settings.autoCleanWorktreeDays, 7);
      assert.equal(settings.autoCleanTempUploadsHours, 72);

      // Sync autoCleanWorktreeDays <-> autoCleanMergedWorktrees
      const patchRes = await fetch(`${url}/api/settings`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ autoCleanWorktreeDays: 0, agentIdleShutdownMinutes: 30 }),
      });
      const patched = (await patchRes.json()) as Record<string, unknown>;
      assert.equal(patched.autoCleanWorktreeDays, 0);
      assert.equal(patched.autoCleanMergedWorktrees, false);
      assert.equal(patched.agentIdleShutdownMinutes, 30);

      const statsRes = await fetch(`${url}/api/maintenance/stats`);
      assert.equal(statsRes.status, 200);
      const stats = (await statsRes.json()) as Record<string, unknown>;
      assert.equal(typeof stats.dbBytes, "number");
      assert.equal(typeof stats.eventCount, "number");
      assert.equal(typeof stats.daemonMemoryMb, "number");
      assert.equal(stats.dbCompactionVersion, "0.2.0");

      const cleanRes = await fetch(`${url}/api/maintenance/cleanup`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ closeIdleAgents: true, cleanTempUploads: false }),
      });
      assert.equal(cleanRes.status, 200);
      const clean = (await cleanRes.json()) as Record<string, unknown>;
      assert.equal(typeof clean.reclaimedBytes, "number");
      assert.ok(clean.stats);
    } finally {
      await daemon.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
