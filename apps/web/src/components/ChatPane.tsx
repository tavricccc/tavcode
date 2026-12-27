import React, { useEffect, useMemo, useState } from "react";
import {
  Check,
  Copy,
  FolderOpen,
  GitBranch,
  Info,
  Menu,
  PanelRight,
  Plus,
} from "lucide-react";
import { appActions, useAppStore, useThreadEvents } from "../store/useAppStore";
import { copyText, formatDuration, monogramTone } from "../lib/format";
import { Composer } from "./Composer";
import { ContextCard } from "./ContextCard";
import { TimelineView } from "./TimelineView";

interface ChatPaneProps {
  onOpenMobileSidebar?: () => void;
}

export const ChatPane: React.FC<ChatPaneProps> = ({ onOpenMobileSidebar }) => {
  const {
    threads,
    activeThreadId,
    draftSelection,
    newThreadCwd,
    contextCardOpen,
    surfaceOpen,
    connectionState,
    error,
  } = useAppStore();

  const activeThread = useMemo(
    () => threads.find((t) => t.id === activeThreadId) ?? null,
    [threads, activeThreadId]
  );

  const { events, loading } = useThreadEvents(activeThread?.id);
  const [copiedId, setCopiedId] = useState(false);
  const [isolation, setIsolation] = useState<"shared" | "worktree">("shared");
  const [tick, setTick] = useState(() => Date.now());

  const activeChildren = useMemo(
    () =>
      activeThread
        ? threads.filter(
            (t) =>
              t.parentThreadId === activeThread.id &&
              (t.status === "running" ||
                t.status === "waiting_subagent" ||
                t.status === "needs_approval")
          )
        : [],
    [threads, activeThread]
  );

  const isWaitingSubagent =
    activeThread?.status === "waiting_subagent" || activeChildren.length > 0;
  const isRunning =
    activeThread?.status === "running" ||
    activeThread?.status === "waiting_subagent";

  useEffect(() => {
    if (!isWaitingSubagent) return;
    const timer = window.setInterval(() => setTick(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [isWaitingSubagent]);

  const handleCopyActiveId = async () => {
    if (!activeThread) return;
    const ok = await copyText(activeThread.id);
    if (ok) {
      setCopiedId(true);
      appActions.toast(`已複製 ${activeThread.id}`, "success");
      window.setTimeout(() => setCopiedId(false), 1600);
    }
  };

  // New Thread / Empty view
  if (!activeThread) {
    return (
      <section
        data-workspace-area="conversation"
        data-chat-workspace-drop-target=""
        className="relative flex h-full min-w-0 flex-1 flex-col"
        style={{ background: "var(--canvas)" }}
      >
        {/* Minimal header */}
        <header
          data-chat-header=""
          className="flex h-11 shrink-0 items-center justify-between border-b px-3"
          style={{ borderColor: "transparent" }}
        >
          <div className="flex items-center gap-2">
            {onOpenMobileSidebar && (
              <button
                type="button"
                data-slot="button"
                onClick={onOpenMobileSidebar}
                className="flex h-8 w-8 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
                aria-label="開啟側邊欄"
              >
                <Menu className="h-4 w-4" />
              </button>
            )}
            <span className="text-[13px] font-medium" style={{ color: "var(--text-muted)" }}>
              新對話
            </span>
          </div>

          <button
            type="button"
            data-slot="button"
            onClick={() => appActions.toggleSurface()}
            className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: "var(--text-muted)" }}
            title="切換右側面板"
            aria-label="切換右側面板"
          >
            <PanelRight className="h-4 w-4" />
          </button>
        </header>

        <div className="flex flex-1 flex-col items-center justify-center px-4 pb-10">
          <div className="w-full max-w-[720px] space-y-5">
            <div className="space-y-1 text-center">
              <h1 className="text-[22px] font-semibold tracking-tight" style={{ color: "var(--text)" }}>
                開始一個新對話
              </h1>
              {error && (
                <p className="text-[12px]" style={{ color: "var(--error)" }}>
                  {connectionState === "disconnected" ? "尚未連線至 daemon (127.0.0.1:4380)" : error}
                </p>
              )}
            </div>

            {/* Working directory + checkout mode bar */}
            <div className="flex flex-wrap items-center gap-2">
              <div
                className="flex h-9 min-w-[220px] flex-1 items-center gap-2 rounded-full border px-3.5"
                style={{ background: "var(--surface)", borderColor: "var(--border)" }}
              >
                <FolderOpen className="h-4 w-4 shrink-0 opacity-60" />
                <input
                  type="text"
                  value={newThreadCwd}
                  onChange={(e) => appActions.setNewThreadCwd(e.target.value)}
                  placeholder="工作目錄路徑，例如 C:\Users\tav\projects\tavcode"
                  className="w-full min-w-0 bg-transparent font-mono text-[12px] outline-none"
                  style={{ color: "var(--text)" }}
                />
              </div>

              <div
                className="inline-flex h-9 items-center rounded-full border p-0.5 text-[12px]"
                style={{ background: "var(--surface)", borderColor: "var(--border)" }}
              >
                <button
                  type="button"
                  onClick={() => setIsolation("shared")}
                  className="h-7 rounded-full px-3 font-medium transition-colors"
                  style={{
                    background: isolation === "shared" ? "var(--secondary)" : "transparent",
                    color: isolation === "shared" ? "var(--text)" : "var(--text-muted)",
                  }}
                >
                  Local
                </button>
                <button
                  type="button"
                  onClick={() => setIsolation("worktree")}
                  className="flex h-7 items-center gap-1 rounded-full px-3 font-medium transition-colors"
                  style={{
                    background: isolation === "worktree" ? "var(--secondary)" : "transparent",
                    color: isolation === "worktree" ? "var(--text)" : "var(--text-muted)",
                  }}
                >
                  <GitBranch className="h-3.5 w-3.5" />
                  Worktree
                </button>
              </div>
            </div>

            <div className="pt-8">
              <Composer
                placeholder="描述你要執行的任務… 使用 @ 引用既有對話 (thr_...)"
                providerInstanceId={draftSelection.providerInstanceId}
                model={draftSelection.model}
                thinkingLevel={draftSelection.thinkingLevel}
                runtimeMode={draftSelection.runtimeMode}
                onModelChange={(patch) => appActions.setDraftSelection(patch)}
                onSubmit={async ({ content, attachments }) => {
                  const created = await appActions.createThreadAndSend({
                    cwd: newThreadCwd,
                    prompt: content,
                    isolation,
                    attachments,
                  });
                  return Boolean(created);
                }}
              />
            </div>
          </div>
        </div>
      </section>
    );
  }

  const monogram = (activeThread.projectMonogram || activeThread.projectName?.slice(0, 2) || "NO")
    .slice(0, 2)
    .toUpperCase();
  const tone = activeThread.projectName
    ? monogramTone(monogram)
    : { bg: "var(--muted)", fg: "var(--text-muted)" };

  const primaryChild = activeChildren[0] ?? null;
  const waitingSince = primaryChild ? Date.parse(primaryChild.createdAt) : Date.parse(activeThread.updatedAt);

  return (
    <section
      data-workspace-area="conversation"
      data-chat-workspace-drop-target=""
      className="relative flex h-full min-w-0 flex-1 flex-col"
      style={{ background: "var(--canvas)" }}
    >
      {/* Header */}
      <header
        data-chat-header=""
        className="flex h-11 shrink-0 items-center justify-between gap-2 px-3"
      >
        <div className="flex min-w-0 items-center gap-2">
          {onOpenMobileSidebar && (
            <button
              type="button"
              data-slot="button"
              onClick={onOpenMobileSidebar}
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              aria-label="開啟側邊欄"
            >
              <Menu className="h-4 w-4" />
            </button>
          )}
          <span
            data-slot="project-monogram"
            className="inline-flex h-4.5 w-4.5 shrink-0 items-center justify-center rounded-[4px] text-[9px] font-bold"
            style={{ background: tone.bg, color: tone.fg }}
          >
            {monogram}
          </span>
          <span className="hidden truncate text-[12.5px] sm:inline" style={{ color: "var(--text-muted)" }}>
            {activeThread.projectName || "No project"}
          </span>
          <span className="hidden text-[12.5px] opacity-40 sm:inline">/</span>
          <span className="truncate text-[13px] font-medium" style={{ color: "var(--text)" }}>
            {activeThread.title || activeThread.id}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            data-slot="button"
            onClick={() => void handleCopyActiveId()}
            className="inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 font-mono text-[11px] hover:bg-black/5 dark:hover:bg-white/10"
            style={{
              borderColor: "var(--border)",
              color: copiedId ? "var(--success)" : "var(--text-muted)",
            }}
            title="複製 Thread ID"
          >
            {copiedId ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
            <span className="hidden sm:inline">{activeThread.id}</span>
          </button>

          <button
            type="button"
            data-slot="button"
            onClick={() => appActions.toggleContextCard()}
            className="hidden h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10 xl:flex"
            style={{
              color: contextCardOpen ? "var(--accent)" : "var(--text-muted)",
            }}
            title="顯示/隱藏資訊卡"
            aria-label="顯示或隱藏資訊卡"
          >
            <Info className="h-4 w-4" />
          </button>

          <button
            type="button"
            data-slot="button"
            onClick={() => {
              if (!surfaceOpen) appActions.setSurfaceOpen(true);
              else appActions.toggleSurface();
            }}
            className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            style={{ color: surfaceOpen ? "var(--accent)" : "var(--text-muted)" }}
            title="開啟右側 Surface 面板"
            aria-label="開啟右側面板"
          >
            {surfaceOpen ? <PanelRight className="h-4 w-4" /> : <Plus className="h-4 w-4" />}
          </button>
        </div>
      </header>

      {/* Main conversation body + optional floating right ContextCard */}
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <TimelineView threadId={activeThread.id} events={events} loading={loading} />

          {/* Waiting on subagent bar + Composer */}
          <div className="shrink-0 px-3 pb-3 pt-1 sm:px-6" style={{ paddingBottom: "calc(12px + var(--safe-bottom))" }}>
            <div className="mx-auto w-full max-w-[760px]">
              {isWaitingSubagent && (
                <div
                  className="mb-2 flex items-center justify-between gap-2 px-2 text-[12px]"
                  style={{ color: "var(--text-muted)" }}
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <span className="h-2 w-2 shrink-0 animate-pulse rounded-full" style={{ background: "var(--warning)" }} />
                    <span className="truncate">
                      Waiting · {primaryChild ? primaryChild.title || primaryChild.id : `${activeChildren.length || activeThread.activeSubagents} subagents`}
                    </span>
                    <span className="shrink-0 tabular-nums opacity-75">
                      {formatDuration(tick - waitingSince)}
                    </span>
                  </div>

                  <div className="flex shrink-0 items-center gap-2.5 font-medium">
                    <button
                      type="button"
                      onClick={() => {
                        if (primaryChild) appActions.openSubagentTab(primaryChild);
                        else appActions.openSurface("subagents");
                      }}
                      className="hover:underline"
                      style={{ color: "var(--text)" }}
                    >
                      Details
                    </button>
                    <button
                      type="button"
                      onClick={() => void appActions.stopThread(activeThread.id)}
                      className="hover:underline"
                      style={{ color: "var(--error)" }}
                    >
                      Stop
                    </button>
                  </div>
                </div>
              )}

              <Composer
                isRunning={isRunning}
                onStop={() => void appActions.stopThread(activeThread.id)}
                providerInstanceId={activeThread.providerInstanceId}
                model={activeThread.model}
                thinkingLevel={activeThread.thinkingLevel}
                runtimeMode={activeThread.runtimeMode}
                onModelChange={(patch) => void appActions.updateThreadModel(activeThread.id, patch)}
                onSubmit={async ({ content, attachments, mode }) =>
                  appActions.sendMessage(activeThread.id, content, { attachments, mode })
                }
              />
            </div>
          </div>
        </div>

        {/* Floating right context card (shown on wide screens when enabled) */}
        {contextCardOpen && !surfaceOpen && (
          <div className="pointer-events-none hidden shrink-0 p-4 pt-2 xl:block">
            <div className="pointer-events-auto sticky top-2">
              <ContextCard thread={activeThread} />
            </div>
          </div>
        )}
      </div>
    </section>
  );
};
