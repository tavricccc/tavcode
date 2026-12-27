import assert from "node:assert/strict";
import test from "node:test";
import type { ProviderUsageSnapshot } from "@tavcode/shared";
import {
  DEFAULT_FALLBACK_RESUME_MS,
  detectRateLimit,
  parseResetTimeFromText,
  resolveResumeAt,
  resolveResumeAtFromUsage,
} from "../src/acp/limitDetect.js";

const NOW = Date.parse("2026-12-28T00:00:00.000Z");

test("detectRateLimit detects Claude, Codex, and Antigravity limit reached messages", () => {
  const claude = detectRateLimit("You've hit your 5-hour limit · resets 3pm", "claude", NOW);
  assert.equal(claude.isLimitReached, true);
  assert.ok(claude.resumeAt);

  const codex = detectRateLimit(
    "You've hit your usage limit. Try again in 1h 30m.",
    "codex",
    NOW,
  );
  assert.equal(codex.isLimitReached, true);
  assert.equal(codex.resumeAt, new Date(NOW + 90 * 60_000 + 15_000).toISOString());

  const agy = detectRateLimit(
    "RESOURCE_EXHAUSTED: model quota exhausted, resets at 2026-12-28T02:00:00Z",
    "antigravity",
    NOW,
  );
  assert.equal(agy.isLimitReached, true);
  assert.equal(agy.resumeAt, new Date(Date.parse("2026-12-28T02:00:00Z") + 15_000).toISOString());

  // Non-limit billing/auth errors should NOT trigger auto-resume
  const billing = detectRateLimit("Your credit balance is too low to access the API", "claude", NOW);
  assert.equal(billing.isLimitReached, false);

  const normal = detectRateLimit("SyntaxError: Unexpected token }", "codex", NOW);
  assert.equal(normal.isLimitReached, false);
});

test("parseResetTimeFromText handles clock and relative durations", () => {
  const rel = parseResetTimeFromText("Rate limit reached, please retry after 45 minutes", NOW);
  assert.equal(rel, new Date(NOW + 45 * 60_000 + 15_000).toISOString());

  const iso = parseResetTimeFromText("Quota resets at 2026-12-28T04:15:00Z", NOW);
  assert.equal(iso, new Date(Date.parse("2026-12-28T04:15:00Z") + 15_000).toISOString());
});

test("resolveResumeAt prefers exhausted usage window and falls back cleanly when usage is unavailable", () => {
  const snapshots: ProviderUsageSnapshot[] = [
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
        { kind: "session", label: "5h", usedPercent: 100, resetsAt: "2026-12-28T01:30:00.000Z" },
        { kind: "weekly", label: "Weekly", usedPercent: 40, resetsAt: "2026-12-30T00:00:00.000Z" },
      ],
      checkedAt: new Date(NOW).toISOString(),
    },
  ];

  const fromUsage = resolveResumeAtFromUsage(snapshots, "inst_codex", NOW);
  assert.equal(fromUsage, new Date(Date.parse("2026-12-28T01:30:00.000Z") + 15_000).toISOString());

  // When no usage snapshot exists for the instance, fallback to DEFAULT_FALLBACK_RESUME_MS
  const fallback = resolveResumeAt(null, [], "inst_unknown", NOW);
  assert.equal(fallback, new Date(NOW + DEFAULT_FALLBACK_RESUME_MS).toISOString());
});
