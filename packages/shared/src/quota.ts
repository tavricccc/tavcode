import type { ProviderUsageSnapshot, ThreadAutoResume, UsageWindow } from "./types.js";

const modelKey = (name: string) => name.toLowerCase().replace(/[^a-z0-9]/g, "");

function windowApplies(window: UsageWindow, model?: string) {
  if (!window.model) return true;
  if (model === undefined) return false;
  const key = modelKey(model);
  // The CLI picks the model for "default", so any model quota may be the cause.
  return !key || key === "default" || key.includes(modelKey(window.model));
}

/**
 * A message can run only after every exhausted window has reset. Quotas limited
 * to one model count only when `model` is given and may be using them.
 */
export function exhaustedResetAt(snapshot: ProviderUsageSnapshot | undefined, nowMs = Date.now(), model?: string) {
  if (!snapshot?.available) return;
  let latest = nowMs;
  let resetAt: string | undefined;
  for (const window of snapshot.windows) {
    if (!(window.usedPercent >= 99.5) || !window.resetsAt || !windowApplies(window, model)) continue;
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
