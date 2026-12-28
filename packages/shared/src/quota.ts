import type { ProviderUsageSnapshot, ThreadAutoResume } from "./types.js";

/** A message can run only after every exhausted window has reset. */
export function exhaustedResetAt(snapshot: ProviderUsageSnapshot | undefined, nowMs = Date.now()) {
  if (!snapshot?.available) return;
  let latest = nowMs;
  let resetAt: string | undefined;
  for (const window of snapshot.windows) {
    if (!(window.usedPercent >= 99.5) || !window.resetsAt) continue;
    const ms = Date.parse(window.resetsAt);
    if (ms > latest) {
      latest = ms;
      resetAt = window.resetsAt;
    }
  }
  return resetAt;
}

export function failureNotice(schedule?: ThreadAutoResume | null) {
  if (schedule?.retryCount) return "自動恢復失敗，已排程重試";
  if (schedule?.reason === "limit_reached") return "額度已用盡，重置後自動繼續";
  return "執行失敗";
}
