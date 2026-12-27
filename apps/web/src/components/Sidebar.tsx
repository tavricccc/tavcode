import { confirmAction } from "./confirmAction";
import { formatShortAutoResume } from "./AutoResumeCard";
import { ThreadState } from "./ThreadState";
import type { Thread } from "@tavcode/shared";
import {
  Activity,
  Archive,
  ArchiveRestore,
  BarChart3,
  Bot,
  Check,
  Copy,
  ListFilter,
  MessageSquareDashed,
  Moon,
  PanelLeft,
  Search,
  Server,
  Settings,
  SquarePen,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import React, { useMemo, useState } from "react";
import { copyText, formatCompactCount, formatRelativeTime, monogramTone } from "../lib/format";
import { usePresence } from "../lib/usePresence";
import { appActions, useAppStore } from "../store/useAppStore";
import { ProviderBadgeIcon } from "./ProviderIcons";
import { MdSelect } from "./MdSelect";

export function ProjectMark({ thread: t }: { thread: Thread }) {
  const mark = (t.projectMonogram || t.projectName?.slice(0, 2) || "").toUpperCase();
  const tone = monogramTone(mark);
  return mark ? (
    <b className="mono" style={{ background: tone.bg, "--tone": tone.fg } as React.CSSProperties}>
      {mark.slice(0, 2)}
    </b>
  ) : (
    <MessageSquareDashed />
  );
}
interface SidebarProps {
  onToggle: () => void;
  onSelectMobileClose?: () => void;
  isMobileHome?: boolean;
}

export const Sidebar: React.FC<SidebarProps> = ({ onSelectMobileClose, onToggle, isMobileHome }) => {
  const {
    threads,
    activeThreadId,
    filters,
    searchMatches,
    peers,
    localEnvironment,
    resolvedAppearance,
    connectionState,
  } = useAppStore();

  const [filterOpen, setFilterOpen] = useState(false);
  const filterPresence = usePresence(filterOpen, 180);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; thread: Thread } | null>(null);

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
    filters.environmentId !== "all" ||
    filters.status !== "all" ||
    filters.includeSubagents ||
    filters.showSettled;

  const [, tick] = React.useState(0);
  React.useEffect(() => {
    const timer = setInterval(() => tick((x) => x + 1), 30000);
    return () => clearInterval(timer);
  }, []);
  return (
    <aside data-slot="sidebar" data-side="left">
      <div data-slot="sidebar-inner">
        <header className="bar">
          {!isMobileHome && (
            <button title="收合側邊欄" onClick={onToggle}>
              <PanelLeft />
            </button>
          )}
          <strong className="flex items-center gap-2">
            <img src="/icon.svg" width={16} height={16} alt="" />
            tavcode
          </strong>
        </header>
        <div className="searchline">
          <label>
            <Search />
            <input
              placeholder="搜尋標題或內容"
              value={filters.query}
              onChange={(e) => appActions.setFilters({ query: e.target.value })}
            />
            {filters.query && (
              <button title="清除" onClick={() => appActions.setFilters({ query: "" })}>
                <X />
              </button>
            )}
          </label>
          <button
            aria-pressed={hasActiveFilter || filterOpen}
            title="篩選"
            onClick={() => setFilterOpen(!filterOpen)}
          >
            <ListFilter />
          </button>
          <button
            className="new"
            title="新對話 (Ctrl+N)"
            onClick={() => {
              appActions.startNewThread();
              onSelectMobileClose?.();
            }}
          >
            <SquarePen />
          </button>
          {filterPresence.mounted && (
            <>
              <div className="fixed inset-0 z-20" onClick={() => setFilterOpen(false)} />
              <div
                data-slot="popover-popup"
                data-state={filterPresence.exiting ? "exiting" : "open"}
                className="filter popup"
              >
                <MdSelect
                  ariaLabel="裝置"
                  align="left"
                  className="mb-1 w-full"
                  value={filters.environmentId}
                  options={[
                    { value: "all", label: "所有裝置" },
                    ...envOptions.map(([id, name]) => ({ value: id, label: name })),
                  ]}
                  onChange={(v) => appActions.setFilters({ environmentId: v })}
                />
                {Object.entries({ all: "全部", active: "執行中", waiting: "等待中", error: "發生錯誤" }).map(
                  ([status, name]) => (
                    <button
                      key={status}
                      aria-pressed={filters.status === status}
                      onClick={() => appActions.setFilters({ status: status as typeof filters.status })}
                    >
                      {name}
                    </button>
                  ),
                )}
                <button
                  role="checkbox"
                  aria-checked={filters.includeSubagents}
                  onClick={() => appActions.setFilters({ includeSubagents: !filters.includeSubagents })}
                >
                  <span className="filter-check">{filters.includeSubagents && <Check />}</span>
                  包含子代理
                </button>
                <button
                  role="checkbox"
                  aria-checked={filters.showSettled}
                  onClick={() => appActions.setFilters({ showSettled: !filters.showSettled })}
                >
                  <span className="filter-check">{filters.showSettled && <Check />}</span>
                  顯示已結案
                </button>
              </div>
            </>
          )}
        </div>
        <div className="threads">
          {filteredThreads.map((t) => (
            <button
              key={t.id}
              data-thread-item=""
              data-active={activeThreadId === t.id}
              aria-current={activeThreadId === t.id}
              onClick={() => {
                appActions.selectThread(t.id);
                const q = filters.query.trim();
                if (q && searchMatches[t.id]) {
                  appActions.requestInThreadFind(t.id, q);
                }
                onSelectMobileClose?.();
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                setContextMenu({
                  x: Math.min(e.clientX, innerWidth - 180),
                  y: Math.min(e.clientY, innerHeight - 100),
                  thread: t,
                });
              }}
            >
              <span>
                <ProjectMark thread={t} />
                <span className="truncate">{t.projectName || "無專案"}</span>
                <i className="grow" />
                {t.autoResume && (
                  <span className="ar-list-chip" title="已排程重置後自動恢復">
                    ⏱ {formatShortAutoResume(t.autoResume.resumeAt, Date.now())}
                  </span>
                )}
                <ThreadState status={t.status} showIdle={t.unread} />
                <time className="thread-time">{formatRelativeTime(t.lastMessageAt)}</time>
              </span>
              <strong
                className="truncate"
                style={{ fontWeight: t.unread || activeThreadId === t.id ? 550 : 400 }}
              >
                {t.title}
              </strong>
              {filters.query.trim() && searchMatches[t.id] && (
                <div className="search-snippet truncate">{searchMatches[t.id].snippet}</div>
              )}
              <span>
                <Server />
                <span className="truncate">{t.environmentName}</span>
                <i className="grow" />
                {!!t.totalSubagents && (
                  <>
                    <Bot />
                    {t.totalSubagents}
                  </>
                )}
                {!!t.diffAdded && <em className="plus">+{formatCompactCount(t.diffAdded)}</em>}
                {!!t.diffRemoved && <em className="minus">−{formatCompactCount(t.diffRemoved)}</em>}
                <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} size={14} />
              </span>
            </button>
          ))}
          {!filteredThreads.length && (
            <p className="empty">{threads.length ? "找不到符合的對話" : "尚無對話"}</p>
          )}
        </div>
        <footer>
          <button title="設定" onClick={() => appActions.openSettings()}>
            <Settings />
          </button>
          <button title="處理程序" onClick={() => appActions.openSettings("processes")}>
            <Activity />
          </button>
          <button title="用量" onClick={appActions.openUsage}>
            <BarChart3 />
          </button>
          <button title="切換外觀" onClick={appActions.toggleAppearance}>
            {resolvedAppearance === "dark" ? <Sun /> : <Moon />}
          </button>
        </footer>
        {contextMenu && (
          <div className="fixed inset-0 z-40" onClick={() => setContextMenu(null)}>
            <div
              data-slot="popover-popup"
              className="popup fixed"
              style={{ top: contextMenu.y, left: contextMenu.x }}
            >
              <button
                onClick={() =>
                  void appActions.organizeThread(contextMenu.thread.id, {
                    action: contextMenu.thread.settled ? "unsettle" : "settle",
                  })
                }
              >
                {contextMenu.thread.settled ? <ArchiveRestore /> : <Archive />}
                {contextMenu.thread.settled ? "取消結案" : "結案收納"}
              </button>
              <button
                onClick={() =>
                  void copyText(contextMenu.thread.id).then((ok) => {
                    if (ok) appActions.toast("已複製對話 ID");
                  })
                }
              >
                <Copy />
                複製對話 ID
              </button>
              <button
                onClick={async () => {
                  if ((await confirmAction("刪除「" + contextMenu.thread.title + "」？", "刪除")))
                    void appActions.deleteThread(contextMenu.thread.id);
                }}
              >
                <Trash2 />
                刪除對話
              </button>
            </div>
          </div>
        )}
      </div>
    </aside>
  );
};
