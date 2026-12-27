import React, { useMemo } from "react";
import {
  ChevronRight,
  Code2,
  Folder,
  GitBranch,
  Layers,
  Server,
} from "lucide-react";
import type { Thread } from "@tavcode/shared";
import { appActions, useAppStore } from "../store/useAppStore";
import {
  buildEditorUri,
  editorDisplayName,
  formatCompactCount,
  formatRelativeTime,
} from "../lib/format";
import { DriverIcon } from "./ProviderIcons";

interface ContextCardProps {
  thread: Thread;
}

export const ContextCard: React.FC<ContextCardProps> = ({ thread }) => {
  const { threads, usage, settings } = useAppStore();

  const childThreads = useMemo(
    () => threads.filter((t) => t.parentThreadId === thread.id),
    [threads, thread.id]
  );
  const runningChildren = childThreads.filter(
    (t) => t.status === "running" || t.status === "waiting_subagent" || t.status === "needs_approval"
  );
  const previousCount = childThreads.length - runningChildren.length;

  const instanceUsage = useMemo(
    () =>
      usage.find(
        (u) =>
          u.providerInstanceId === thread.providerInstanceId &&
          u.environmentId === thread.environmentId
      ) ?? usage.find((u) => u.providerInstanceId === thread.providerInstanceId),
    [usage, thread.providerInstanceId, thread.environmentId]
  );

  const contextRatio =
    thread.contextMax > 0 ? Math.min(100, Math.round((thread.contextUsed / thread.contextMax) * 100)) : 0;

  const editorPath = thread.worktreePath || thread.cwd;

  return (
    <div
      data-thread-details-card=""
      className="flex w-[264px] flex-col rounded-[18px] border text-[12.5px] shadow-sm"
      style={{
        background: "var(--surface-raised)",
        borderColor: "var(--border)",
        color: "var(--text)",
      }}
    >
      {/* Environment & checkout */}
      <div className="space-y-1.5 border-b px-3.5 py-3" style={{ borderColor: "var(--border)" }}>
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <Server className="h-3.5 w-3.5 shrink-0 opacity-60" />
            <span className="truncate font-medium">{thread.environmentName}</span>
          </div>
          <Folder className="h-3.5 w-3.5 shrink-0 opacity-50" />
        </div>

        <div className="flex items-center gap-2" style={{ color: "var(--text-muted)" }}>
          <Layers className="h-3.5 w-3.5 shrink-0 opacity-60" />
          <span>{thread.worktreePath ? "Worktree" : "Local checkout"}</span>
        </div>

        <a
          href={buildEditorUri(settings.defaultEditor, editorPath)}
          className="flex items-center gap-2 rounded-lg py-0.5 transition-opacity hover:opacity-80"
          style={{ color: "var(--text)" }}
          title={editorPath}
        >
          <Code2 className="h-3.5 w-3.5 shrink-0 opacity-65" />
          <span className="truncate">Open in {editorDisplayName(settings.defaultEditor)}</span>
        </a>
      </div>

      {/* Branch & diff */}
      <div className="space-y-1.5 border-b px-3.5 py-3" style={{ borderColor: "var(--border)" }}>
        <div className="flex items-center gap-2">
          <GitBranch className="h-3.5 w-3.5 shrink-0 opacity-60" />
          <span className="truncate font-mono text-[12px]">{thread.branch || "HEAD"}</span>
        </div>

        <button
          type="button"
          onClick={() => appActions.openSurface("diff")}
          className="flex w-full items-center justify-between gap-2 rounded-lg py-0.5 text-left transition-colors hover:bg-black/5 dark:hover:bg-white/5"
        >
          <span style={{ color: "var(--text-muted)" }}>Changes</span>
          <span className="inline-flex items-center gap-1.5 font-mono text-[11.5px] tabular-nums">
            <span style={{ color: "var(--success)" }}>+{formatCompactCount(thread.diffAdded)}</span>
            <span style={{ color: "var(--error)" }}>-{formatCompactCount(thread.diffRemoved)}</span>
          </span>
        </button>
      </div>

      {/* Lineage */}
      {(childThreads.length > 0 || thread.activeSubagents > 0 || thread.totalSubagents > 0) && (
        <div className="space-y-1.5 border-b px-3.5 py-3" style={{ borderColor: "var(--border)" }}>
          <div className="flex items-center justify-between text-[11.5px]" style={{ color: "var(--text-muted)" }}>
            <span>
              Lineage · {runningChildren.length || thread.activeSubagents} running
            </span>
          </div>

          {runningChildren.slice(0, 3).map((child) => (
            <button
              key={child.id}
              type="button"
              onClick={() => appActions.openSubagentTab(child)}
              className="flex w-full items-center justify-between gap-2 rounded-lg px-1 py-1 text-left text-[12px] hover:bg-black/5 dark:hover:bg-white/5"
            >
              <span className="flex min-w-0 items-center gap-1.5">
                <span className="h-1.5 w-1.5 shrink-0 animate-pulse rounded-full" style={{ background: "var(--warning)" }} />
                <span className="truncate">{child.title || child.id}</span>
              </span>
              <span className="shrink-0 tabular-nums text-[11px]" style={{ color: "var(--text-muted)" }}>
                {formatRelativeTime(child.createdAt)}
              </span>
            </button>
          ))}

          <button
            type="button"
            onClick={() => appActions.openSurface("subagents")}
            className="flex w-full items-center justify-between rounded-lg px-1 py-1 text-[12px] hover:bg-black/5 dark:hover:bg-white/5"
            style={{ color: "var(--text-muted)" }}
          >
            <span>Previous agents</span>
            <span className="inline-flex items-center gap-0.5 tabular-nums">
              {Math.max(previousCount, thread.totalSubagents - thread.activeSubagents)}
              <ChevronRight className="h-3.5 w-3.5" />
            </span>
          </button>
        </div>
      )}

      {/* Active provider instance quota */}
      <div className="space-y-2 border-b px-3.5 py-3" style={{ borderColor: "var(--border)" }}>
        <button
          type="button"
          onClick={() => appActions.openUsage()}
          className="flex w-full items-center justify-between gap-2 text-left hover:opacity-80"
        >
          <span className="flex min-w-0 items-center gap-1.5">
            <DriverIcon driver={thread.providerDriver} size={14} />
            <span className="truncate font-medium">{thread.providerInstanceName}</span>
          </span>
          <span
            className="rounded px-1 py-0.5 font-mono text-[9.5px] font-semibold"
            style={{ background: "var(--muted)", color: "var(--text-muted)" }}
          >
            {thread.providerBadge}
          </span>
        </button>

        {instanceUsage && instanceUsage.windows.length > 0 ? (
          <div className="grid grid-cols-2 gap-1.5">
            {instanceUsage.windows.slice(0, 4).map((w) => {
              const pct = Math.min(100, Math.max(0, Math.round(w.usedPercent)));
              const toneColor =
                pct >= 85
                  ? "rgba(220, 38, 38, 0.22)"
                  : pct >= 60
                    ? "rgba(217, 119, 6, 0.20)"
                    : "color-mix(in srgb, var(--accent) 18%, transparent)";
              return (
                <div
                  key={w.id}
                  className={`relative overflow-hidden rounded-full border px-2 py-1 text-[10.5px] tabular-nums ${
                    w.kind === "scoped" ? "col-span-2" : ""
                  }`}
                  style={{ borderColor: "var(--border)" }}
                >
                  <div
                    className="pointer-events-none absolute inset-y-0 left-0 transition-all"
                    style={{ width: `${pct}%`, background: toneColor }}
                  />
                  <div className="relative flex items-center justify-between gap-1">
                    <span className="truncate opacity-80">{w.label}</span>
                    <span className="font-semibold">{pct}%</span>
                  </div>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
            尚無額度資料
          </div>
        )}
      </div>

      {/* Context meter */}
      <div className="flex items-center gap-2 px-3.5 py-2.5 text-[11.5px] tabular-nums" style={{ color: "var(--text-muted)" }}>
        <span>Context</span>
        <div className="h-1 flex-1 overflow-hidden rounded-full" style={{ background: "var(--muted)" }}>
          <div
            className="h-full rounded-full transition-all"
            style={{
              width: `${contextRatio}%`,
              background: contextRatio > 85 ? "var(--warning)" : "var(--accent)",
            }}
          />
        </div>
        <span>
          {formatCompactCount(thread.contextUsed)} / {formatCompactCount(thread.contextMax || 1_000_000)}
        </span>
      </div>
    </div>
  );
};
