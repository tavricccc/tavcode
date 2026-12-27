import type { Thread } from "@tavcode/shared";
import { CircleDashed, Copy, FolderOpen, PanelLeft, PanelRight, SquareMenu } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { copyText } from "../lib/format";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { Composer } from "./Composer";
import { ContextCard } from "./ContextCard";
import { ProjectMark } from "./Sidebar";
import { TimelineView } from "./TimelineView";
export function Reply({ thread: t, compact = false }: { thread: Thread; compact?: boolean }) {
  const running = t.status === "running" || t.status === "needs_approval" || t.status === "waiting_subagent";
  return (
    <Composer
      key={t.id}
      draftId={t.id}
      compact={compact}
      isRunning={running}
      onStop={() => void act.stopThread(t.id)}
      providerInstanceId={t.providerInstanceId}
      model={t.model}
      thinkingLevel={t.thinkingLevel}
      runtimeMode={t.runtimeMode}
      onModelChange={(patch) => void act.updateThreadModel(t.id, patch)}
      onSubmit={({ content, ...opts }) => act.sendMessage(t.id, content, opts)}
    />
  );
}
export function ChatPane({ onOpenMobileSidebar }: { onOpenMobileSidebar?: () => void }) {
  const {
    activeThreadId,
    threads,
    contextCardOpen,
    surfaceOpen,
    newThreadCwd,
    draftSelection,
    connectionState,
    error,
  } = useAppStore();
  const pane = useRef<HTMLElement>(null);
  const [room, resize] = useState(false),
    [floating, show] = useState(false);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      resize(entry.contentRect.width >= 1030);
      show(false);
    });
    observer.observe(pane.current!);
    return () => observer.disconnect();
  }, []);
  const visible = room ? contextCardOpen : floating;
  const t = threads.find((x) => x.id === activeThreadId);
  const child =
    t &&
    threads.find(
      (x) =>
        x.parentThreadId === t.id && ["running", "needs_approval", "waiting_subagent"].includes(x.status),
    );
  const [worktree, setWorktree] = useState(false);
  return (
    <section
      ref={pane}
      className="chat"
      data-workspace-area="conversation"
      data-chat-workspace-drop-target=""
    >
      <header data-chat-header="" className="bar">
        {onOpenMobileSidebar && (
          <button title="開啟側邊欄" onClick={onOpenMobileSidebar}>
            <PanelLeft />
          </button>
        )}
        {t ? (
          <>
            <ProjectMark thread={t} />
            <span className="truncate project">{t.projectName || "無專案"}</span>
            <span className="slash">/</span>
            <button
              className="thread-title"
              title={"複製對話 ID · " + t.id}
              onClick={async () => {
                if (await copyText(t.id)) act.toast("已複製對話 ID");
              }}
            >
              <span className="truncate">{t.title}</span>
              <Copy />
            </button>
          </>
        ) : (
          <span>新對話</span>
        )}
        <i className="grow" />
        {connectionState === "disconnected" && <small>重新連線中…</small>}
        {t && (
          <button
            title="對話資訊"
            aria-pressed={visible}
            onClick={() => (room ? act.toggleContextCard() : show(!floating))}
          >
            <SquareMenu />
          </button>
        )}
        {!surfaceOpen && (
          <button title="開啟右側面板" onClick={act.toggleSurface}>
            <PanelRight />
          </button>
        )}
      </header>
      {t ? (
        <div className={"conversation " + (visible ? "details-on" : "")}>
          <div className="reading">
            <TimelineView key={t.id} threadId={t.id} />
            <div className="compose-zone">
              {(child || t.status === "waiting_subagent") && (
                <div className="waiting">
                  <CircleDashed />
                  <span className="truncate">等待中 · {child?.title || "Subagents"}</span>
                  <button onClick={() => (child ? act.openSubagentTab(child) : act.openSurface("subagents"))}>
                    查看
                  </button>
                  {child && <button onClick={() => void act.stopThread(child.id)}>停止</button>}
                </div>
              )}
              <Reply thread={t} />
            </div>
          </div>
          {visible && !room && <div className="absolute inset-0 z-[3]" onClick={() => show(false)} />}
          {visible && <ContextCard thread={t} />}
        </div>
      ) : (
        <div className="new-chat">
          <h1>新對話</h1>
          {error && <p>{error}</p>}
          <div className="cwd">
            {window.tavcodeDesktop ? (
              <button
                title="選擇資料夾"
                onClick={async () => {
                  const cwd = await window.tavcodeDesktop?.pickDirectory();
                  if (cwd) act.setNewThreadCwd(cwd);
                }}
              >
                <FolderOpen />
              </button>
            ) : (
              <FolderOpen />
            )}
            <input
              placeholder="工作目錄"
              value={newThreadCwd}
              onChange={(e) => act.setNewThreadCwd(e.target.value)}
            />
            <button aria-pressed={!worktree} onClick={() => setWorktree(false)}>
              本機
            </button>
            <button aria-pressed={worktree} onClick={() => setWorktree(true)}>
              Worktree
            </button>
          </div>
          <Composer
            {...draftSelection}
            onModelChange={act.setDraftSelection}
            onSubmit={async ({ content, attachments }) =>
              Boolean(
                await act.createThreadAndSend({
                  cwd: newThreadCwd,
                  prompt: content,
                  attachments,
                  isolation: worktree ? "worktree" : "shared",
                }),
              )
            }
          />
        </div>
      )}
    </section>
  );
}
