import { useEffect, useMemo, useState } from "react";
import { useAppStore, appActions } from "../store/useAppStore";

export function useThreadList() {
  const { threads, filters, searchMatches, searchLoading, peers, localEnvironment, activeThreadId, resolvedAppearance } = useAppStore();
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 30000);
    return () => clearInterval(timer);
  }, []);

  const filteredThreads = useMemo(() => {
    const q = filters.query.trim().toLowerCase();
    return threads.filter((t) => {
      if (!filters.includeSubagents && t.parentThreadId) return false;
      if (!filters.showSettled && !q && t.settled) return false;
      if (filters.environmentId !== "all" && t.environmentId !== filters.environmentId) return false;
      if (filters.status === "active" && t.status !== "running" && t.status !== "waiting_subagent")
        return false;
      if (filters.status === "waiting" && t.status !== "waiting_subagent" && t.status !== "needs_approval")
        return false;
      if (filters.status === "error" && t.status !== "error") return false;
      if (q) {
        const hay =
          `${t.id} ${t.title} ${t.projectName ?? ""} ${t.branch ?? ""} ${t.environmentName} ${t.providerInstanceName}`.toLowerCase();
        if (!hay.includes(q) && !searchMatches[t.id]) return false;
      }
      return true;
    });
  }, [threads, filters, searchMatches]);

  const envOptions = useMemo(() => {
    const map = new Map<string, string>();
    if (localEnvironment) map.set(localEnvironment.id, localEnvironment.name);
    for (const p of peers) map.set(p.id, p.name);
    for (const t of threads) map.set(t.environmentId, t.environmentName);
    return Array.from(map.entries());
  }, [localEnvironment, peers, threads]);

  const hasActiveFilter = filters.environmentId !== "all" || filters.status !== "all" ||
    filters.includeSubagents || filters.showSettled;
  const showDevice = envOptions.length > 1 || filters.environmentId !== "all";
  const empty = !threads.length ? "尚無對話" : searchLoading ? "搜尋中…" : "找不到符合的對話";
  const reset = () => appActions.setFilters({
    environmentId: "all", status: "all", includeSubagents: false, showSettled: false,
  });
  return { filteredThreads, filters, searchMatches, resolvedAppearance, activeThreadId,
    envOptions, showDevice, hasActiveFilter, reset, empty };
}
