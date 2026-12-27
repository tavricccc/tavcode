import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { extractContextUsage } from "../src/acp/contextUsage.js";
import { DaemonStore } from "../src/db/store.js";

describe("Context window usage extraction & persistence", () => {
  it("ignores turn totals after a context snapshot but accepts explicit window updates", () => {
    const usage = { inputTokens: 223662, totalTokens: 224856 };
    const options = { allowEstimate: false };
    assert.equal(extractContextUsage({ usage }, options), null);
    assert.deepEqual(extractContextUsage({ usage, context: { used: 29757, size: 258400 } }, options),
      { used: 29757, max: 258400 });
    assert.equal(extractContextUsage({ usage })?.used, 223662);
  });

  it("extracts official ACP usage_update and PromptResponse.usage shapes", () => {
    assert.deepEqual(extractContextUsage({ sessionUpdate: "usage_update", used: 42350, size: 200000 }), {
      used: 42350,
      max: 200000,
    });

    assert.deepEqual(
      extractContextUsage({
        stopReason: "end_turn",
        usage: {
          inputTokens: 12000,
          cachedReadTokens: 35000,
          cachedWriteTokens: 3000,
          outputTokens: 800,
        },
        _meta: { contextWindow: 1000000 },
      }),
      { used: 50000, max: 1000000 },
    );

    assert.deepEqual(
      extractContextUsage({
        usage: {
          input_tokens: 4000,
          cache_read_input_tokens: 16000,
          cache_creation_input_tokens: 2000,
          context_window: 200000,
        },
      }),
      { used: 22000, max: 200000 },
    );

    assert.equal(extractContextUsage({ stopReason: "end_turn" }), null);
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
