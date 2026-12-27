import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  FileCode2,
  FileDiff,
  Folder,
  FolderOpen,
  GitBranch,
  Maximize2,
  Minimize2,
  Plus,
  RefreshCw,
  Square,
  X,
} from "lucide-react";
import type { DiffFileSummary, FileEntry, Thread } from "@tavcode/shared";
import { api, type FileContentResponse } from "../lib/api";
import {
  copyText,
  fileLanguageHint,
  formatCompactCount,
  formatDuration,
  formatRelativeTime,
  isImagePath,
  isMarkdownPath,
} from "../lib/format";
import { renderMarkdown } from "../lib/markdown";
import { appActions, useAppStore, useThreadEvents } from "../store/useAppStore";
import { Composer } from "./Composer";
import { ProviderBadgeIcon } from "./ProviderIcons";
import { TimelineView } from "./TimelineView";

/** Subagents list tab matching screenshot 4. */
const SubagentsSurface: React.FC<{ parentThread: Thread }> = ({ parentThread }) => {
  const { threads } = useAppStore();
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const subagents = useMemo(
    () =>
      threads
        .filter((t) => t.parentThreadId === parentThread.id)
        .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt)),
    [threads, parentThread.id]
  );

  const workingCount = subagents.filter(
    (s) => s.status === "running" || s.status === "waiting_subagent" || s.status === "needs_approval"
  ).length;
  const doneCount = subagents.length - workingCount;

  return (
    <div className="flex h-full flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2">
        {subagents.length === 0 ? (
          <div className="px-4 py-12 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
            此對話尚未派發任何 Subagent
          </div>
        ) : (
          <div className="flex flex-col gap-1">
            {subagents.map((sub) => {
              const isWorking =
                sub.status === "running" ||
                sub.status === "waiting_subagent" ||
                sub.status === "needs_approval";
              return (
                <div
                  key={sub.id}
                  onClick={() => appActions.openSubagentTab(sub)}
                  className="group flex cursor-pointer items-start gap-2.5 rounded-xl px-2.5 py-2.5 transition-colors hover:bg-black/5 dark:hover:bg-white/5"
                >
                  <div className="mt-0.5 shrink-0">
                    <ProviderBadgeIcon
                      driver={sub.providerDriver}
                      badge={sub.providerBadge}
                      size={16}
                    />
                  </div>

                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-[13px] font-medium" style={{ color: "var(--text)" }}>
                        {sub.title || sub.id}
                      </span>
                      <div className="flex shrink-0 items-center gap-1.5 text-[11px] tabular-nums">
                        {isWorking ? (
                          <span style={{ color: "var(--accent)" }}>
                            Running · {formatDuration(Date.now() - Date.parse(sub.createdAt))}
                          </span>
                        ) : sub.status === "error" ? (
                          <span style={{ color: "var(--error)" }}>Error</span>
                        ) : (
                          <span style={{ color: "var(--text-muted)" }}>
                            {formatRelativeTime(sub.updatedAt)}
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            void copyText(sub.id).then((ok) => {
                              if (ok) {
                                setCopiedId(sub.id);
                                appActions.toast(`已複製 ${sub.id}`, "success");
                                window.setTimeout(() => setCopiedId(null), 1500);
                              }
                            });
                          }}
                          className="hidden rounded p-0.5 opacity-70 hover:opacity-100 group-hover:inline-flex"
                          title={`複製 ${sub.id}`}
                        >
                          {copiedId === sub.id ? (
                            <Check className="h-3 w-3" style={{ color: "var(--success)" }} />
                          ) : (
                            <Copy className="h-3 w-3" />
                          )}
                        </button>
                      </div>
                    </div>

                    <div
                      className="flex flex-wrap items-center gap-1.5 text-[11.5px]"
                      style={{ color: "var(--text-muted)" }}
                    >
                      <span className="truncate">{sub.model}</span>
                      {sub.branch && (
                        <>
                          <span>·</span>
                          <span className="inline-flex items-center gap-0.5 truncate font-mono text-[11px]">
                            <GitBranch className="h-3 w-3" />
                            {sub.branch}
                          </span>
                        </>
                      )}
                      {(sub.diffAdded > 0 || sub.diffRemoved > 0) && (
                        <span className="inline-flex items-center gap-1 font-mono text-[10.5px] tabular-nums">
                          <span style={{ color: "var(--success)" }}>+{formatCompactCount(sub.diffAdded)}</span>
                          <span style={{ color: "var(--error)" }}>-{formatCompactCount(sub.diffRemoved)}</span>
                        </span>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <div
        className="flex h-8 shrink-0 items-center justify-between border-t px-3 text-[11px] tabular-nums"
        style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
      >
        <span>
          {workingCount} working · {doneCount} done · {subagents.length} subagents
        </span>
      </div>
    </div>
  );
};

/** Live streaming subagent thread tab with direct reply composer. */
const LiveSubagentSurface: React.FC<{ threadId: string }> = ({ threadId }) => {
  const { threads } = useAppStore();
  const thread = threads.find((t) => t.id === threadId) ?? null;
  const { events, loading } = useThreadEvents(threadId);
  const [copied, setCopied] = useState(false);

  if (!thread) {
    return (
      <div className="flex h-full items-center justify-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
        找不到該 Subagent ({threadId})
      </div>
    );
  }

  const isRunning = thread.status === "running" || thread.status === "waiting_subagent";

  return (
    <div className="flex h-full flex-col">
      <div
        className="flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2 text-[12px]"
        style={{ borderColor: "var(--border)" }}
      >
        <div className="flex min-w-0 items-center gap-2">
          <ProviderBadgeIcon driver={thread.providerDriver} badge={thread.providerBadge} size={14} />
          <span className="truncate font-medium">{thread.model}</span>
          {isRunning && (
            <span className="inline-flex items-center gap-1 text-[11px]" style={{ color: "var(--accent)" }}>
              <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-current" />
              執行中
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            onClick={() => {
              void copyText(thread.id).then((ok) => {
                if (ok) {
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1400);
                }
              });
            }}
            className="inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-mono text-[10.5px] hover:bg-black/5 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)", color: copied ? "var(--success)" : "var(--text-muted)" }}
            title="複製 Thread ID"
          >
            {copied ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
            {thread.id}
          </button>
          {isRunning && (
            <button
              type="button"
              onClick={() => void appActions.stopThread(thread.id)}
              className="flex h-6 w-6 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              style={{ color: "var(--error)" }}
              title="停止 Subagent"
            >
              <Square className="h-3 w-3 fill-current" />
            </button>
          )}
        </div>
      </div>

      <TimelineView threadId={thread.id} events={events} loading={loading} compact />

      <div className="shrink-0 border-t p-2.5" style={{ borderColor: "var(--border)" }}>
        <Composer
          compact
          placeholder={`回覆 ${thread.title || thread.id}…`}
          isRunning={isRunning}
          onStop={() => void appActions.stopThread(thread.id)}
          providerInstanceId={thread.providerInstanceId}
          model={thread.model}
          thinkingLevel={thread.thinkingLevel}
          runtimeMode={thread.runtimeMode}
          onModelChange={(patch) => void appActions.updateThreadModel(thread.id, patch)}
          onSubmit={async ({ content, attachments, mode }) =>
            appActions.sendMessage(thread.id, content, { attachments, mode })
          }
        />
      </div>
    </div>
  );
};

/** Diff surface matching screenshot 8 with expandable unified diff lines. */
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
    } catch {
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
        const text = typeof res === "string" ? res : res.diff ?? "";
        setDiffs((prev) => ({ ...prev, [filePath]: text }));
      } catch (err) {
        setDiffs((prev) => ({
          ...prev,
          [filePath]: err instanceof Error ? err.message : "無法載入 diff",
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
          <span className="font-medium">Changes</span>
          <span className="text-[11.5px] tabular-nums" style={{ color: "var(--text-muted)" }}>
            {files.length} files
          </span>
          {(totalAdded > 0 || totalRemoved > 0) && (
            <span className="inline-flex items-center gap-1 font-mono text-[11px] tabular-nums">
              <span style={{ color: "var(--success)" }}>+{formatCompactCount(totalAdded)}</span>
              <span style={{ color: "var(--error)" }}>-{formatCompactCount(totalRemoved)}</span>
            </span>
          )}
        </div>
        <button
          type="button"
          onClick={() => void loadList()}
          className="flex h-6 w-6 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
          title="重新整理 Diff"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-1.5">
        {loading && files.length === 0 ? (
          <div className="py-10 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
            讀取變更檔案中…
          </div>
        ) : files.length === 0 ? (
          <div className="py-10 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
            目前沒有 Git 變更
          </div>
        ) : (
          files.map((f) => {
            const isOpen = Boolean(expanded[f.path]);
            const statusColor =
              f.status === "added" || f.status === "untracked"
                ? "var(--success)"
                : f.status === "deleted"
                  ? "var(--error)"
                  : "var(--accent)";
            return (
              <div key={f.path} className="mb-0.5 overflow-hidden rounded-lg">
                <button
                  type="button"
                  onClick={() => void toggleFile(f.path)}
                  className="flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-[12px] hover:bg-black/5 dark:hover:bg-white/5"
                >
                  <div className="flex min-w-0 items-center gap-1.5">
                    {isOpen ? (
                      <ChevronDown className="h-3.5 w-3.5 shrink-0 opacity-55" />
                    ) : (
                      <ChevronRight className="h-3.5 w-3.5 shrink-0 opacity-55" />
                    )}
                    <span
                      className="h-2 w-2 shrink-0 rounded-full"
                      style={{ background: statusColor }}
                    />
                    <span className="truncate font-mono text-[11.5px]">{f.path}</span>
                  </div>
                  <span className="shrink-0 space-x-1.5 font-mono text-[11px] tabular-nums">
                    <span style={{ color: "var(--success)" }}>+{f.added}</span>
                    <span style={{ color: "var(--error)" }}>-{f.removed}</span>
                  </span>
                </button>

                {isOpen && (
                  <div
                    className="mx-1 mb-2 mt-0.5 overflow-x-auto rounded-lg border font-mono text-[11px] leading-[1.55]"
                    style={{
                      background: "var(--code-background)",
                      borderColor: "var(--border)",
                    }}
                  >
                    {loadingFile[f.path] ? (
                      <div className="p-3 text-center" style={{ color: "var(--text-muted)" }}>
                        載入中…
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
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<FileContentResponse | null>(null);
  const [loadingPreview, setLoadingPreview] = useState(false);

  const loadDir = async (dir: string) => {
    try {
      const entries = await api.listThreadFiles(thread.id, dir, baseUrl);
      const sorted = [...entries].sort((a, b) => {
        if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1;
        return a.name.localeCompare(b.name);
      });
      setTree((prev) => ({ ...prev, [dir]: sorted }));
    } catch {
      setTree((prev) => ({ ...prev, [dir]: [] }));
    }
  };

  useEffect(() => {
    setTree({});
    setExpandedDirs({});
    setSelectedPath(null);
    setPreview(null);
    void loadDir("");
  }, [thread.id]);

  const toggleDir = async (dirPath: string) => {
    const next = !expandedDirs[dirPath];
    setExpandedDirs((prev) => ({ ...prev, [dirPath]: next }));
    if (next && !tree[dirPath]) {
      await loadDir(dirPath);
    }
  };

  const openFile = async (filePath: string) => {
    setSelectedPath(filePath);
    setLoadingPreview(true);
    try {
      const data = await api.readThreadFile(thread.id, filePath, baseUrl);
      setPreview(data);
    } catch (err) {
      setPreview({
        path: filePath,
        content: err instanceof Error ? err.message : "無法讀取檔案",
      });
    } finally {
      setLoadingPreview(false);
    }
  };

  const renderNodes = (dir: string, depth: number): React.ReactNode => {
    const entries = tree[dir] ?? [];
    return entries.map((entry) => {
      const isOpen = Boolean(expandedDirs[entry.path]);
      const isSelected = selectedPath === entry.path;
      return (
        <div key={entry.path}>
          <button
            type="button"
            onClick={() => (entry.isDirectory ? void toggleDir(entry.path) : void openFile(entry.path))}
            className="flex w-full items-center gap-1.5 rounded-lg py-1 pr-2 text-left text-[12px] hover:bg-black/5 dark:hover:bg-white/5"
            style={{
              paddingLeft: `${depth * 14 + 8}px`,
              background: isSelected ? "var(--accent-surface)" : undefined,
              color: isSelected ? "var(--accent-surface-foreground)" : "var(--text)",
            }}
          >
            {entry.isDirectory ? (
              isOpen ? (
                <FolderOpen className="h-3.5 w-3.5 shrink-0 opacity-70" />
              ) : (
                <Folder className="h-3.5 w-3.5 shrink-0 opacity-70" />
              )
            ) : (
              <FileCode2 className="h-3.5 w-3.5 shrink-0 opacity-55" />
            )}
            <span className="truncate">{entry.name}</span>
          </button>
          {entry.isDirectory && isOpen && renderNodes(entry.path, depth + 1)}
        </div>
      );
    });
  };

  return (
    <div className="flex h-full flex-col">
      <div className="max-h-[45%] min-h-[140px] overflow-y-auto border-b p-1.5" style={{ borderColor: "var(--border)" }}>
        {(tree[""] ?? []).length === 0 ? (
          <div className="py-8 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
            載入檔案樹中…
          </div>
        ) : (
          renderNodes("", 0)
        )}
      </div>

      <div className="flex min-h-0 flex-1 flex-col">
        {selectedPath && (
          <div
            className="flex h-8 shrink-0 items-center justify-between border-b px-3 text-[11px]"
            style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
          >
            <span className="truncate font-mono">{selectedPath}</span>
            <span>{fileLanguageHint(selectedPath)}</span>
          </div>
        )}

        <div className="min-h-0 flex-1 overflow-auto p-3">
          {!selectedPath ? (
            <div className="py-10 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
              點選檔案以預覽內容
            </div>
          ) : loadingPreview ? (
            <div className="py-10 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
              讀取中…
            </div>
          ) : preview?.dataUrl || (preview?.encoding === "base64" && isImagePath(selectedPath)) ? (
            <img
              src={preview.dataUrl || `data:${preview.mimeType || "image/png"};base64,${preview.content}`}
              alt={selectedPath}
              className="max-h-full max-w-full rounded-lg border object-contain"
              style={{ borderColor: "var(--border)" }}
            />
          ) : isMarkdownPath(selectedPath) ? (
            <div
              className="chat-markdown"
              dangerouslySetInnerHTML={{ __html: renderMarkdown(preview?.content || "") }}
            />
          ) : (
            <pre
              className="whitespace-pre font-mono text-[11.5px] leading-[1.55]"
              style={{ color: "var(--code-foreground)" }}
            >
              {preview?.content ?? ""}
            </pre>
          )}
        </div>
      </div>
    </div>
  );
};

export const SurfaceDrawer: React.FC = () => {
  const {
    threads,
    activeThreadId,
    surfaceTabs,
    activeSurfaceTabId,
    surfaceExpanded,
  } = useAppStore();

  const [menuOpen, setMenuOpen] = useState(false);

  const activeThread = useMemo(
    () => threads.find((t) => t.id === activeThreadId) ?? null,
    [threads, activeThreadId]
  );

  const activeTab = useMemo(
    () => surfaceTabs.find((t) => t.id === activeSurfaceTabId) ?? null,
    [surfaceTabs, activeSurfaceTabId]
  );

  const openMenuItems = [
    { kind: "subagents" as const, label: "Subagents", shortcut: "A", icon: GitBranch },
    { kind: "diff" as const, label: "Diff", shortcut: "D", icon: FileDiff },
    { kind: "files" as const, label: "Files", shortcut: "F", icon: FileCode2 },
  ];

  return (
    <aside
      data-slot="sidebar"
      data-side="right"
      className={`flex h-full flex-col border-l ${surfaceExpanded ? "w-full" : "w-full"}`}
      style={{
        background: "var(--surface)",
        borderColor: "var(--border)",
        color: "var(--text)",
      }}
    >
      {/* Tab bar */}
      <div
        className="relative flex h-11 shrink-0 items-center justify-between gap-1 border-b px-2"
        style={{ borderColor: "var(--border)" }}
      >
        <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
          {surfaceTabs.map((tab) => {
            const isActive = tab.id === activeSurfaceTabId;
            return (
              <div
                key={tab.id}
                onClick={() => appActions.setActiveSurfaceTab(tab.id)}
                className="group flex h-7 max-w-[160px] shrink-0 cursor-pointer items-center gap-1.5 rounded-lg px-2 text-[12px] transition-colors"
                style={{
                  background: isActive ? "var(--secondary)" : "transparent",
                  color: isActive ? "var(--text)" : "var(--text-muted)",
                  fontWeight: isActive ? 550 : 450,
                }}
              >
                {tab.kind === "subagents" && <GitBranch className="h-3.5 w-3.5 shrink-0" />}
                {tab.kind === "diff" && <FileDiff className="h-3.5 w-3.5 shrink-0" />}
                {tab.kind === "files" && <FileCode2 className="h-3.5 w-3.5 shrink-0" />}
                {tab.kind === "subagent" && (
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: "var(--accent)" }} />
                )}
                <span className="truncate">{tab.title}</span>
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    appActions.closeSurfaceTab(tab.id);
                  }}
                  className="rounded p-0.5 opacity-60 hover:bg-black/10 hover:opacity-100 dark:hover:bg-white/10"
                  aria-label="關閉分頁"
                >
                  <X className="h-3 w-3" />
                </button>
              </div>
            );
          })}

          <button
            type="button"
            data-slot="button"
            onClick={() => setMenuOpen((v) => !v)}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: "var(--text-muted)" }}
            title="開啟面板"
            aria-label="開啟面板"
          >
            <Plus className="h-4 w-4" />
          </button>
        </div>

        <div className="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            data-slot="button"
            onClick={() => appActions.toggleSurfaceExpanded()}
            className="hidden h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10 lg:flex"
            style={{ color: "var(--text-muted)" }}
            title={surfaceExpanded ? "縮小" : "放大"}
          >
            {surfaceExpanded ? (
              <Minimize2 className="h-3.5 w-3.5" />
            ) : (
              <Maximize2 className="h-3.5 w-3.5" />
            )}
          </button>
          <button
            type="button"
            data-slot="button"
            onClick={() => appActions.setSurfaceOpen(false)}
            className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: "var(--text-muted)" }}
            title="關閉面板"
            aria-label="關閉面板"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {menuOpen && (
          <div
            data-slot="menu-popup"
            className="absolute left-2 top-10 z-50 w-48 rounded-2xl border p-1.5 shadow-xl"
            style={{
              background: "var(--surface-overlay)",
              borderColor: "var(--border)",
            }}
          >
            <div className="px-2 py-1 text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
              Open a surface
            </div>
            {openMenuItems.map((item) => {
              const Icon = item.icon;
              return (
                <button
                  key={item.kind}
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    appActions.openSurface(item.kind);
                    setMenuOpen(false);
                  }}
                  className="flex w-full items-center justify-between rounded-xl px-2.5 py-2 text-[12.5px] hover:bg-black/5 dark:hover:bg-white/5"
                >
                  <span className="flex items-center gap-2">
                    <Icon className="h-4 w-4 opacity-70" />
                    {item.label}
                  </span>
                  <kbd
                    className="rounded border px-1.5 py-0.5 font-mono text-[10px]"
                    style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
                  >
                    {item.shortcut}
                  </kbd>
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* Surface body */}
      <div className="min-h-0 flex-1 overflow-hidden" onClick={() => menuOpen && setMenuOpen(false)}>
        {!activeTab ? (
          <div className="flex h-full flex-col items-center justify-center p-6">
            <div className="mb-3 text-[13px] font-medium" style={{ color: "var(--text)" }}>
              Open a surface
            </div>
            <div className="flex w-full max-w-[240px] flex-col gap-1">
              {openMenuItems.map((item) => {
                const Icon = item.icon;
                return (
                  <button
                    key={item.kind}
                    type="button"
                    onClick={() => appActions.openSurface(item.kind)}
                    className="flex items-center justify-between rounded-xl px-3 py-2.5 text-[13px] hover:bg-black/5 dark:hover:bg-white/5"
                  >
                    <span className="flex items-center gap-2.5">
                      <Icon className="h-4 w-4 opacity-70" />
                      {item.label}
                    </span>
                    <kbd
                      className="rounded border px-1.5 py-0.5 font-mono text-[10px]"
                      style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
                    >
                      {item.shortcut}
                    </kbd>
                  </button>
                );
              })}
            </div>
          </div>
        ) : activeTab.kind === "subagent" ? (
          <LiveSubagentSurface threadId={activeTab.threadId} />
        ) : !activeThread ? (
          <div className="flex h-full items-center justify-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
            請先選擇一個對話
          </div>
        ) : activeTab.kind === "subagents" ? (
          <SubagentsSurface parentThread={activeThread} />
        ) : activeTab.kind === "diff" ? (
          <DiffSurface thread={activeThread} />
        ) : (
          <FilesSurface thread={activeThread} />
        )}
      </div>
    </aside>
  );
};
