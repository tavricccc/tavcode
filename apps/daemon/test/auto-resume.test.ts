import assert from "node:assert/strict";
import test from "node:test";
import type { ProviderUsageSnapshot } from "@tavcode/shared";
import {
  detectAssistantTextRateLimit,
  detectRateLimit,
  hasRecoveredQuota,
  isQuotaExhaustedInUsage,
  parseResetTimeFromText,
  resolveResumeAt,
  resolveResumeAtFromUsage,
  roundToNextMinute,
} from "../src/acp/limitDetect.js";

const NOW = Date.parse("2026-12-28T00:00:00.000Z");

test("roundToNextMinute schedules on the next whole minute boundary", () => {
  assert.equal(roundToNextMinute(Date.parse("2026-12-28T01:16:00.000Z")), "2026-12-28T01:17:00.000Z");
  assert.equal(roundToNextMinute(Date.parse("2026-12-28T01:16:23.456Z")), "2026-12-28T01:17:00.000Z");
  assert.equal(roundToNextMinute(Date.parse("2026-12-28T01:16:59.999Z")), "2026-12-28T01:17:00.000Z");
});

test("detectRateLimit detects Claude, Codex, and Antigravity limit reached messages", () => {
  const claude = detectRateLimit("You've hit your 5-hour limit · resets 3pm", "claude", NOW);
  assert.equal(claude.isLimitReached, true);
  assert.ok(claude.resumeAt);

  const codex = detectRateLimit("You've hit your usage limit. Try again in 1h 30m.", "codex", NOW);
  assert.equal(codex.isLimitReached, true);
  assert.equal(codex.resumeAt, new Date(NOW + 90 * 60_000).toISOString());

  const agy = detectRateLimit(
    "RESOURCE_EXHAUSTED: model quota exhausted, resets at 2026-12-28T02:00:00Z",
    "antigravity",
    NOW,
  );
  assert.equal(agy.isLimitReached, true);
  assert.equal(agy.resumeAt, "2026-12-28T02:00:00.000Z");

  // Non-limit billing/auth errors should NOT trigger auto-resume
  const billing = detectRateLimit("Your credit balance is too low to access the API", "claude", NOW);
  assert.equal(billing.isLimitReached, false);

  const normal = detectRateLimit("SyntaxError: Unexpected token }", "codex", NOW);
  assert.equal(normal.isLimitReached, false);
});

test("parseResetTimeFromText handles clock and relative durations", () => {
  const rel = parseResetTimeFromText("Rate limit reached, please retry after 45 minutes", NOW);
  assert.equal(rel, new Date(NOW + 45 * 60_000).toISOString());

  const iso = parseResetTimeFromText("Quota resets at 2026-12-28T04:15:00Z", NOW);
  assert.equal(iso, "2026-12-28T04:15:00.000Z");
});

test("resolveResumeAt aligns to next minute, detects recovered quota, and returns null without usage", () => {
  const exhaustedSnapshots: ProviderUsageSnapshot[] = [
    {
      providerInstanceId: "inst_codex",
      environmentId: "env_1",
      environmentName: "PC",
      providerInstanceName: "codex",
      driver: "codex",
      displayName: "Codex",
      badge: "CX",
      available: true,
      windows: [
        { kind: "session", label: "5h", usedPercent: 100, resetsAt: "2026-12-28T01:30:12.000Z" },
        { kind: "weekly", label: "Weekly", usedPercent: 40, resetsAt: "2026-12-30T00:00:00.000Z" },
      ],
      checkedAt: new Date(NOW).toISOString(),
    },
  ];

  // Next whole minute after 01:30:12 -> 01:31:00
  const fromUsage = resolveResumeAtFromUsage(exhaustedSnapshots, "inst_codex", NOW);
  assert.equal(fromUsage, "2026-12-28T01:31:00.000Z");
  assert.equal(isQuotaExhaustedInUsage(exhaustedSnapshots, "inst_codex", NOW), true);
  assert.equal(hasRecoveredQuota(exhaustedSnapshots, "inst_codex"), false);

  // Parsed reset time also rounds to next minute once
  assert.equal(
    resolveResumeAt("2026-12-28T02:00:00.000Z", [], "inst_codex", NOW),
    "2026-12-28T02:01:00.000Z",
  );

  // When usage suddenly recovers before resetAt, hasRecoveredQuota returns true
  const recoveredSnapshots: ProviderUsageSnapshot[] = [
    {
      ...exhaustedSnapshots[0],
      windows: [
        { kind: "session", label: "5h", usedPercent: 0, resetsAt: "2026-12-28T06:30:00.000Z" },
        { kind: "weekly", label: "Weekly", usedPercent: 40, resetsAt: "2026-12-30T00:00:00.000Z" },
      ],
    },
  ];
  assert.equal(hasRecoveredQuota(recoveredSnapshots, "inst_codex"), true);

  // When no usage snapshot exists for the instance, return null instead of guessing
  assert.equal(resolveResumeAt(null, [], "inst_unknown", NOW), null);

  // Healthy quota windows (< 95%) must NOT fabricate a reset schedule
  assert.equal(resolveResumeAtFromUsage(recoveredSnapshots, "inst_codex", NOW), null);
});

test("detectAssistantTextRateLimit ignores normal replies mentioning quota/limit keywords", () => {
  const healthySnapshots: ProviderUsageSnapshot[] = [
    {
      providerInstanceId: "inst_agy",
      environmentId: "env_1",
      environmentName: "PC",
      providerInstanceName: "agy",
      driver: "antigravity",
      displayName: "Antigravity",
      badge: "AG",
      available: true,
      windows: [{ kind: "session", label: "5h", usedPercent: 20, resetsAt: "2026-12-28T03:00:00.000Z" }],
      checkedAt: new Date(NOW).toISOString(),
    },
  ];

  // Normal Chinese/English reply discussing rate limits must not trigger
  const normalReply = "統一自動送出卡片介面：無論是做到一半達上限，或額度已耗盡準備手動送出，都使用同一張卡片。";
  assert.equal(
    detectAssistantTextRateLimit(normalReply, "antigravity", healthySnapshots, "inst_agy", NOW).isLimitReached,
    false,
  );

  // Short reply mentioning RESOURCE_EXHAUSTED with healthy quota and no reset time must not trigger
  assert.equal(
    detectAssistantTextRateLimit("已修復 RESOURCE_EXHAUSTED 判斷問題。", "antigravity", healthySnapshots, "inst_agy", NOW).isLimitReached,
    false,
  );

  // Genuine short CLI rate-limit notice with reset time still triggers
  const realClaude = detectAssistantTextRateLimit(
    "You've hit your 5-hour limit · resets 3pm",
    "claude",
    healthySnapshots,
    "inst_agy",
    NOW,
  );
  assert.equal(realClaude.isLimitReached, true);
  assert.ok(realClaude.resumeAt);
});
