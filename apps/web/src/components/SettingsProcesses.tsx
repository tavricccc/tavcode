import { confirmAction } from "./confirmAction";
import type { Thread } from "@tavcode/shared";
import { Bot, ChevronRight, Folder, RefreshCw } from "lucide-react";
import { groupProcesses, type ProcessGrouping } from "../lib/processGroups";
import { DriverIcon } from "./ProviderIcons";
import React, { useState } from "react";
import { api } from "../lib/api";
import { formatUptime } from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";

export const ProcessesSection: React.FC<{ scope?: Thread }> = ({ scope }) => {
  const { processes: all, threads } = useAppStore();
  const processes = scope ? all.filter(p => p.threadId === scope.id && p.environmentId === scope.environmentId) : all;
  const [mode, setMode] = useState<ProcessGrouping>("agent");
  const groups = groupProcesses(processes, threads, mode);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [killingAll, setKillingAll] = useState(false);

  const orphanCount = processes.filter((p) => p.status === "orphan").length;

  const handleKill = async (id: string, envId: string) => {
    if (!(await confirmAction("結束這個程序？", "結束"))) return;
    setBusyId(id);
    try {
      const baseUrl = appActions.getPeerBaseUrl(envId);
      await api.killProcess(id, baseUrl);
      await appActions.refreshProcesses();
      appActions.toast("已終止程序", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "終止失敗", "error");
    } finally {
      setBusyId(null);
    }
  };

  const handleKillOrphans = async () => {
    if (!(await confirmAction("結束所有孤兒程序？", "結束"))) return;
    setKillingAll(true);
    try {
      const res = await api.killOrphans();
      await appActions.refreshProcesses();
      appActions.toast(`已清除 ${res.killed} 個孤兒程序`, "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "清除失敗", "error");
    } finally {
      setKillingAll(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-[13px]" style={{ color: "var(--text-muted)" }}>
          共 {processes.length} 個背景程序 · {orphanCount} 個孤兒程序
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {!scope && <div role="group"
            aria-label="分組方式"
            className="flex rounded-full border p-0.5"
            style={{ borderColor: "var(--border)" }}
          >
            {(["agent", "project"] as const).map((value) => (
              <button
                key={value}
                type="button"
                aria-pressed={mode === value}
                className="rounded-full px-3 py-1 text-[12px] font-medium"
                style={
                  mode === value
                    ? { background: "var(--secondary)", color: "var(--secondary-foreground)" }
                    : undefined
                }
                onClick={() => setMode(value)}
              >
                {value === "agent" ? "依 Agent" : "依專案"}
              </button>
            ))}
          </div>}
          <button type="button" data-slot="button" onClick={() => void appActions.refreshProcesses()}
            className="flex h-8 w-8 items-center justify-center rounded-full border hover:bg-black/5 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)" }}
            title="重新整理"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          {!scope && orphanCount > 0 && (
            <button
              type="button"
              data-slot="button"
              disabled={killingAll}
              onClick={() => void handleKillOrphans()}
              className="h-8 rounded-full px-3 text-[12px] font-medium text-white disabled:opacity-50"
              style={{ background: "var(--error)" }}
            >
              結束所有孤兒程序 ({orphanCount})
            </button>
          )}
        </div>
      </div>

      {processes.length === 0 ? (
        <div
          className="rounded-2xl border px-4 py-12 text-center text-[12.5px]"
          style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
        >
          目前沒有追蹤中的背景程序
        </div>
      ) : (
        <div className="space-y-2">
          {groups.map(([key, group]) => (
            <details
              open
              key={mode + key}
              className="group rounded-2xl border"
              style={{ borderColor: "var(--border)" }}
            >
              <summary className="flex cursor-pointer list-none items-center gap-2 px-3.5 py-3 text-[13px] font-medium">
                <ChevronRight size={14} className="group-open:rotate-90" />
                {group.driver ? (
                  <DriverIcon driver={group.driver} />
                ) : mode === "project" ? (
                  <Folder size={16} />
                ) : (
                  <Bot size={16} />
                )}
                <span className="truncate">{group.title}</span>
                <span className="ml-auto" style={{ color: "var(--text-muted)" }}>
                  {group.rows.length}
                </span>
              </summary>
              {group.rows.map(({ proc, thread }) => (
                <div
                  key={proc.environmentId + proc.id}
                  className="flex flex-col gap-2 border-t px-3.5 py-2.5 text-[12.5px] sm:flex-row sm:items-center sm:justify-between"
                  style={{ borderColor: "var(--border)" }}
                >
                  <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      {mode === "project" && thread && (
                        <DriverIcon driver={thread.providerDriver} size={14} />
                      )}
                      <span className="truncate font-medium">{proc.label || proc.commandLine}</span>
                      <span
                        className="rounded-full px-2 py-0.5 text-[10.5px] font-medium"
                        style={{
                          background:
                            proc.status === "orphan"
                              ? "rgba(220, 38, 38, 0.14)"
                              : proc.status === "detached"
                                ? "rgba(217, 119, 6, 0.14)"
                                : "rgba(22, 163, 74, 0.14)",
                          color:
                            proc.status === "orphan"
                              ? "var(--error)"
                              : proc.status === "detached"
                                ? "var(--warning)"
                                : "var(--success)",
                        }}
                      >
                        {proc.status === "orphan"
                          ? "孤兒程序"
                          : proc.status === "detached"
                            ? "背景執行"
                            : "執行中"}
                      </span>
                    </div>
                    <div title={proc.commandLine} className="truncate text-[11px] tabular-nums" style={{ color: "var(--text-muted)" }}>
                      PID {proc.pid} · {proc.commandLine}
                    </div>
                    <div
                      className="flex flex-wrap items-center gap-2 text-[11px] tabular-nums"
                      style={{ color: "var(--text-muted)" }}
                    >
                      {!scope && mode === "agent" && thread?.projectName && <span>{thread.projectName}</span>}
                      {!scope && proc.threadId && (
                        <button
                          type="button"
                          onClick={() => {
                            appActions.selectThread(proc.threadId!);
                            appActions.closeSettings();
                          }}
                          className="thread-ref-chip"
                        >
                          {thread?.title || proc.threadTitle || proc.threadId}
                        </button>
                      )}
                      {proc.ports.length > 0 && <span>連接埠 {proc.ports.join(", ")}</span>}
                      {proc.memoryMb !== null && <span>{Math.round(proc.memoryMb)} MB</span>}
                      <span>{formatUptime(proc.startedAt)}</span>
                      <span>{proc.environmentName}</span>
                    </div>
                  </div>

                  <button
                    type="button"
                    data-slot="button"
                    disabled={busyId === proc.id}
                    onClick={() => void handleKill(proc.id, proc.environmentId)}
                    className="h-7 shrink-0 rounded-full border px-3 text-[11.5px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
                    style={{ borderColor: "var(--border)", color: "var(--error)" }}
                  >
                    結束
                  </button>
                </div>
              ))}
            </details>
          ))}
        </div>
      )}
    </div>
  );
};
