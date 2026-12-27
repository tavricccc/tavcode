import React, { useMemo, useState } from "react";
import {
  Activity,
  BarChart3,
  Check,
  Copy,
  Filter,
  GitBranch,
  Moon,
  Plus,
  Search,
  Server,
  Settings,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import type { Thread } from "@tavcode/shared";
import { appActions, useAppStore } from "../store/useAppStore";
import { copyText, formatCompactCount, formatRelativeTime, monogramTone } from "../lib/format";
import { ProviderBadgeIcon } from "./ProviderIcons";

interface SidebarProps {
  onSelectMobileClose?: () => void;
}

export const Sidebar: React.FC<SidebarProps> = ({ onSelectMobileClose }) => {
  const {
    threads,
    activeThreadId,
    filters,
    peers,
    localEnvironment,
    processes,
    resolvedAppearance,
    connectionState,
  } = useAppStore();

  const [filterOpen, setFilterOpen] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; thread: Thread } | null>(null);

  const orphanCount = useMemo(
    () => processes.filter((p) => p.status === "orphan").length,
    [processes]
  );

  const filteredThreads = useMemo(() => {
    const q = filters.query.trim().toLowerCase();
    return threads.filter((t) => {
      if (!filters.includeSubagents && t.parentThreadId) return false;
      if (filters.environmentId !== "all" && t.environmentId !== filters.environmentId) return false;
      if (filters.status === "active" && t.status !== "running" && t.status !== "waiting_subagent") return false;
      if (filters.status === "waiting" && t.status !== "waiting_subagent" && t.status !== "needs_approval") return false;
      if (filters.status === "error" && t.status !== "error") return false;
      if (q) {
        const hay = `${t.id} ${t.title} ${t.projectName ?? ""} ${t.branch ?? ""} ${t.environmentName} ${t.providerInstanceName}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [threads, filters]);

  const envOptions = useMemo(() => {
    const map = new Map<string, string>();
    if (localEnvironment) map.set(localEnvironment.id, localEnvironment.name);
    for (const p of peers) map.set(p.id, p.name);
    for (const t of threads) map.set(t.environmentId, t.environmentName);
    return Array.from(map.entries());
  }, [localEnvironment, peers, threads]);

  const handleCopyId = async (e: React.MouseEvent, id: string) => {
    e.stopPropagation();
    const ok = await copyText(id);
    if (ok) {
      setCopiedId(id);
      appActions.toast(`已複製 ${id}`, "success");
      window.setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1600);
    }
  };

  const hasActiveFilter =
    filters.environmentId !== "all" || filters.status !== "all" || filters.includeSubagents;

  return (
    <aside
      data-slot="sidebar"
      data-side="left"
      className="flex h-full w-full flex-col select-none"
      onClick={() => contextMenu && setContextMenu(null)}
    >
      <div
        data-slot="sidebar-inner"
        className="flex h-full flex-col border-r"
        style={{
          background: "var(--sidebar)",
          borderColor: "var(--sidebar-border)",
          color: "var(--sidebar-foreground)",
        }}
      >
        {/* Top brand bar */}
        <div className="flex h-11 shrink-0 items-center justify-between px-3">
          <div className="flex items-center gap-2">
            <img src="/icon.svg" alt="tavcode" className="h-5 w-5 rounded-[5px]" />
            <span className="text-[13.5px] font-semibold tracking-tight" style={{ color: "var(--text)" }}>
              tavcode
            </span>
            <span
              className="inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[10px] font-medium"
              style={{
                background:
                  connectionState === "connected"
                    ? "var(--sidebar-control-surface)"
                    : "color-mix(in srgb, var(--warning) 16%, transparent)",
                color:
                  connectionState === "connected" ? "var(--sidebar-muted-foreground)" : "var(--warning)",
              }}
              title={connectionState === "connected" ? "已連線 Daemon" : "重新連線中"}
            >
              <span
                className="h-1.5 w-1.5 rounded-full"
                style={{
                  background:
                    connectionState === "connected"
                      ? "#22c55e"
                      : connectionState === "connecting"
                        ? "var(--warning)"
                        : "var(--error)",
                }}
              />
              {localEnvironment?.name || "Local"}
            </span>
          </div>

          {onSelectMobileClose && (
            <button
              type="button"
              data-slot="button"
              onClick={onSelectMobileClose}
              className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              aria-label="關閉側邊欄"
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>

        {/* Search + Filter + New Thread row */}
        <div className="relative flex shrink-0 items-center gap-1.5 px-2.5 pb-2.5">
          <div
            className="flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-full border px-2.5 transition-colors focus-within:border-[var(--focus)]"
            style={{
              background: "var(--sidebar-control-surface)",
              borderColor: "transparent",
            }}
          >
            <Search className="h-3.5 w-3.5 shrink-0 opacity-55" />
            <input
              type="text"
              value={filters.query}
              onChange={(e) => appActions.setFilters({ query: e.target.value })}
              placeholder="搜尋對話…"
              className="w-full min-w-0 bg-transparent text-[12.5px] outline-none placeholder:opacity-65"
              style={{ color: "var(--text)" }}
            />
            {filters.query && (
              <button
                type="button"
                onClick={() => appActions.setFilters({ query: "" })}
                className="rounded-full p-0.5 opacity-60 hover:opacity-100"
                aria-label="清除搜尋"
              >
                <X className="h-3 w-3" />
              </button>
            )}
          </div>

          <button
            type="button"
            data-slot="button"
            onClick={() => setFilterOpen((v) => !v)}
            className="relative flex h-8 w-8 shrink-0 items-center justify-center rounded-full border transition-colors hover:opacity-90"
            style={{
              background: hasActiveFilter ? "var(--accent-surface)" : "var(--sidebar-control-surface)",
              borderColor: hasActiveFilter ? "color-mix(in srgb, var(--accent) 30%, transparent)" : "transparent",
              color: hasActiveFilter ? "var(--accent-surface-foreground)" : "var(--sidebar-muted-foreground)",
            }}
            title="篩選對話"
            aria-label="篩選對話"
          >
            <Filter className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            data-slot="button"
            onClick={() => {
              appActions.startNewThread();
              onSelectMobileClose?.();
            }}
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] transition-opacity hover:opacity-92"
            style={{
              background: "var(--accent)",
              color: "var(--accent-foreground)",
            }}
            title="新對話 (Ctrl+N)"
            aria-label="新對話"
          >
            <Plus className="h-4 w-4" />
          </button>

          {/* Filter popover */}
          {filterOpen && (
            <div
              data-slot="popover-popup"
              className="absolute right-2.5 top-10 z-50 w-56 rounded-2xl border p-2.5 shadow-xl"
              style={{
                background: "var(--surface-overlay)",
                borderColor: "var(--border)",
                color: "var(--text)",
              }}
            >
              <div className="mb-2 flex items-center justify-between px-1">
                <span className="text-[11.5px] font-medium" style={{ color: "var(--text-muted)" }}>
                  篩選
                </span>
                {hasActiveFilter && (
                  <button
                    type="button"
                    onClick={() =>
                      appActions.setFilters({
                        environmentId: "all",
                        status: "all",
                        includeSubagents: false,
                      })
                    }
                    className="text-[11px] hover:underline"
                    style={{ color: "var(--accent)" }}
                  >
                    重設
                  </button>
                )}
              </div>

              <div className="space-y-2 text-[12px]">
                <label className="block space-y-1">
                  <span className="px-1 text-[11px]" style={{ color: "var(--text-muted)" }}>
                    環境
                  </span>
                  <select
                    value={filters.environmentId}
                    onChange={(e) => appActions.setFilters({ environmentId: e.target.value })}
                    className="h-7 w-full rounded-lg border px-2 text-[12px] outline-none"
                    style={{ background: "var(--surface)", borderColor: "var(--border)", color: "var(--text)" }}
                  >
                    <option value="all">所有環境</option>
                    {envOptions.map(([id, name]) => (
                      <option key={id} value={id}>
                        {name}
                      </option>
                    ))}
                  </select>
                </label>

                <label className="block space-y-1">
                  <span className="px-1 text-[11px]" style={{ color: "var(--text-muted)" }}>
                    狀態
                  </span>
                  <select
                    value={filters.status}
                    onChange={(e) =>
                      appActions.setFilters({
                        status: e.target.value as typeof filters.status,
                      })
                    }
                    className="h-7 w-full rounded-lg border px-2 text-[12px] outline-none"
                    style={{ background: "var(--surface)", borderColor: "var(--border)", color: "var(--text)" }}
                  >
                    <option value="all">全部狀態</option>
                    <option value="active">執行中</option>
                    <option value="waiting">等待中 / 待核准</option>
                    <option value="error">發生錯誤</option>
                  </select>
                </label>

                <label className="flex cursor-pointer items-center justify-between rounded-lg px-1.5 py-1 hover:bg-black/5 dark:hover:bg-white/5">
                  <span>顯示 Subagent</span>
                  <input
                    type="checkbox"
                    checked={filters.includeSubagents}
                    onChange={(e) => appActions.setFilters({ includeSubagents: e.target.checked })}
                    className="accent-[var(--accent)]"
                  />
                </label>
              </div>
            </div>
          )}
        </div>

        {/* Thread list */}
        <div
          className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2"
          onClick={() => filterOpen && setFilterOpen(false)}
        >
          {filteredThreads.length === 0 ? (
            <div className="px-3 py-10 text-center text-[12px]" style={{ color: "var(--sidebar-muted-foreground)" }}>
              {threads.length === 0 ? "尚無對話，按上方 + 開始" : "找不到符合條件的對話"}
            </div>
          ) : (
            <div className="flex flex-col gap-0.5">
              {filteredThreads.map((thread) => {
                const isActive = thread.id === activeThreadId;
                const monogram = (thread.projectMonogram || thread.projectName?.slice(0, 2) || "NO")
                  .slice(0, 2)
                  .toUpperCase();
                const tone = thread.projectName
                  ? monogramTone(monogram)
                  : { bg: "var(--sidebar-control-surface)", fg: "var(--sidebar-muted-foreground)" };
                const timeText = formatRelativeTime(thread.lastMessageAt || thread.updatedAt);

                return (
                  <div
                    key={thread.id}
                    data-thread-item=""
                    data-active={isActive ? "true" : undefined}
                    onClick={() => {
                      appActions.selectThread(thread.id);
                      onSelectMobileClose?.();
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setContextMenu({ x: e.clientX, y: e.clientY, thread });
                    }}
                    className="group relative flex cursor-pointer flex-col gap-0.5 rounded-[10px] px-2.5 py-2 transition-colors"
                    style={{
                      background: isActive ? "var(--sidebar-row-active)" : "transparent",
                    }}
                  >
                    {/* Row 1: monogram + project name | status/time */}
                    <div className="flex items-center justify-between gap-2 text-[11px]">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span
                          data-slot="project-monogram"
                          className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-[4px] text-[8.5px] font-bold"
                          style={{ background: tone.bg, color: tone.fg }}
                        >
                          {monogram}
                        </span>
                        <span
                          className="truncate"
                          style={{ color: "var(--sidebar-muted-foreground)" }}
                        >
                          {thread.projectName || "No project"}
                        </span>
                      </div>

                      <div className="flex shrink-0 items-center gap-1 tabular-nums">
                        {thread.status === "waiting_subagent" ? (
                          <span className="inline-flex items-center gap-1 text-[10.5px] font-medium" style={{ color: "var(--warning)" }}>
                            <span className="h-1.5 w-1.5 rounded-full bg-current" />
                            Waiting {timeText}
                          </span>
                        ) : thread.status === "needs_approval" ? (
                          <span className="inline-flex items-center gap-1 text-[10.5px] font-medium" style={{ color: "var(--accent)" }}>
                            <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-current" />
                            待核准
                          </span>
                        ) : thread.status === "running" ? (
                          <span className="inline-flex items-center gap-1 text-[10.5px] font-medium" style={{ color: "var(--accent)" }}>
                            <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-current" />
                            執行中
                          </span>
                        ) : thread.status === "error" ? (
                          <span className="text-[10.5px] font-medium" style={{ color: "var(--error)" }}>
                            錯誤
                          </span>
                        ) : (
                          <span style={{ color: "var(--sidebar-muted-foreground)" }}>{timeText}</span>
                        )}
                      </div>
                    </div>

                    {/* Row 2: title + hover copy id */}
                    <div className="flex items-center justify-between gap-1.5">
                      <span
                        className="truncate text-[13px] leading-[1.35]"
                        style={{
                          color: "var(--text)",
                          fontWeight: isActive || thread.unread ? 600 : 450,
                        }}
                      >
                        {thread.title || "新對話"}
                      </span>

                      <button
                        type="button"
                        onClick={(e) => handleCopyId(e, thread.id)}
                        className="hidden shrink-0 items-center gap-0.5 rounded px-1 py-0.5 font-mono text-[10px] opacity-70 hover:bg-black/5 hover:opacity-100 group-hover:inline-flex dark:hover:bg-white/10"
                        style={{ color: copiedId === thread.id ? "var(--success)" : "var(--sidebar-muted-foreground)" }}
                        title={`複製 Thread ID (${thread.id})`}
                      >
                        {copiedId === thread.id ? (
                          <Check className="h-3 w-3" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                      </button>
                    </div>

                    {/* Row 3: environment + diff/subagent badges + provider icon with badge */}
                    <div
                      className="flex items-center justify-between gap-2 text-[10.5px]"
                      style={{ color: "var(--sidebar-muted-foreground)" }}
                    >
                      <span className="flex min-w-0 items-center gap-1 truncate">
                        <Server className="h-2.5 w-2.5 shrink-0 opacity-65" />
                        <span className="truncate">{thread.environmentName}</span>
                      </span>

                      <div className="flex shrink-0 items-center gap-1.5 tabular-nums">
                        {(thread.diffAdded > 0 || thread.diffRemoved > 0) && (
                          <span className="inline-flex items-center gap-1 font-mono text-[10px]">
                            <span style={{ color: "var(--success)" }}>+{formatCompactCount(thread.diffAdded)}</span>
                            <span style={{ color: "var(--error)" }}>-{formatCompactCount(thread.diffRemoved)}</span>
                          </span>
                        )}
                        {thread.totalSubagents > 0 && (
                          <span
                            className="inline-flex items-center gap-0.5 font-mono text-[10px]"
                            style={{
                              color: thread.activeSubagents > 0 ? "var(--warning)" : "var(--sidebar-muted-foreground)",
                            }}
                            title={`Subagents: ${thread.activeSubagents} 執行中 / ${thread.totalSubagents} 總計`}
                          >
                            <GitBranch className="h-2.5 w-2.5" />
                            {thread.activeSubagents > 0 ? thread.activeSubagents : thread.totalSubagents}
                          </span>
                        )}
                        <ProviderBadgeIcon
                          driver={thread.providerDriver}
                          badge={thread.providerBadge}
                          size={13}
                        />
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* Bottom utility bar */}
        <div
          className="flex h-10 shrink-0 items-center justify-between border-t px-2"
          style={{ borderColor: "var(--sidebar-border)" }}
        >
          <div className="flex items-center gap-0.5">
            <button
              type="button"
              data-slot="button"
              onClick={() => appActions.openSettings("general")}
              className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              style={{ color: "var(--sidebar-muted-foreground)" }}
              title="設定"
              aria-label="設定"
            >
              <Settings className="h-4 w-4" />
            </button>

            <button
              type="button"
              data-slot="button"
              onClick={() => appActions.openSettings("processes")}
              className="relative flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              style={{ color: orphanCount > 0 ? "var(--warning)" : "var(--sidebar-muted-foreground)" }}
              title={orphanCount > 0 ? `背景程序（${orphanCount} 個孤兒程序）` : "背景程序"}
              aria-label="背景程序"
            >
              <Activity className="h-4 w-4" />
              {orphanCount > 0 && (
                <span
                  className="absolute -right-0.5 -top-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-0.5 text-[9px] font-bold text-white"
                  style={{ background: "var(--error)" }}
                >
                  {orphanCount}
                </span>
              )}
            </button>

            <button
              type="button"
              data-slot="button"
              onClick={() => appActions.openUsage()}
              className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              style={{ color: "var(--sidebar-muted-foreground)" }}
              title="用量與額度"
              aria-label="用量與額度"
            >
              <BarChart3 className="h-4 w-4" />
            </button>
          </div>

          <button
            type="button"
            data-slot="button"
            onClick={() => appActions.toggleAppearance()}
            className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: "var(--sidebar-muted-foreground)" }}
            title={resolvedAppearance === "dark" ? "切換淺色模式" : "切換深色模式"}
            aria-label="切換深淺色"
          >
            {resolvedAppearance === "dark" ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </button>
        </div>
      </div>

      {/* Context menu for thread row */}
      {contextMenu && (
        <div
          data-slot="menu-popup"
          className="fixed z-50 w-44 rounded-xl border p-1 shadow-xl"
          style={{
            left: Math.min(contextMenu.x, window.innerWidth - 190),
            top: Math.min(contextMenu.y, window.innerHeight - 130),
            background: "var(--surface-overlay)",
            borderColor: "var(--border)",
            color: "var(--text)",
          }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              void copyText(contextMenu.thread.id).then((ok) => {
                if (ok) appActions.toast(`已複製 ${contextMenu.thread.id}`, "success");
              });
              setContextMenu(null);
            }}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[12.5px] hover:bg-black/5 dark:hover:bg-white/5"
          >
            <Copy className="h-3.5 w-3.5 opacity-70" />
            <span className="truncate font-mono text-[11.5px]">{contextMenu.thread.id}</span>
          </button>
          <div role="separator" className="my-1 h-px" style={{ background: "var(--border)" }} />
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              void appActions.deleteThread(contextMenu.thread.id);
              setContextMenu(null);
            }}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[12.5px] hover:bg-black/5 dark:hover:bg-white/5"
            style={{ color: "var(--error)" }}
          >
            <Trash2 className="h-3.5 w-3.5" />
            刪除對話
          </button>
        </div>
      )}
    </aside>
  );
};
