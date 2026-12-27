import { backgroundTasks } from "../lib/backgroundTasks";
import type { Thread } from "@tavcode/shared";
import { Activity, Bot, ChevronRight, Code, FileDiff, Folder, GitBranch, Server } from "lucide-react";
import { formatCompactCount as count, editorDisplayName } from "../lib/format";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { DriverIcon } from "./ProviderIcons";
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
  const children = threads.filter((x) => x.parentThreadId === t.id);
  const windows = usage.find(
    (x) => x.providerInstanceId === t.providerInstanceId && x.environmentId === t.environmentId,
  )?.windows;
  const dir = t.worktreePath || t.cwd;
  const desktop = localEnvironment?.id === t.environmentId ? window.tavcodeDesktop : null;
  const fail = (e: Error) => act.toast(e.message, "error");
  return (
    <aside
      data-thread-details-card=""
      data-state={exiting ? "exiting" : "open"}
      className={`context ${onClose ? "context-in-sheet" : ""}`}
    >
      <section>
        <button
          onClick={() => {
            onClose?.();
            act.openSurface("files");
          }}
          title={dir}
        >
          <Server />
          {t.environmentName}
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
              <Code />以 {editorDisplayName(settings.defaultEditor)} 開啟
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
            變更<span className="ml-auto plus">+{count(t.diffAdded)}</span>
            <span className="minus">−{count(t.diffRemoved)}</span>
          </button>
        </section>
      )}
      <section>
        <button onClick={() => { onClose?.(); act.openSurface("tasks"); }}>
          <Activity />背景作業
          <span className="ml-auto">{backgroundTasks(eventsByThread[t.id] ?? []).filter(task => task.active).length}</span>
          <ChevronRight />
        </button>
      </section>
      {children.length > 0 && (
        <section>
          <button
            onClick={() => {
              onClose?.();
              act.openSurface("subagents");
            }}
          >
            <Bot />
            子代理 · {children.length}
            <ChevronRight className="ml-auto" />
          </button>
          {children
            .filter((x) => x.status === "running")
            .slice(0, 3)
            .map((x) => (
              <button
                key={x.id}
                onClick={() => {
                  onClose?.();
                  act.openSubagentTab(x);
                }}
              >
                <DriverIcon driver={x.providerDriver} />
                <span className="truncate">{x.title}</span>
              </button>
            ))}
        </section>
      )}
      <section>
        <button
          onClick={() => {
            onClose?.();
            act.openUsage();
          }}
        >
          <DriverIcon driver={t.providerDriver} />
          {t.providerInstanceName}
          <ChevronRight className="ml-auto" />
        </button>
        {windows?.length ? (
          <div className="mini-limits">
            {windows.map((x) => (
              <button
                title={x.label}
                onClick={() => {
                  onClose?.();
                  act.openUsage();
                }}
                key={x.id}
                style={{
                  background:
                    "linear-gradient(to right,color-mix(in srgb,var(--accent) 26%,var(--muted)) " +
                    (100 - x.usedPercent) +
                    "%,var(--secondary) 0)",
                }}
              >
                <span className="truncate">
                  {x.label
                    .replace(/session/i, "單次時段")
                    .replace("weekly", "每週")
                    .replace("5h", "5 小時")}
                </span>
                {Math.round(100 - x.usedPercent)}%
              </button>
            ))}
          </div>
        ) : null}
      </section>
      {(t.contextUsed >= 0 || t.contextMax > 0) && (
        <section>
          <div>
            上下文
            {t.contextUsed >= 0 && t.contextMax > 0 && <meter value={t.contextUsed} max={t.contextMax} />}
            {t.contextUsed >= 0 ? count(t.contextUsed) : "—"} / {t.contextMax > 0 ? count(t.contextMax) : "—"}
          </div>
        </section>
      )}
    </aside>
  );
}
