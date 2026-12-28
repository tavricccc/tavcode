import type { Thread, ThreadAutoResume } from "@tavcode/shared";
import type { ThreadFilters } from "../store/useAppStore";

export function scheduleKind(ar: ThreadAutoResume) {
  if (ar.retryCount) return "retry";
  return ar.reason === "limit_reached" ? "interrupted" : "queued";
}

export function schedulePause(thread: Thread, enabled: boolean) {
  const ar = thread.autoResume;
  if (!ar) return;
  if (ar.providerInstanceId !== thread.providerInstanceId) return "已切換供應商，排程暫停";
  if (ar.reason !== "manual" && !enabled) return "已關閉自動恢復";
  if (!Number.isFinite(Date.parse(ar.resumeAt))) return "排程時間無效";
}

export function filterThreadList(threads: Thread[], filters: ThreadFilters, searchMatches: Record<string, unknown>) {
  const q = filters.query.trim().toLowerCase();
  const scheduled: Thread[] = [];
  const regular: Thread[] = [];
  for (const t of threads) {
    if (!filters.includeSubagents && t.parentThreadId) continue;
    if (!filters.showSettled && !q && t.settled) continue;
    if (filters.environmentId !== "all" && t.environmentId !== filters.environmentId) continue;
    if (t.autoResume) {
      if (filters.status === "active") continue;
      if (filters.status === "error" && scheduleKind(t.autoResume) === "queued") continue;
    } else {
      if (filters.status === "active" && t.status !== "running" && t.status !== "waiting_subagent") continue;
      if (filters.status === "waiting" && t.status !== "waiting_subagent" && t.status !== "needs_approval") continue;
      if (filters.status === "error" && t.status !== "error") continue;
    }
    if (q) {
      const hay =
        `${t.id} ${t.title} ${t.projectName ?? ""} ${t.branch ?? ""} ${t.environmentName} ${t.providerInstanceName}`.toLowerCase();
      if (!hay.includes(q) && !searchMatches[t.id]) continue;
    }
    if (t.autoResume) scheduled.push(t);
    else regular.push(t);
  }
  if (!scheduled.length) return regular;
  scheduled.sort((a, b) => Date.parse(a.autoResume!.resumeAt) - Date.parse(b.autoResume!.resumeAt));
  return scheduled.concat(regular);
}

export function formatShortAutoResume(targetIso: string, nowMs: number, queued: boolean): string {
  const diffSec = Math.max(0, Math.ceil((Date.parse(targetIso) - nowMs) / 1000));
  if (diffSec <= 60) return queued ? "即將送出" : "即將恢復";
  const h = Math.floor(diffSec / 3600);
  const m = Math.floor((diffSec % 3600) / 60);
  if (h >= 24) return `${Math.floor(h / 24)}d ${h % 24}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}
