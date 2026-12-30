import assert from "node:assert/strict";
import test from "node:test";
import { costLabel, dayLabel, formatTokens, formatUsd, summarizeTokens, tokenTotal } from "./src/lib/tokens.ts";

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

test("token ranges and filters cut the same report", () => {
  const week = summarizeTokens(reports, "all", "all", 7);
  assert.deepEqual(week.all, { input: 16, output: 16, cacheRead: 32, cacheWrite: 0, cost: 16, unpriced: 0 });
  assert.deepEqual([week.days.length, week.days[0].day, tokenTotal(week.days[0].sums)], [7, "2026-12-24", 20]);
  // One model adds up over devices; the same folder path on two devices is two accounts.
  assert.equal(week.models.length, 1);
  assert.deepEqual(week.accounts.map((a) => a.device), ["pc", "pc", "laptop"]);
  assert.equal(tokenTotal(summarizeTokens(reports, "all", "all", 1).all), 44);
  assert.equal(tokenTotal(summarizeTokens(reports, "pc", "codex", 30).all), 400);
  const month = summarizeTokens(reports, "pc", "all", 30);
  assert.deepEqual([month.models[0].name, costLabel(month.models[0].sums)], ["gpt", "—"]);
  assert.deepEqual([month.all.cost, month.all.unpriced], [15, 400]);
  assert.deepEqual(summarizeTokens([], "all", "all", 7).days, []);
});

test("token counts and dollars match the native app", () => {
  assert.deepEqual([9_999, 12_345, 123_456, 99_994_999, 99_995_000, 2_091_808_432].map(formatTokens),
    ["9999", "1.23 萬", "12.3 萬", "9999 萬", "1.00 億", "20.9 億"]);
  assert.deepEqual([0, 0.004, 1.5, 99.999, 1234.4, 1_234_567].map(formatUsd),
    ["$0.00", "< $0.01", "$1.50", "$100", "$1,234", "$1,234,567"]);
  assert.equal(dayLabel("2026-01-05"), "1/5");
});
