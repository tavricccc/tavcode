import assert from "node:assert/strict";
import test from "node:test";
import type { ProviderUsageSnapshot } from "@tavcode/shared";
import { AcpRpcError } from "../src/acp/client.js";
import {
  detectRateLimit,
  detectRateLimitFromError,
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
        { kind: "weekly", label: "Weekly", usedPercent: 97, resetsAt: "2026-12-30T00:00:00.000Z" },
      ],
      checkedAt: new Date(NOW).toISOString(),
    },
  ];

  // Next whole minute after 01:30:12 -> 01:31:00
  const fromUsage = resolveResumeAtFromUsage(exhaustedSnapshots, "inst_codex", NOW);
  assert.equal(fromUsage, "2026-12-28T01:31:00.000Z");
  assert.equal(isQuotaExhaustedInUsage(exhaustedSnapshots, "inst_codex", NOW), true);
  assert.equal(hasRecoveredQuota(exhaustedSnapshots, "inst_codex"), false);

  assert.equal(resolveResumeAtFromUsage([{ ...exhaustedSnapshots[0], available: false }], "inst_codex", NOW), null);
  assert.equal(resolveResumeAtFromUsage([{
    ...exhaustedSnapshots[0],
    windows: exhaustedSnapshots[0].windows.map(w => ({ ...w, usedPercent: 100 })),
  }], "inst_codex", NOW), "2026-12-30T00:01:00.000Z");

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

  // A quota for one model holds back only conversations that may use that model
  const opusOut: ProviderUsageSnapshot[] = [{
    ...recoveredSnapshots[0],
    windows: [{ id: "o", kind: "scoped", label: "每週 Opus", usedPercent: 100, resetsAt: "2026-12-30T00:00:00.000Z", model: "Opus" }],
  }];
  for (const model of ["claude-opus-5-6", "default", ""]) {
    assert.equal(isQuotaExhaustedInUsage(opusOut, "inst_codex", NOW, model), true);
  }
  assert.equal(isQuotaExhaustedInUsage(opusOut, "inst_codex", NOW, "claude-sonnet-5-6"), false);
  assert.equal(isQuotaExhaustedInUsage(opusOut, "inst_codex", NOW), false);

  // The provider's own verdict outranks percentages
  assert.equal(hasRecoveredQuota([{ ...recoveredSnapshots[0], reason: "usage_blocked" }], "inst_codex"), false);

  // When no usage snapshot exists for the instance, return null instead of guessing
  assert.equal(resolveResumeAt(null, [], "inst_unknown", NOW), null);

  // Healthy quota windows must NOT fabricate a reset schedule
  assert.equal(resolveResumeAtFromUsage(recoveredSnapshots, "inst_codex", NOW), null);
});

test("detectRateLimitFromError inspects structured ACP JSON-RPC error metadata and ignores protocol errors", () => {
  const structured429 = new AcpRpcError(-32000, "Upstream failure", {
    status: 429,
    retryAfter: 180,
    message: "Too many requests",
  });
  const hit = detectRateLimitFromError(structured429, "codex", NOW);
  assert.equal(hit.isLimitReached, true);
  assert.equal(hit.resumeAt, new Date(NOW + 180_000).toISOString());

  const structuredReset = new AcpRpcError(-32000, "Quota reached", {
    error: { code: "RESOURCE_EXHAUSTED", resetsAt: "2026-12-28T03:00:00Z" },
  });
  const hit2 = detectRateLimitFromError(structuredReset, "antigravity", NOW);
  assert.equal(hit2.isLimitReached, true);
  assert.equal(hit2.resumeAt, "2026-12-28T03:00:00.000Z");

  // Standard JSON-RPC protocol errors (-32601 Method Not Found, -32602 Invalid Params) must never trigger rate limits
  const invalidParams = new AcpRpcError(-32602, "Invalid params: rate_limit_exceeded field missing");
  assert.equal(detectRateLimitFromError(invalidParams, "claude", NOW).isLimitReached, false);
  assert.equal(detectRateLimitFromError(invalidParams, "claude", NOW, true).isLimitReached, false);
  assert.equal(detectRateLimitFromError(new Error("Invalid API key"), "codex", NOW, true).isLimitReached, false);

  const methodNotFound = new AcpRpcError(-32601, "Method not found");
  assert.equal(detectRateLimitFromError(methodNotFound, "claude", NOW).isLimitReached, false);
});
