import { it } from "node:test";
import assert from "node:assert/strict";
import { sessionOptions, configure } from "../src/acp/options.js";
import { AcpClient } from "../src/acp/client.js";
import { parseAgyUsageJson } from "../src/usage/probes.js";
it("reads both ACP catalogs without synthesizing fallback models", () => {
  assert.deepEqual(sessionOptions({}).models, []);
  assert.equal(
    sessionOptions({
      models: { availableModels: [{ modelId: "one", name: "One" }] },
    }).models[0].label,
    "One",
  );
});
it("changes the actual session even when the thread already stores the selection", async () => {
  const options = sessionOptions({
    configOptions: [
      {
        id: "model",
        currentValue: "one",
        options: [{ value: "two", name: "Two" }],
      },
    ],
  });
  const client = new AcpClient({ command: "unused", cwd: "." });
  const calls: unknown[] = [];
  client.request = async (method, params) => {
    calls.push([method, params]);
  };
  await configure(client, "s", options, "two", "low", "approval-required");
  await configure(client, "s", options, "two", "low", "approval-required");
  assert.deepEqual(calls, [
    ["session/set_config_option", { sessionId: "s", configId: "model", value: "two" }],
  ]);
});
it("keeps agy quota groups and reset times, converting remaining to used once", () => {
  const [bucket] = parseAgyUsageJson(
    JSON.stringify({
      command: {
        data: {
          groups: [
            {
              name: "Shared",
              buckets: [
                {
                  window: "5h",
                  remaining_fraction: 0.67,
                  reset_time: "2027-01-01T00:00:00Z",
                },
              ],
            },
          ],
        },
      },
    }),
  );
  assert.equal(bucket.usedPercent, 33);
  assert.equal(bucket.kind, "session");
  assert.equal(bucket.label, "Shared 5h");
  assert.equal(bucket.resetsAt, "2027-01-01T00:00:00Z");
});

import { codexWindows } from "../src/usage/probes.js";
it("preserves Codex percent-used and handles a missing secondary window", () => {
  const [window] = codexWindows({
    primary: { usedPercent: 20, windowDurationMins: 300, resetsAt: 1700000000 },
    secondary: null,
  });
  assert.equal(window.usedPercent, 20);
  assert.equal(window.kind, "session");
  assert.equal(window.resetsAt, "2023-11-14T22:13:20.000Z");
});
