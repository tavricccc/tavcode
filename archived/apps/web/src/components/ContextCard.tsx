import { backgroundTasks } from "../lib/backgroundTasks";
import type { Thread } from "@tavcode/shared";
import { Archive, ArchiveRestore, Activity, Bot, ChevronDown, ChevronRight, Code, FileDiff, Folder, GitBranch, PanelRight, Server } from "lucide-react";
import { contextPercent, remainingPercent, windowLabel } from "../lib/usage";
import { useState } from "react";
import { formatCompactCount as count, editorDisplayName } from "../lib/format";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { Disclosure } from "./Disclosure";
import { Md3eLoader } from "./Md3eLoader";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

function formatShortDuration(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  if (sec < 1) return "<1s";
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return s ? `${m}m ${s}s` : `${m}m`;
}

export function ContextCard({
  thread: t,
  onClose,
  exiting = false,
}: {
  thread: Thread;
  onClose?: () => void;
  exiting?: boolean;
}) {
  const { eventsByThread, threads, usage, settings, localEnvironment } = useAppStore();
  const [subagentsOpen, setSubagentsOpen] = useState(true);
  const [limitsOpen, setLimitsOpen] = useState(true);

  const children = threads.filter((x) => x.parentThreadId === t.id);
  const parentEvents = eventsByThread[t.id] ?? [];
  const windows = usage.find(
    (x) => x.providerInstanceId === t.providerInstanceId && x.environmentId === t.environmentId,
  )?.windows;
  const percent = contextPercent(t.contextUsed, t.contextMax);
  const tasks = backgroundTasks(parentEvents);
  const dir = t.worktreePath || t.cwd;
  const desktop = localEnvironment?.id === t.environmentId ? window.tavcodeDesktop : null;
  const fail = (e: Error) => act.toast(e.message, "error");

  const durationForChild = (childId: string): number | undefined => {
    for (let i = parentEvents.length - 1; i >= 0; i -= 1) {
      const e = parentEvents[i];
      if (e.kind === "subagent_completed" && e.payload.childThreadId === childId && typeof e.payload.durationMs === "number") {
        return e.payload.durationMs;
      }
    }
    return undefined;
  };

  return (
    <aside
      data-thread-details-card=""
      data-state={exiting ? "exiting" : "open"}
      className={`context ${onClose ? "context-in-sheet" : ""}`}
    >
      {(t.contextUsed >= 0 || t.contextMax > 0) && (
        <section className="context-usage">
          <div>
            <span>上下文已用</span>
            {percent !== null && <strong>{percent}%</strong>}
            <span className="ml-auto" title={`${t.contextUsed >= 0 ? t.contextUsed : "—"} / ${t.contextMax || "—"}`}>
              {t.contextUsed >= 0 ? count(t.contextUsed) : "—"} / {t.contextMax > 0 ? count(t.contextMax) : "—"}
            </span>
          </div>
          {percent !== null && <span className="quota-track" aria-hidden="true"><i style={{ width: percent + "%" }} /></span>}
        </section>
      )}
      <section>
        <button
          onClick={() => {
            onClose?.();
            act.openSurface("files");
          }}
          title={dir}
        >
          <Server />
          <span className="truncate">{t.environmentName}</span>
          <Folder className="ml-auto" />
        </button>
        {desktop && (
          <>
            <button title={dir} onClick={() => desktop.openFolder(dir).catch(fail)}>
              <Folder />
              <span className="truncate">{dir.split(/[\\/]/).pop()}</span>
            </button>
            <button
              onClick={() =>
                desktop.openExternalEditor(dir, settings.defaultEditor.replace(/^vscode/, "code")).catch(fail)
              }
            >
              <Code />
              <span className="truncate">以 {editorDisplayName(settings.defaultEditor)} 開啟</span>
            </button>
          </>
        )}
      </section>
      {t.branch && (
        <section>
          <div>
            <GitBranch />
            <span className="truncate">{t.branch}</span>
          </div>
          <button
            onClick={() => {
              onClose?.();
              act.openSurface("diff");
            }}
          >
            <FileDiff />
            <span>變更</span>
            <span className="ml-auto plus">+{count(t.diffAdded)}</span>
            <span className="minus">−{count(t.diffRemoved)}</span>
          </button>
        </section>
      )}
      {tasks.length > 0 && <section>
        <button onClick={() => { onClose?.(); act.openSurface("tasks"); }}>
          <Activity />
          <span>背景作業</span>
          <span className="ml-auto tabular-nums" style={{ color: "var(--text-muted)" }}>
            {tasks.filter((task) => task.active).length}
          </span>
          <ChevronRight />
        </button>
      </section>}
      {children.length > 0 && (
        <section>
          <div className="context-section-head">
            <button
              type="button"
              className="context-collapse-btn"
              aria-expanded={subagentsOpen}
              onClick={() => setSubagentsOpen((v) => !v)}
            >
              <Bot />
              <span>子代理</span>
              <span className="ml-auto tabular-nums" style={{ color: "var(--text-muted)" }}>
                {children.length}
              </span>
              <ChevronDown className="context-chevron" data-open={subagentsOpen || undefined} />
            </button>
            <button
              type="button"
              className="context-icon-btn"
              title="開啟子代理面板"
              onClick={() => {
                onClose?.();
                act.openSurface("subagents");
              }}
            >
              <PanelRight />
            </button>
          </div>
          <Disclosure open={subagentsOpen}>
            <div className="context-subagents">
              {children.map((x) => {
                const dur = durationForChild(x.id);
                return (
                  <button
                    key={x.id}
                    type="button"
                    className="context-subagent-row"
                    onClick={() => {
                      onClose?.();
                      act.openSubagentTab(x);
                    }}
                  >
                    <span className="context-subagent-icon" data-status={x.status}>
                      <ProviderBadgeIcon driver={x.providerDriver} badge={x.providerBadge} size={15} />
                    </span>
                    <span className="truncate">{x.title}</span>
                    <span className="ml-auto tabular-nums text-[11.5px]" style={{ color: "var(--text-muted)" }}>
                      {x.status === "running" ? (
                        <Md3eLoader size={12} />
                      ) : dur != null ? (
                        formatShortDuration(dur)
                      ) : null}
                    </span>
                  </button>
                );
              })}
            </div>
          </Disclosure>
        </section>
      )}
      <section>
        <div className="context-section-head">
          <button
            type="button"
            className="context-collapse-btn"
            aria-expanded={limitsOpen}
            onClick={() => (windows?.length ? setLimitsOpen((v) => !v) : (onClose?.(), act.openUsage()))}
          >
            <DriverIcon driver={t.providerDriver} />
            <span className="truncate">{t.providerInstanceName}</span>
            {!!windows?.length && <span className="text-[12px] text-[var(--text-muted)]">剩餘額度</span>}
            {windows?.length ? (
              <ChevronDown className="context-chevron ml-auto" data-open={limitsOpen || undefined} />
            ) : (
              <ChevronRight className="ml-auto" />
            )}
          </button>
        </div>
        {windows?.length ? (
          <Disclosure open={limitsOpen}>
            <div className="mini-limits">
              {windows.map((x) => (
                <button
                  title={x.label}
                  onClick={() => {
                    onClose?.();
                    act.openUsage();
                  }}
                  key={x.id}
                >
                  <span className="truncate">{windowLabel(x.label)}</span>
                  <strong>{Math.round(remainingPercent(x.usedPercent))}%</strong>
                  <span className="quota-track" aria-hidden="true">
                    <i style={{ width: remainingPercent(x.usedPercent) + "%" }} />
                  </span>
                </button>
              ))}
            </div>
          </Disclosure>
        ) : null}
      </section>
      {onClose && (
        <section>
          <button onClick={() => {
            onClose();
            void act.organizeThread(t.id, { action: t.settled ? "unsettle" : "settle" });
          }}>
            {t.settled ? <ArchiveRestore /> : <Archive />}
            {t.settled ? "取消結案" : "結案收納"}
          </button>
        </section>
      )}
    </aside>
  );
}
