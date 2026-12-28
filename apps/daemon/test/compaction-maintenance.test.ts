import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DaemonStore } from "../src/db/store.js";
import { compareSemver, compactToolPayload } from "../src/db/compaction.js";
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

  it("compacts bulky tool payloads down to tool kind, short title/output, and file/image paths", () => {
    const compacted = compactToolPayload({
      toolCallId: "tc_big",
      kind: "execute",
      title: "Run command",
      status: "completed",
      rawInput: {
        CommandLine: "npm run test -- " + "x".repeat(200),
      },
      terminalOutput: "PASS all tests\n" + "log line ".repeat(500),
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
    assert.ok(String(compacted.title).length <= 85);
    assert.ok(String(compacted.output).length <= 125);
    assert.ok(!("rawInput" in compacted));
    assert.ok(!("rawOutput" in compacted));
    assert.ok(!("terminalOutput" in compacted));
    assert.ok(!("content" in compacted));
    const locs = compacted.locations as Array<{ path: string }>;
    assert.ok(locs.some((l) => l.path === "src/app.ts"));
    assert.ok(locs.some((l) => l.path === "C:/tmp/out.png"));
    assert.ok(JSON.stringify(compacted).length < 400);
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
