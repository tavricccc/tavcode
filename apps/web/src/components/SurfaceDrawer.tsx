import { ThreadState } from "./ThreadState";
import { Md3eLoader } from "./Md3eLoader";
import { backgroundTasks } from "../lib/backgroundTasks";
import type { DiffFileSummary, FileEntry, Thread } from "@tavcode/shared";
import {
  Activity,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  CircleCheck,
  CircleStop,
  FileDiff,
  Folder,
  FolderOpen,
  Maximize2,
  Minimize2,
  Plus,
  RefreshCw,
  SquareArrowRight,
  SquareDot,
  SquareMinus,
  SquarePlus,
  X,
} from "lucide-react";
import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { FileIcon } from "./FileIcon";
import { FilePreview } from "./FilePreview";
import { useImagePreview } from "./useImagePreview";
import { useFileMenu } from "./ConversationFiles";
import { api } from "../lib/api";
import {
  copyText,
  formatCompactCount,
  formatRelativeTime,
} from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";
import { ProviderBadgeIcon } from "./ProviderIcons";
import { TimelineView } from "./TimelineView";

import { ArrowLeft, Bot, Files, PanelRight } from "lucide-react";
import { Reply } from "./ChatPane";
function TaskList({ threadId }: { threadId: string }) {
  const tasks = backgroundTasks(useAppStore().eventsByThread[threadId] ?? []);
  if (!tasks.length) return <p className="empty">此對話沒有背景作業</p>;
  return (
    <div className="md-group">
      {tasks.map((task) => {
        const failed = task.rawStatus === "failed";
        const stopped =
          task.rawStatus === "cancelled" ||
          task.rawStatus === "canceled" ||
          task.rawStatus === "stopped";
        const tone = task.active ? "accent" : failed ? "error" : stopped ? "muted" : "success";
        return (
          <details key={task.id} className="px-3.5 py-3 text-[13px]">
            <summary className="flex cursor-pointer list-none items-center gap-2 break-all">
              <span className="md-status" data-tone={tone}>
                {task.active ? (
                  <Md3eLoader size={12} />
                ) : failed ? (
                  <CircleAlert size={12} />
                ) : stopped ? (
                  <CircleStop size={12} />
                ) : (
                  <CircleCheck size={12} />
                )}
                {task.status}
              </span>
              <span className="min-w-0 flex-1 truncate font-medium">{task.label}</span>
            </summary>
            <div className="mt-2 space-y-2 pl-1">
              <pre
                className="max-h-60 overflow-auto whitespace-pre-wrap break-all rounded-2xl p-3 font-mono text-[11.5px] leading-[1.55]"
                style={{ background: "var(--code-background)", color: "var(--code-foreground)" }}
              >
                {task.output || "尚無輸出"}
              </pre>
            </div>
          </details>
        );
      })}
    </div>
  );
}

function subagentSnippet(child: Thread, parentEvents: Array<{ kind: string; payload: Record<string, unknown> }>, childEvents: Array<{ kind: string; payload: Record<string, unknown> }>): { text: string; durationMs?: number } {
  let durationMs: number | undefined;
  let fromParent = "";
  for (let i = parentEvents.length - 1; i >= 0; i -= 1) {
    const e = parentEvents[i];
    if (e.kind === "subagent_completed" && e.payload.childThreadId === child.id) {
      if (typeof e.payload.durationMs === "number") durationMs = e.payload.durationMs;
      if (typeof e.payload.summary === "string") fromParent = e.payload.summary;
      break;
    }
  }
  let fromChild = "";
  for (let i = childEvents.length - 1; i >= 0; i -= 1) {
    const e = childEvents[i];
    if (e.kind === "assistant_message" || e.kind === "assistant_delta") {
      fromChild = String(e.payload.content ?? e.payload.text ?? "");
      if (fromChild.trim()) break;
    }
  }
  const raw = (child.status === "running" ? "執行中…" : fromParent || fromChild)
    .replace(/```[\s\S]*?```/g, " [程式碼] ")
    .replace(/[`*_~>#]+/g, "")
    .replace(/\s+/g, " ")
    .trim();
  const statusFallback =
    child.status === "needs_approval"
      ? "等待核准"
      : child.status === "error"
        ? "執行失敗"
        : child.status === "stopped"
          ? "已停止"
          : child.status === "running"
            ? "執行中…"
            : "已完成";
  return { text: raw || statusFallback, durationMs };
}

function formatDurationCompact(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  if (sec < 1) return "<1s";
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return s ? `${m}m ${s}s` : `${m}m`;
}

function Subagents({ parent }: { parent: Thread }) {
  const { threads, eventsByThread, pendingSubagentListScroll } = useAppStore();
  const listRef = useRef<HTMLDivElement>(null);
  const children = threads.filter((t) => t.parentThreadId === parent.id);
  const parentEvents = eventsByThread[parent.id] ?? [];
  const running = children.filter((t) => t.status === "running" || t.status === "waiting_subagent").length;
  const waitingApproval = children.filter((t) => t.status === "needs_approval").length;
  const idle = children.filter((t) => t.status === "idle").length;
  const failed = children.filter((t) => t.status === "error" || t.status === "stopped").length;

  useLayoutEffect(() => {
    if (!pendingSubagentListScroll || pendingSubagentListScroll.parentThreadId !== parent.id) return;
    const saved = appActions.consumePendingSubagentListScroll(parent.id);
    if (saved === null) return;
    const el = listRef.current;
    if (!el) return;
    el.scrollTop = saved;
    const raf = window.requestAnimationFrame(() => {
      if (listRef.current && listRef.current.scrollTop !== saved) {
        listRef.current.scrollTop = saved;
      }
    });
    return () => window.cancelAnimationFrame(raf);
  }, [parent.id, pendingSubagentListScroll, children.length]);

  const footerParts: string[] = [];
  if (running > 0) footerParts.push(`${running} 執行中`);
  if (waitingApproval > 0) footerParts.push(`${waitingApproval} 待核准`);
  if (idle > 0) footerParts.push(`${idle} 已完成`);
  if (failed > 0) footerParts.push(`${failed} 已停止/失敗`);
  footerParts.push(`共 ${children.length} 個子代理`);

  return (
    <div className="children">
      <div ref={listRef}>
        {!children.length && <p className="empty">尚無子代理</p>}
        {children.map((t) => {
          const info = subagentSnippet(t, parentEvents, eventsByThread[t.id] ?? []);
          const shortModel = t.model.replace(/^gemini-4-|^gemini-|^claude-/i, "");
          return (
            <button
              key={t.id}
              onClick={() =>
                appActions.openSubagentTab(t, {
                  fromList: true,
                  listScrollTop: listRef.current?.scrollTop ?? 0,
                })
              }
            >
              <span data-status={t.status}>
                <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} />
              </span>
              <div>
                <strong className="truncate">{t.title}</strong>
                <small className="truncate">
                  {shortModel} · {info.text}
                </small>
              </div>
              <div className="child-meta">
                <span>
                  {t.status === "running" ? (
                    <Md3eLoader size={12} />
                  ) : info.durationMs != null ? (
                    formatDurationCompact(info.durationMs)
                  ) : (
                    ""
                  )}
                </span>
                <time className="thread-time">{formatRelativeTime(t.lastMessageAt)}</time>
              </div>
            </button>
          );
        })}
      </div>
      <footer>{footerParts.join(" · ")}</footer>
    </div>
  );
}
function Live({ thread: t }: { thread: Thread }) {
  return (
    <div className="reading live">
      <div className="live-title">
        <button title="返回子代理清單" onClick={() => appActions.openSurface("subagents")}>
          <ArrowLeft />
        </button>
        <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} />
        <button className="truncate" title="複製對話 ID" onClick={() => void copyText(t.id)}>
          {t.title}
        </button>
        <ThreadState thread={t} showIdle />
      </div>
      <TimelineView threadId={t.id} compact />
      <div className="compose-zone">
        <Reply thread={t} />
      </div>
    </div>
  );
}
const DiffSurface: React.FC<{ thread: Thread }> = ({ thread }) => {
  const [files, setFiles] = useState<DiffFileSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [diffs, setDiffs] = useState<Record<string, string>>({});
  const [loadingFile, setLoadingFile] = useState<Record<string, boolean>>({});

  const baseUrl = appActions.getPeerBaseUrl(thread.environmentId);

  const loadList = async () => {
    setLoading(true);
    try {
      const list = await api.getThreadDiff(thread.id, baseUrl);
      setFiles(list);
    } catch (error) {
      appActions.toast(String(error), "error");
      setFiles([]);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadList();
    setExpanded({});
    setDiffs({});
  }, [thread.id]);

  const toggleFile = async (filePath: string) => {
    const nextOpen = !expanded[filePath];
    setExpanded((prev) => ({ ...prev, [filePath]: nextOpen }));
    if (nextOpen && diffs[filePath] === undefined) {
      setLoadingFile((prev) => ({ ...prev, [filePath]: true }));
      try {
        const res = await api.getThreadFileDiff(thread.id, filePath, baseUrl);
        const text = typeof res === "string" ? res : (res.diff ?? "");
        setDiffs((prev) => ({ ...prev, [filePath]: text }));
      } catch (err) {
        setDiffs((prev) => ({
          ...prev,
          [filePath]: err instanceof Error ? err.message : "無法載入變更內容",
        }));
      } finally {
        setLoadingFile((prev) => ({ ...prev, [filePath]: false }));
      }
    }
  };

  const totalAdded = files.reduce((acc, f) => acc + f.added, 0);
  const totalRemoved = files.reduce((acc, f) => acc + f.removed, 0);

  return (
    <div className="flex h-full flex-col">
      <div
        className="flex h-9 shrink-0 items-center justify-between border-b px-3 text-[12px]"
        style={{ borderColor: "var(--border)" }}
      >
        <div className="flex items-center gap-2">
          <span className="font-medium">變更</span>
          <span className="text-[11.5px] tabular-nums" style={{ color: "var(--text-muted)" }}>
            {files.length} 個檔案
          </span>
          {(totalAdded > 0 || totalRemoved > 0) && (
            <span className="inline-flex items-center gap-1 text-[11px] tabular-nums">
              <span style={{ color: "var(--success)" }}>+{formatCompactCount(totalAdded)}</span>
              <span style={{ color: "var(--error)" }}>-{formatCompactCount(totalRemoved)}</span>
            </span>
          )}
        </div>
        <button
          type="button"
          onClick={() => {
            setDiffs({});
            setExpanded({});
            void loadList();
          }}
          className="flex h-7 w-7 items-center justify-center rounded-(--pill) hover:bg-black/5 dark:hover:bg-white/10"
          title="重新整理變更"
        >
          {loading ? <Md3eLoader size={14} /> : <RefreshCw className="h-3.5 w-3.5" />}
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-2 space-y-1">
        {loading && files.length === 0 ? (
          <div className="py-10 text-center">
            <Md3eLoader size={20} contained label="讀取變更檔案中…" />
          </div>
        ) : files.length === 0 ? (
          <div className="py-10 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
            目前沒有 Git 變更
          </div>
        ) : (
          files.map((f) => {
            const isOpen = Boolean(expanded[f.path]);
            const [StatusIcon, statusColor] =
              f.status === "added" || f.status === "untracked"
                ? [SquarePlus, "var(--success)"]
                : f.status === "deleted"
                  ? [SquareMinus, "var(--error)"]
                  : [f.status === "renamed" ? SquareArrowRight : SquareDot, "var(--accent)"];
            return (
              <div key={f.path} className="overflow-hidden rounded-xl">
                <button
                  type="button"
                  onClick={() => void toggleFile(f.path)}
                  className="flex w-full items-center justify-between gap-2 rounded-xl px-2.5 py-2 text-left text-[12.5px] hover:bg-black/5 dark:hover:bg-white/5"
                >
                  <div className="flex min-w-0 items-center gap-1.5">
                    {isOpen ? (
                      <ChevronDown className="h-3.5 w-3.5 shrink-0 opacity-55" />
                    ) : (
                      <ChevronRight className="h-3.5 w-3.5 shrink-0 opacity-55" />
                    )}
                    <StatusIcon className="h-4 w-4 shrink-0" style={{ color: statusColor }} />
                    <span className="truncate text-[12.5px]">{f.path}</span>
                  </div>
                  <span className="shrink-0 space-x-1.5 text-[11.5px] tabular-nums">
                    <span style={{ color: "var(--success)" }}>+{f.added}</span>
                    <span style={{ color: "var(--error)" }}>-{f.removed}</span>
                  </span>
                </button>

                {isOpen && (
                  <div
                    className="mx-1 mb-2 mt-1 overflow-x-auto rounded-2xl font-mono text-[11.5px] leading-[1.6]"
                    style={{
                      background: "var(--code-background)",
                    }}
                  >
                    {loadingFile[f.path] ? (
                      <div className="p-4 text-center">
                        <Md3eLoader size={16} label="載入差異中…" />
                      </div>
                    ) : (
                      (diffs[f.path] || "(無文字差異)").split("\n").map((line, i) => {
                        let bg = "transparent";
                        let color = "var(--code-foreground)";
                        if (line.startsWith("+") && !line.startsWith("+++")) {
                          bg = "rgba(22, 163, 74, 0.13)";
                          color = "var(--text)";
                        } else if (line.startsWith("-") && !line.startsWith("---")) {
                          bg = "rgba(220, 38, 38, 0.13)";
                          color = "var(--text)";
                        } else if (line.startsWith("@@")) {
                          bg = "color-mix(in srgb, var(--accent) 10%, transparent)";
                          color = "var(--accent)";
                        }
                        return (
                          <div
                            key={i}
                            className="min-w-max whitespace-pre px-2.5"
                            style={{ background: bg, color }}
                          >
                            {line || " "}
                          </div>
                        );
                      })
                    )}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
};

/** Files tree browser + code/markdown/image preview. */
const FilesSurface: React.FC<{ thread: Thread }> = ({ thread }) => {
  const baseUrl = appActions.getPeerBaseUrl(thread.environmentId);
  const [tree, setTree] = useState<Record<string, FileEntry[]>>({});
  const [expandedDirs, setExpandedDirs] = useState<Record<string, boolean>>({});
  const { preview, openGallery } = useImagePreview();
  const files = useFileMenu(thread.id, openGallery, true);

  const loadDir = async (dir: string) => {
    try {
      const entries = await api.listThreadFiles(thread.id, dir, baseUrl);
      const sorted = [...entries].sort((a, b) => {
        if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1;
        return a.name.localeCompare(b.name);
      });
      setTree((prev) => ({ ...prev, [dir]: sorted }));
    } catch (error) {
      appActions.toast(String(error), "error");
      setTree((prev) => ({ ...prev, [dir]: [] }));
    }
  };

  useEffect(() => {
    setTree({});
    setExpandedDirs({});
    void loadDir("");
  }, [thread.id]);

  const toggleDir = async (dirPath: string) => {
    const next = !expandedDirs[dirPath];
    setExpandedDirs((prev) => ({ ...prev, [dirPath]: next }));
    if (next && !tree[dirPath]) {
      await loadDir(dirPath);
    }
  };

  const renderNodes = (dir: string, depth: number): React.ReactNode => {
    const entries = tree[dir] ?? [];
    return entries.map((entry) => {
      const isOpen = Boolean(expandedDirs[entry.path]);

      return (
        <div key={entry.path}>
          <button
            type="button"
            data-file={entry.isDirectory ? undefined : entry.path}
            onClick={() => entry.isDirectory && void toggleDir(entry.path)}
            className="flex w-full items-center gap-2 rounded-xl py-1.5 pr-2.5 text-left text-[12.5px] hover:bg-black/5 dark:hover:bg-white/5"
            style={{
              paddingLeft: `${depth * 16 + 10}px`,
              color: "var(--text)",
            }}
          >
            {entry.isDirectory ? (
              isOpen ? (
                <FolderOpen className="h-3.5 w-3.5 shrink-0 opacity-70" />
              ) : (
                <Folder className="h-3.5 w-3.5 shrink-0 opacity-70" />
              )
            ) : (
              <FileIcon name={entry.name} className="h-3.5 w-3.5 opacity-70" />
            )}
            <span className="truncate">{entry.name}</span>
          </button>
          {entry.isDirectory && isOpen && renderNodes(entry.path, depth + 1)}
        </div>
      );
    });
  };

  return (
    <div className="h-full overflow-y-auto p-2" {...files.handlers}>
      {files.menu}{preview}
      <div>
        {(tree[""] ?? []).length === 0 ? (
          <div className="py-8 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
            {tree[""] ? "空資料夾" : <Md3eLoader size={18} contained label="讀取資料夾中…" />}
          </div>
        ) : (
          renderNodes("", 0)
        )}
      </div>
    </div>
  );
};

const panels = [
  ["files", "檔案", "F", Files],
  ["diff", "變更", "D", FileDiff],
  ["tasks", "背景作業", "B", Activity],
  ["subagents", "子代理", "A", Bot],
] as const;

function Launcher() {
  const { settingsOpen, usageOpen } = useAppStore();
  useEffect(() => {
    if (settingsOpen || usageOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || e.isComposing) return;
      const at = e.target;
      if (at instanceof HTMLElement && (at.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(at.tagName))) return;
      const panel = panels.find(([, , key]) => key.toLowerCase() === e.key.toLowerCase());
      if (!panel) return;
      e.preventDefault();
      appActions.openSurface(panel[0]);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [settingsOpen, usageOpen]);
  return (
    <div className="launch">
      <h3>開啟面板</h3>
      {panels.map(([kind, title, key, Icon]) => (
        <button key={kind} aria-keyshortcuts={key} onClick={() => appActions.openSurface(kind)}>
          <Icon />
          {title}
          <kbd>{key}</kbd>
        </button>
      ))}
    </div>
  );
}

export function SurfaceDrawer({ isMobileSheet = false }: { isMobileSheet?: boolean }) {
  const {
    surfaceTabs,
    activeSurfaceTabId,
    activeThreadId,
    threads,
    surfaceExpanded,
    previewOpenedFromSurface,
    mobileSubagentStack,
  } = useAppStore();
  const activeMobileSubagentId = isMobileSheet
    ? mobileSubagentStack[mobileSubagentStack.length - 1]?.threadId
    : undefined;
  const parent = threads.find((x) => x.id === (activeMobileSubagentId ?? activeThreadId));
  const tab = surfaceTabs.find((x) => x.id === activeSurfaceTabId);
  const child = threads.find((x) => tab?.kind === "subagent" && x.id === tab.threadId);
  const [mobileKind, setMobileKind] = useState<"files" | "diff" | "tasks" | "subagents">("files");

  useEffect(() => {
    if (!isMobileSheet) return;
    if (tab && tab.kind !== "subagent" && tab.kind !== "preview") {
      setMobileKind(tab.kind);
    } else if (!tab && parent) {
      setMobileKind(parent.diffAdded || parent.diffRemoved ? "diff" : "files");
    }
  }, [isMobileSheet, tab?.id, tab?.kind, parent?.id]);

  const effectiveKind = isMobileSheet
    ? tab?.kind === "preview" ? "preview" : tab?.kind === "subagent" ? "subagents" : tab?.kind ?? mobileKind
    : tab?.kind ?? null;

  return (
    <section className={isMobileSheet ? "surface surface-mobile" : "surface"}>
      {isMobileSheet ? (
        effectiveKind === "preview" ? null : (
        <header className="m-surface-bar">
            <div className="m-surface-tabs" role="tablist" aria-label="工作面板">
              {panels.map(([kind, title, , Icon]) => {
                const active = effectiveKind === kind;
                return (
                  <button
                    key={kind}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    onClick={() => {
                      setMobileKind(kind);
                      appActions.openSurface(kind);
                    }}
                  >
                    <Icon className="h-3.5 w-3.5 shrink-0" />
                    <span>{title}</span>
                  </button>
                );
              })}
            </div>
          <button
            type="button"
            className="m-surface-close"
            title="關閉面板"
            aria-label="關閉面板"
            onClick={appActions.closeMobilePreview}
          >
            <X className="h-4 w-4" />
          </button>
        </header>
        )
      ) : (
        <header className="bar">
          <div className="tabs">
            {surfaceTabs.map((t) => (
              <div
                key={t.id}
                aria-current={tab === t}
                onMouseDown={(e) => {
                  if (e.button === 1) e.preventDefault();
                }}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    e.preventDefault();
                    appActions.closeSurfaceTab(t.id);
                  }
                }}
              >
                <button onClick={() => appActions.setActiveSurfaceTab(t.id)}>
                  {t.kind === "tasks" ? <Activity /> : t.kind === "diff" ? <FileDiff /> : t.kind === "preview" ? <FileIcon name={t.title} /> : t.kind === "files" ? <Files /> : <Bot />}
                  <span className="truncate">
                    {t.kind === "files"
                      ? "檔案"
                      : t.kind === "diff"
                        ? "變更"
                        : t.kind === "subagents"
                          ? "子代理"
                          : t.title}
                  </span>
                </button>
                <button title="關閉分頁" onClick={() => appActions.closeSurfaceTab(t.id)}>
                  <X />
                </button>
              </div>
            ))}
          </div>
          <button title="開啟面板" onClick={() => appActions.setActiveSurfaceTab("")}>
            <Plus />
          </button>
          <i className="grow" />
          <button className="expand" title="切換面板大小" onClick={appActions.toggleSurfaceExpanded}>
            {surfaceExpanded ? <Minimize2 /> : <Maximize2 />}
          </button>
          <button
            aria-pressed
            title="關閉面板"
            onClick={appActions.toggleSurface}
          >
            <PanelRight />
          </button>
        </header>
      )}
      {tab?.kind === "preview" ? (
        <FilePreview
          key={JSON.stringify([tab.file.threadId, tab.file.eventId, tab.file.path, tab.file.line, tab.file.endLine, tab.file.src])}
          file={tab.file}
          gallery={tab.gallery}
          index={tab.index}
          onBack={
            isMobileSheet && parent
              ? previewOpenedFromSurface
                ? () => appActions.openSurface(mobileKind)
                : appActions.closeMobilePreview
              : undefined
          }
          onClose={isMobileSheet ? appActions.closeMobilePreview : undefined}
        />
      ) : !parent ? (
        <p className="empty">請先選擇對話</p>
      ) : !effectiveKind ? (
        <Launcher />
      ) : effectiveKind === "tasks" ? (
        <div className="min-h-0 flex-1 overflow-auto p-3" key={parent.id}>
          <TaskList threadId={parent.id} />
        </div>
      ) : effectiveKind === "subagents" ? (
        <Subagents parent={parent} />
      ) : effectiveKind === "subagent" ? (
        child ? (
          <Live thread={child} key={child.id} />
        ) : null
      ) : (
        <div className="min-h-0 flex-1" key={parent.id}>
          {effectiveKind === "files" ? <FilesSurface thread={parent} /> : <DiffSurface thread={parent} />}
        </div>
      )}
    </section>
  );
}
