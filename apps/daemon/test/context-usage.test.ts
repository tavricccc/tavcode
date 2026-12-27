import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { extractContextUsage } from "../src/acp/contextUsage.js";
import { DaemonStore } from "../src/db/store.js";

describe("Context window usage extraction & persistence", () => {
  it("uses only reported context values, including zero", () => {
    const usage = { inputTokens: 223662, cachedReadTokens: 190000, totalTokens: 224856, maxTokens: 8192 };
    assert.equal(extractContextUsage({ usage }), null);
    assert.equal(extractContextUsage({ usage: { input_tokens: 4000, cache_read_input_tokens: 16000 } }), null);
    assert.deepEqual(extractContextUsage({ usage, context: { used: 29757, size: 258400 } }),
      { used: 29757, max: 258400 });
    assert.deepEqual(extractContextUsage({ sessionUpdate: "usage_update", used: 0, size: 200000 }),
      { used: 0, max: 200000 });
    assert.deepEqual(extractContextUsage({ usage, _meta: { contextWindow: 1000000 } }),
      { used: undefined, max: 1000000 });
  });

  it("persists contextUsed, contextMax, and autoCompactIdleMinutes across store restarts", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-ctx-test-"));
    const dbPath = path.join(dir, "tavcode.db");
    try {
      const store1 = new DaemonStore(dbPath);
      assert.equal(store1.getAppSettings().autoCompactIdleMinutes, 45);
      store1.updateAppSettings({ autoCompactIdleMinutes: 30 });

      const thread = store1.createThread({
        environmentId: store1.getEnvironmentId(),
        environmentName: "test-host",
        title: "Context persistence test",
        cwd: dir,
        providerInstanceId: "inst_claude_shared",
        providerInstanceName: "claude",
        providerDriver: "claude",
        providerBadge: "CL",
        model: "claude-opus-4-6",
        thinkingLevel: "medium",
        runtimeMode: "full-access",
      });
      assert.equal(thread.contextUsed, -1);
      assert.equal(thread.contextMax, 0);
      store1.updateThread(thread.id, { contextUsed: 64120, contextMax: 1000000 });
      store1.close();

      // Reopen fresh store (simulating tavcode daemon restart)
      const store2 = new DaemonStore(dbPath);
      assert.equal(store2.getAppSettings().autoCompactIdleMinutes, 30);
      const reloaded = store2.getThread(thread.id);
      assert.ok(reloaded);
      assert.equal(reloaded.contextUsed, 64120);
      assert.equal(reloaded.contextMax, 1000000);
      store2.close();
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
