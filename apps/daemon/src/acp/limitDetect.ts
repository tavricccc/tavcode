import type { DriverKind, ProviderUsageSnapshot } from "@tavcode/shared";
import { AcpRpcError } from "./client.js";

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

function asObj(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function parseTimestampValue(value: unknown, nowMs: number): string | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    const ms = value > 1e12 ? value : value > 1e9 ? value * 1000 : NaN;
    if (Number.isFinite(ms) && ms > nowMs) return new Date(ms).toISOString();
  }
  if (typeof value === "string" && value.trim()) {
    const parsed = Date.parse(value);
    if (Number.isFinite(parsed) && parsed > nowMs) return new Date(parsed).toISOString();
  }
  return null;
}

function parseRetryAfterValue(value: unknown, nowMs: number): string | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 5 && value <= 14 * 86_400) {
    return new Date(nowMs + value * 1000).toISOString();
  }
  if (typeof value === "string" && /^\d+(?:\.\d+)?$/.test(value.trim())) {
    const sec = Number(value.trim());
    if (sec >= 5 && sec <= 14 * 86_400) return new Date(nowMs + sec * 1000).toISOString();
  }
  return null;
}

function inspectStructuredErrorData(
  data: unknown,
  fallbackMessage: string,
  nowMs: number,
): RateLimitDetection | null {
  const root = asObj(data);
  if (!root) return null;
  const nested = asObj(root.error);
  const sources = nested ? [root, nested] : [root];

  let isRateLimit = false;
  let resumeAt: string | null = null;
  let detail = "";

  for (const src of sources) {
    const status = src.status ?? src.statusCode ?? src.httpStatus;
    if (status === 429 || status === "429") isRateLimit = true;

    const codeStr = String(src.code ?? src.type ?? src.reason ?? src.errorCode ?? "").toLowerCase();
    if (
      /rate[_-]?limit|usage[_-]?limit|quota[_-]?(?:exceeded|exhausted)|resource[_-]?exhausted|too[_-]?many[_-]?requests|overloaded/.test(
        codeStr,
      )
    ) {
      isRateLimit = true;
    }

    if (!resumeAt) {
      for (const key of ["resetsAt", "resetAt", "resets_at", "reset_at", "resetTime", "reset_time"]) {
        resumeAt = parseTimestampValue(src[key], nowMs);
        if (resumeAt) break;
      }
    }
    if (!resumeAt) {
      for (const key of ["retryAfter", "retry_after", "retryAfterSeconds", "retry_after_seconds"]) {
        resumeAt = parseRetryAfterValue(src[key], nowMs);
        if (resumeAt) break;
      }
    }
    if (!detail && typeof src.message === "string" && src.message.trim()) {
      detail = src.message.trim().slice(0, 160);
    }
  }

  if (!isRateLimit) return null;
  const firstLine = (detail || fallbackMessage).split(/\r?\n/).find((l) => l.trim())?.trim() ?? "";
  return {
    isLimitReached: true,
    resumeAt: resumeAt ?? parseResetTimeFromText(detail || fallbackMessage, nowMs),
    detail: firstLine.slice(0, 160),
  };
}

/**
 * Classifies an ACP `session/prompt` error (never assistant output) for rate/quota limits.
 * Inspects structured ACP JSON-RPC error `data` first, falling back to error message inspection.
 */
export function detectRateLimitFromError(
  err: unknown,
  driver?: DriverKind,
  nowMs = Date.now(),
): RateLimitDetection {
  const message = err instanceof Error ? err.message : String(err ?? "");
  if (err instanceof AcpRpcError) {
    // Standard JSON-RPC auth/params/method errors are never rate limits.
    if (err.code === -32600 || err.code === -32601 || err.code === -32602 || err.code === -32700) {
      return { isLimitReached: false, resumeAt: null, detail: "" };
    }
    const structured = inspectStructuredErrorData(err.data, message, nowMs);
    if (structured) return structured;
  }
  return detectRateLimit(message, driver, nowMs);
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
