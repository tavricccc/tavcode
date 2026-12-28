import { useEffect, useMemo, useState } from "react";
import { filterThreadList } from "./threadList";
import { useAppStore, appActions } from "../store/useAppStore";

export function useThreadList() {
  const { threads, filters, searchMatches, searchLoading, peers, localEnvironment, activeThreadId, resolvedAppearance } = useAppStore();
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 30000);
    return () => clearInterval(timer);
  }, []);

  const filteredThreads = useMemo(() => {
    return filterThreadList(threads, filters, searchMatches);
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
