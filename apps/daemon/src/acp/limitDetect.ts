import type { DriverKind, ProviderUsageSnapshot } from "@tavcode/shared";

export interface RateLimitDetection {
  isLimitReached: boolean;
  resumeAt: string | null;
  detail: string;
}

const EXCLUDE_PATTERNS = [
  /credit balance is too low/i,
  /invalid api key/i,
  /authentication failed/i,
  /unauthorized/i,
  /billing/i,
];

const LIMIT_PATTERNS = [
  /\brate[\s_-]?limit(?:ed|s|_exceeded)?\b/i,
  /\busage[\s_-]?limit\b/i,
  /\bhit your (?:usage |session |weekly |5-hour )?limit\b/i,
  /\bquota[\s_-]?(?:exceeded|exhausted|reached|limit)\b/i,
  /\bRESOURCE_EXHAUSTED\b/,
  /\blimit[\s_-]?reached\b/i,
  /\btoo many requests\b/i,
  /\bHTTP\s*429\b|\bstatus(?:\s*code)?[:\s]+429\b|\b429\b.*\b(limit|quota|requests|exhausted)\b/i,
  /\bcapacity[\s_-]?exhausted\b/i,
  /\boverloaded(?:_error)?\b/i,
  /\btry again (?:in|at|after)\b/i,
  /\bresets? (?:at|in) \d/i,
  /已達(?:使用|額度|速率)?上限/,
  /額度已(?:耗盡|用完)/,
];

const ASSISTANT_TEXT_LIMIT_PATTERNS = [
  /\byou['’]?ve hit your (?:usage |session |weekly |5-hour )?limit\b/i,
  /\bRESOURCE_EXHAUSTED\b/,
  /\brate[\s_-]?limit(?:_error|_exceeded|\s+reached|\s+exceeded)\b/i,
  /\busage[\s_-]?limit\s+(?:reached|exceeded)\b/i,
  /\bquota[\s_-]?(?:exceeded|exhausted)\b/i,
  /\bHTTP\s*429\b|\bstatus(?:\s*code)?[:\s]+429\b|\btoo many requests\b/i,
];

/** Always schedule at the start of the next minute after reset (e.g. 01:16:00 or 01:16:23 -> 01:17:00). */
export function roundToNextMinute(ms: number): string {
  return new Date(Math.floor(ms / 60_000) * 60_000 + 60_000).toISOString();
}

export function parseResetTimeFromText(text: string, nowMs = Date.now()): string | null {
  // 1. Explicit ISO timestamp in text (e.g. 2026-12-28T03:00:00Z or with offset)
  const isoMatch = text.match(/\b(20\d{2}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2}))\b/);
  if (isoMatch) {
    const parsed = Date.parse(isoMatch[1]);
    if (Number.isFinite(parsed) && parsed > nowMs) {
      return new Date(parsed).toISOString();
    }
  }

  // 2. Relative duration: "in 2h 15m", "in 45 minutes", "after 120s", "in 1 day 3 hours"
  const relContext = text.match(
    /(?:try again|resets?|available|wait|retry|after)\s*(?:in|after)?\s*((?:\d+\s*(?:days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)[\s,]*)+)/i,
  );
  if (relContext) {
    const chunk = relContext[1];
    let totalMs = 0;
    const unitRe = /(\d+)\s*(days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)\b/gi;
    let m: RegExpExecArray | null;
    while ((m = unitRe.exec(chunk)) !== null) {
      const val = Number(m[1]);
      const unit = m[2].toLowerCase();
      if (unit.startsWith("d")) totalMs += val * 86_400_000;
      else if (unit.startsWith("h")) totalMs += val * 3_600_000;
      else if (unit.startsWith("m")) totalMs += val * 60_000;
      else if (unit.startsWith("s")) totalMs += val * 1_000;
    }
    if (totalMs >= 5_000 && totalMs <= 14 * 86_400_000) {
      return new Date(nowMs + totalMs).toISOString();
    }
  }

  // 3. Clock time: "resets 3pm", "resets at 3:30 pm", "try again at 15:00"
  const clockMatch = text.match(/(?:resets?|try again|available)\s*(?:at\s*)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?\b/i);
  if (clockMatch) {
    let hour = Number(clockMatch[1]);
    const minute = clockMatch[2] ? Number(clockMatch[2]) : 0;
    const meridiem = clockMatch[3]?.toLowerCase();
    if (meridiem || clockMatch[2] !== undefined) {
      if (meridiem === "pm" && hour < 12) hour += 12;
      if (meridiem === "am" && hour === 12) hour = 0;
      if (hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59) {
        const candidate = new Date(nowMs);
        candidate.setSeconds(0, 0);
        candidate.setHours(hour, minute, 0, 0);
        if (candidate.getTime() <= nowMs) {
          candidate.setDate(candidate.getDate() + 1);
        }
        return candidate.toISOString();
      }
    }
  }

  return null;
}

export function detectRateLimit(
  text: string,
  _driver?: DriverKind,
  nowMs = Date.now(),
): RateLimitDetection {
  const cleaned = text.trim();
  if (!cleaned) return { isLimitReached: false, resumeAt: null, detail: "" };
  if (EXCLUDE_PATTERNS.some((re) => re.test(cleaned))) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  const matched = LIMIT_PATTERNS.some((re) => re.test(cleaned));
  if (!matched) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  const resumeAt = parseResetTimeFromText(cleaned, nowMs);
  const firstLine = cleaned.split(/\r?\n/).find((l) => l.trim())?.trim() ?? cleaned;
  return {
    isLimitReached: true,
    resumeAt,
    detail: firstLine.slice(0, 160),
  };
}

/**
 * Conservative fallback for CLIs (e.g. Claude Code / Codex) that print a short rate-limit notice
 * as plain assistant output and exit with `end_turn` instead of throwing an error.
 * Normal conversational replies mentioning "rate limit" or "額度已耗盡" must never match.
 */
export function detectAssistantTextRateLimit(
  text: string,
  _driver: DriverKind | undefined,
  snapshots: ProviderUsageSnapshot[],
  providerInstanceId: string,
  nowMs = Date.now(),
): RateLimitDetection {
  const cleaned = text.trim();
  if (!cleaned || cleaned.length > 300) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  const nonEmptyLines = cleaned.split(/\r?\n/).filter((l) => l.trim());
  if (nonEmptyLines.length > 4) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  if (/```|^\s*#{1,6}\s|^\s*[-*]\s/m.test(cleaned)) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  if (EXCLUDE_PATTERNS.some((re) => re.test(cleaned))) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  if (!ASSISTANT_TEXT_LIMIT_PATTERNS.some((re) => re.test(cleaned))) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  const resumeAt = parseResetTimeFromText(cleaned, nowMs);
  const usageExhausted = Boolean(resolveResumeAtFromUsage(snapshots, providerInstanceId, nowMs));
  if (!resumeAt && !usageExhausted) {
    return { isLimitReached: false, resumeAt: null, detail: "" };
  }
  return {
    isLimitReached: true,
    resumeAt,
    detail: nonEmptyLines[0].trim().slice(0, 160),
  };
}

export function resolveResumeAtFromUsage(
  snapshots: ProviderUsageSnapshot[],
  providerInstanceId: string,
  nowMs = Date.now(),
): string | null {
  const snap = snapshots.find((s) => s.providerInstanceId === providerInstanceId);
  if (!snap || !snap.windows.length) return null;

  const futureWindows = snap.windows
    .map((w) => ({ w, ms: w.resetsAt ? Date.parse(w.resetsAt) : NaN }))
    .filter((x) => Number.isFinite(x.ms) && x.ms > nowMs);
  if (!futureWindows.length) return null;

  // Only schedule from windows that are actually exhausted (>= 95% used);
  // never fabricate a reset schedule from healthy quota windows.
  const exhausted = futureWindows.filter((x) => x.w.usedPercent >= 95);
  if (!exhausted.length) return null;
  exhausted.sort((a, b) => b.ms - a.ms);
  return roundToNextMinute(exhausted[0].ms);
}

/** Returns true when usage snapshot is valid and every window has recovered quota (< 98% used). */
export function hasRecoveredQuota(
  snapshots: ProviderUsageSnapshot[],
  providerInstanceId: string,
): boolean {
  const snap = snapshots.find((s) => s.providerInstanceId === providerInstanceId);
  if (!snap || !snap.available || !snap.windows.length) return false;
  return snap.windows.every((w) => w.usedPercent < 98);
}

/** Returns true when usage snapshot currently shows an exhausted window (>= 99.5% used) with a future reset. */
export function isQuotaExhaustedInUsage(
  snapshots: ProviderUsageSnapshot[],
  providerInstanceId: string,
  nowMs = Date.now(),
): boolean {
  const snap = snapshots.find((s) => s.providerInstanceId === providerInstanceId);
  if (!snap || !snap.available || !snap.windows.length) return false;
  return snap.windows.some(
    (w) => w.usedPercent >= 99.5 && Boolean(w.resetsAt) && Date.parse(w.resetsAt!) > nowMs,
  );
}

export function resolveResumeAt(
  parsedResumeAt: string | null | undefined,
  snapshots: ProviderUsageSnapshot[],
  providerInstanceId: string,
  nowMs = Date.now(),
): string | null {
  if (parsedResumeAt) {
    const ms = Date.parse(parsedResumeAt);
    if (Number.isFinite(ms) && ms > nowMs) return roundToNextMinute(ms);
  }
  return resolveResumeAtFromUsage(snapshots, providerInstanceId, nowMs);
}
