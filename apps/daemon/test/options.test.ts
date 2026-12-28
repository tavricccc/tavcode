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

import { codexWindows, parseClaudeUsageJson } from "../src/usage/probes.js";
it("preserves Codex percent-used and handles a missing secondary window", () => {
  const [window] = codexWindows({
    primary: { usedPercent: 20, windowDurationMins: 300, resetsAt: 1700000000 },
    secondary: null,
  });
  assert.equal(window.usedPercent, 20);
  assert.equal(window.kind, "session");
  assert.equal(window.resetsAt, "2023-11-14T22:13:20.000Z");
});

it("parses Claude OAuth usage windows and supports max effort level", () => {
  const windows = parseClaudeUsageJson({
    five_hour: { utilization: 19, utilization_precise: 18.7, resets_at: "2026-12-27T09:30:00+00:00" },
    seven_day: { utilization: 47, utilization_precise: 46.5, resets_at: "2027-01-01T07:00:00+00:00" },
    seven_day_opus: null,
  });
  assert.equal(windows.length, 2);
  assert.equal(windows[0].usedPercent, 18.7);
  assert.equal(windows[0].kind, "session");
  assert.equal(windows[1].usedPercent, 46.5);
  assert.equal(windows[1].kind, "weekly");

  const opts = sessionOptions({
    configOptions: [
      { id: "model", category: "model", currentValue: "opus", options: [{ value: "opus", name: "Opus 5.6" }] },
      {
        id: "effort",
        category: "thought_level",
        currentValue: "default",
        options: [
          { value: "default", name: "Default" },
          { value: "low", name: "Low" },
          { value: "medium", name: "Medium" },
          { value: "high", name: "High" },
          { value: "xhigh", name: "Xhigh" },
          { value: "max", name: "Max" },
        ],
      },
    ],
  });
  assert.deepEqual(opts.models[0].thinkingLevels, ["low", "medium", "high", "xhigh", "max"]);
});

it("ignores malformed ACP choices without dropping valid siblings", () => {
  const raw = JSON.parse('{"configOptions":[{"id":"model","options":[false,"bad",null,{"options":{}},{"value":"two","name":"Two"}]}]}');
  assert.deepEqual(sessionOptions(raw).models.map(m => m.id), ["two"]);
  assert.deepEqual(sessionOptions(JSON.parse('{"models":{"availableModels":{}}}')).models, []);
});

it("flattens grouped ACP catalogs and uses the returned mode and effort options", async () => {
  const options = sessionOptions({
    configOptions: [
      { id: "models", category: "model", currentValue: "two", options: [
        { group: "provider", name: "Provider", options: [{ value: "two", name: "Two" }] },
      ] },
      { id: "access", category: "mode", currentValue: "default", options: [
        { value: "default", name: "Default" }, { value: "workspace-write", name: "Edit" },
      ] },
      { id: "effort", currentValue: "low", options: [{ value: "high", name: "High" }] },
    ],
  });
  assert.deepEqual(options.models.map(m => m.id), ["two"]);
  const calls: unknown[] = [];
  const client = new AcpClient({ command: "unused", cwd: "." });
  client.request = async (method, params) => { calls.push([method, params.configId, params.value]); };
  for (let i = 0; i < 2; i++) await configure(client, "s", options, "two", "high", "auto-accept-edits");
  assert.deepEqual(calls, [
    ["session/set_config_option", "effort", "high"],
    ["session/set_config_option", "access", "workspace-write"],
  ]);
});

it("does not call legacy session/set_model when agent advertises no model catalog", async () => {
  const options = sessionOptions({});
  const calls: unknown[] = [];
  const client = new AcpClient({ command: "unused", cwd: "." });
  client.request = async (method, params) => { calls.push([method, params]); };
  await configure(client, "s", options, "some-model", "high", "auto");
  assert.deepEqual(calls, []);
});
