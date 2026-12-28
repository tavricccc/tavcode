import { ThreadScroll } from "./ThreadScroll";
import { confirmAction } from "./confirmAction";
import { AutoResumeChip } from "./AutoResumeCard";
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
  Columns2,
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
import React, { useState } from "react";
import { copyText, formatCompactCount, formatRelativeTime, monogramTone } from "../lib/format";
import { usePresence } from "../lib/usePresence";
import { useThreadList } from "../lib/useThreadList";
import { THREAD_DRAG_TYPE } from "../lib/chatLayout";
import { appActions } from "../store/useAppStore";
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
  onSplit?: (id: string) => void;
  onDragThread?: (id: string | null) => void;
  openPanes?: (string | null)[];
  onSelectMobileClose?: () => void;
  isMobileHome?: boolean;
}

export const Sidebar: React.FC<SidebarProps> = ({ onSelectMobileClose, onToggle, isMobileHome, onSplit, onDragThread, openPanes }) => {
  const { filteredThreads, filters, searchMatches, activeThreadId, resolvedAppearance,
    envOptions, showDevice, hasActiveFilter, reset, empty } = useThreadList();
  const [filterOpen, setFilterOpen] = useState(false);
  const filterPresence = usePresence(filterOpen, 180);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; thread: Thread } | null>(null);

  React.useEffect(() => {
    if (!filterOpen && !contextMenu) return;
    const close = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      e.preventDefault();
      setFilterOpen(false);
      setContextMenu(null);
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [filterOpen, contextMenu]);
  return (
    <aside data-slot="sidebar" data-side="left">
      <div data-slot="sidebar-inner">
        <header className="bar">
          {!isMobileHome && (
            <button aria-label="收合側邊欄" title="收合側邊欄" onClick={onToggle}>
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
              onKeyDown={(e) => {
                if (e.key === "Escape" && filters.query && !filterOpen) {
                  e.preventDefault();
                  appActions.setFilters({ query: "" });
                }
              }}
              value={filters.query}
              onChange={(e) => appActions.setFilters({ query: e.target.value })}
            />
            {filters.query && (
              <button aria-label="清除" title="清除" onClick={() => appActions.setFilters({ query: "" })}>
                <X />
              </button>
            )}
          </label>
          <button
            aria-pressed={hasActiveFilter || filterOpen}
            aria-label="篩選" title="篩選"
            onClick={() => setFilterOpen(!filterOpen)}
          >
            <ListFilter />
          </button>
          <button
            className="new"
            aria-label="新對話" title="新對話 (Ctrl+N)"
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
                {showDevice && <MdSelect
                  ariaLabel="裝置"
                  align="left"
                  className="mb-1 w-full"
                  value={filters.environmentId}
                  options={[
                    { value: "all", label: "所有裝置" },
                    ...envOptions.map(([id, name]) => ({ value: id, label: name })),
                  ]}
                  onChange={(v) => appActions.setFilters({ environmentId: v })}
                />}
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
                  含已結案
                </button>
                {hasActiveFilter && <button onClick={reset}>清除篩選</button>}
              </div>
            </>
          )}
        </div>
        <ThreadScroll className="threads">
          {filteredThreads.map((t) => (
            <button
              key={t.id}
              data-thread-item=""
              data-in-pane={openPanes?.includes(t.id)}
              draggable={!!onDragThread}
              onDragStart={e => {
                e.dataTransfer.effectAllowed = "move";
                e.dataTransfer.setData(THREAD_DRAG_TYPE, t.id);
                onDragThread?.(t.id);
              }}
              onDragEnd={() => onDragThread?.(null)}
              data-active={activeThreadId === t.id}
              aria-current={activeThreadId === t.id}
              onClick={e => {
                if (e.shiftKey && onSplit) onSplit(t.id);
                else appActions.selectThread(t.id);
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
                  y: Math.max(0, Math.min(e.clientY, innerHeight - (onSplit ? 178 : 134))),
                  thread: t,
                });
              }}
            >
              <span>
                <ProjectMark thread={t} />
                <span className="truncate">{t.projectName || "無專案"}</span>
                <i className="grow" />
                <AutoResumeChip thread={t} />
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
                {showDevice && <Server />}
                <span className="truncate">{showDevice ? t.environmentName : t.branch || t.providerInstanceName}</span>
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
            <div className="empty">{empty}{hasActiveFilter && <button className="reset-filters" onClick={reset}>清除篩選</button>}</div>
          )}
        </ThreadScroll>
        <footer>
          <button aria-label="設定" title="設定" onClick={() => appActions.openSettings()}>
            <Settings />
          </button>
          <button aria-label="處理程序" title="處理程序" onClick={() => appActions.openSettings("processes")}>
            <Activity />
          </button>
          <button aria-label="用量" title="用量" onClick={appActions.openUsage}>
            <BarChart3 />
          </button>
          <button aria-label="切換外觀" title="切換外觀" onClick={appActions.toggleAppearance}>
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
              {onSplit && !openPanes?.includes(contextMenu.thread.id) && (
                <button onClick={() => onSplit(contextMenu.thread.id)} title="Shift + 點選對話">
                  <Columns2 />
                  在右側開啟
                </button>
              )}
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
