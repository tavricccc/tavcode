import { confirmAction } from "./confirmAction";
import { Bot, ChevronRight, CircleAlert, Clock3, Folder, RefreshCw } from "lucide-react";
import { groupProcesses, type ProcessGrouping } from "../lib/processGroups";
import { DriverIcon } from "./ProviderIcons";
import { Md3eLoader } from "./Md3eLoader";
import React, { useState } from "react";
import { api } from "../lib/api";
import { formatUptime } from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";

export const ProcessesSection: React.FC = () => {
  const { processes, threads } = useAppStore();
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
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-[13px]" style={{ color: "var(--text-muted)" }}>
          共 {processes.length} 個處理程序 · {orphanCount} 個孤兒程序
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div role="group" aria-label="分組方式" className="md-segmented" style={{ background: "var(--muted)" }}>
            {(["agent", "project"] as const).map((value) => (
              <button
                key={value}
                type="button"
                aria-pressed={mode === value}
                onClick={() => setMode(value)}
              >
                {value === "agent" ? "依 Agent" : "依專案"}
              </button>
            ))}
          </div>
          <button
            type="button"
            data-slot="button"
            onClick={() => void appActions.refreshProcesses()}
            className="md-btn md-btn-icon"
            title="重新整理"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          {orphanCount > 0 && (
            <button
              type="button"
              data-slot="button"
              disabled={killingAll}
              onClick={() => void handleKillOrphans()}
              className="md-btn md-btn-danger-filled"
            >
              {killingAll && <Md3eLoader size={12} />}
              結束所有孤兒程序 ({orphanCount})
            </button>
          )}
        </div>
      </div>

      {processes.length === 0 ? (
        <div className="md-empty">目前沒有追蹤中的背景程序</div>
      ) : (
        <div className="space-y-3">
          {groups.map(([key, group]) => (
            <details open key={mode + key} className="group md-card !p-0 overflow-hidden">
              <summary className="flex cursor-pointer list-none items-center gap-2.5 px-4 py-3.5 text-[13.5px] font-medium">
                <ChevronRight size={14} className="transition-transform group-open:rotate-90" />
                {group.driver ? (
                  <DriverIcon driver={group.driver} />
                ) : mode === "project" ? (
                  <Folder size={16} />
                ) : (
                  <Bot size={16} />
                )}
                <span className="truncate">{group.title}</span>
                <span className="ml-auto text-[12px] tabular-nums" style={{ color: "var(--text-muted)" }}>
                  {group.rows.length}
                </span>
              </summary>
              <div className="space-y-[3px] px-2 pb-2">
                {group.rows.map(({ proc, thread }) => (
                  <div
                    key={proc.environmentId + proc.id}
                    className="flex flex-col gap-2.5 rounded-2xl px-3.5 py-3 text-[12.5px] sm:flex-row sm:items-center sm:justify-between"
                    style={{ background: "var(--canvas)" }}
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        {mode === "project" && thread && (
                          <DriverIcon driver={thread.providerDriver} size={14} />
                        )}
                        <span className="truncate font-medium">{proc.label || proc.commandLine}</span>
                        <span
                          className="md-status"
                          data-tone={
                            proc.status === "orphan"
                              ? "error"
                              : proc.status === "detached"
                                ? "warning"
                                : "accent"
                          }
                        >
                          {proc.status === "orphan" ? (
                            <CircleAlert size={12} />
                          ) : proc.status === "detached" ? (
                            <Clock3 size={12} />
                          ) : (
                            <Md3eLoader size={12} />
                          )}
                          {proc.status === "orphan"
                            ? "孤兒程序"
                            : proc.status === "detached"
                              ? "背景執行"
                              : "執行中"}
                        </span>
                      </div>
                      <div title={proc.commandLine} className="truncate text-[11.5px] tabular-nums" style={{ color: "var(--text-muted)" }}>
                        PID {proc.pid} · {proc.commandLine}
                      </div>
                      <div
                        className="flex flex-wrap items-center gap-2 text-[11.5px] tabular-nums"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {mode === "agent" && thread?.projectName && <span>{thread.projectName}</span>}
                        {proc.threadId && (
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
                      className="md-btn md-btn-sm md-btn-danger shrink-0"
                    >
                      {busyId === proc.id && <Md3eLoader size={12} />}
                      結束
                    </button>
                  </div>
                ))}
              </div>
            </details>
          ))}
        </div>
      )}
    </div>
  );
};
