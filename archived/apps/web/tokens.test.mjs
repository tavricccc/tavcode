import assert from "node:assert/strict";
import test from "node:test";
import { cacheHitLabel, costLabel, dayLabel, formatTokens, formatUsd, summarizeTokens, tokenTotal } from "./src/lib/tokens.ts";

const row = (day, driver, source, account, model, n) => ({
  day, driver, source, account, model, input: n, output: n, cacheRead: n * 2, cacheWrite: 0, cost: model === "gpt" ? null : n,
});
const report = (id, rows) => ({ environmentId: id, environmentName: id, today: "2026-12-30", rows });
const reports = [
  report("pc", [
    row("2026-12-30", "claude", "a", "工作", "opus", 10),
    row("2026-12-24", "claude", "b", "私人", "opus", 5),
    row("2026-12-23", "codex", "c", "Codex", "gpt", 100),
  ]),
  report("laptop", [row("2026-12-30", "claude", "a", "工作", "opus", 1)]),
];

const summarize = (query) => summarizeTokens(reports,
  { device: "all", driver: "all", range: 30, group: "model", metric: "tokens", focus: {}, picked: null, ...query });

test("token ranges and filters cut the same report", () => {
  const week = summarize({ range: 7 });
  assert.deepEqual(week.all, { input: 16, output: 16, cacheRead: 32, cacheWrite: 0, cost: 16, unpriced: 0 });
  assert.deepEqual([week.bars.length, week.bars[0].key, tokenTotal(week.bars[0].sums), week.activeDays], [7, "2026-12-24", 20, 2]);
  // One model adds up over devices; the same folder path on two devices is two accounts.
  assert.equal(week.ranks.length, 1);
  assert.deepEqual(summarize({ range: 7, group: "account" }).ranks.map((a) => a.device), ["pc", "pc", "laptop"]);
  assert.deepEqual(summarize({ group: "device" }).ranks.map((d) => d.name), ["pc", "laptop"]);
  assert.equal(tokenTotal(summarize({ range: 1 }).all), 44);
  assert.equal(tokenTotal(summarize({ device: "pc", driver: "codex" }).all), 400);
  const month = summarize({ device: "pc" });
  assert.deepEqual([month.ranks[0].name, costLabel(month.ranks[0].sums)], ["gpt", "—"]);
  assert.deepEqual([month.all.cost, month.all.unpriced], [15, 400]);
  assert.equal(summarize({ device: "pc", metric: "cost" }).ranks[0].name, "opus");
  assert.deepEqual(summarize({ device: "none" }).bars, []);
});

test("a picked bar and picked names narrow the numbers but keep the ways out", () => {
  const day = summarize({ picked: "2026-12-23" });
  assert.deepEqual([tokenTotal(day.all), day.ranks.map((r) => r.name)], [400, ["gpt"]]);
  assert.equal(day.bars.filter((bar) => tokenTotal(bar.sums) > 0).length, 3);
  const { key, name } = summarize({}).ranks.find((r) => r.name === "opus");
  const focus = { model: { key, name } };
  assert.deepEqual([tokenTotal(summarize({ focus }).all), summarize({ focus }).ranks.length], [64, 2]);
  assert.deepEqual(summarize({ focus, group: "driver" }).ranks.map((r) => r.name), ["Claude"]);
  // The colour belongs to the name, whatever is filtered.
  assert.deepEqual([summarize({}).ranks, summarize({ range: 7 }).ranks].map((r) => r.find((x) => x.name === "opus").color), [1, 1]);
});

test("all time is grouped into weeks, then months", () => {
  const since = (day) => summarizeTokens([report("pc", [row(day, "claude", "a", "工作", "opus", 1), row("2026-12-30", "claude", "a", "工作", "opus", 1)])],
    { device: "all", driver: "all", range: 0, group: "model", metric: "tokens", focus: {}, picked: null }).bars;
  assert.deepEqual([since("2026-12-01").length, since("2026-12-01")[0].key], [30, "2026-12-01"]);
  assert.deepEqual([since("2026-07-01")[0].title, since("2026-07-01").at(-1).key], ["6/29–7/5", "2026-12-28"]);
  assert.deepEqual([since("2024-03-05").length, since("2024-03-05")[0].title], [34, "2024/03"]);
});

test("token counts and dollars match the native app", () => {
  assert.deepEqual([9_999, 12_345, 123_456, 99_994_999, 99_995_000, 2_091_808_432].map(formatTokens),
    ["9999", "1.23 萬", "12.3 萬", "9999 萬", "1.00 億", "20.9 億"]);
  assert.deepEqual([0, 0.004, 1.5, 99.999, 1234.4, 1_234_567].map(formatUsd),
    ["$0.00", "< $0.01", "$1.50", "$100", "$1,234", "$1,234,567"]);
  assert.equal(dayLabel("2026-01-05"), "1/5");
  assert.deepEqual([[10, 960, 30], [0, 0, 0]].map(([input, cacheRead, cacheWrite]) => cacheHitLabel({ input, cacheRead, cacheWrite })),
    ["96.0%", "—"]);
});
