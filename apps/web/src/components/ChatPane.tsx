import { PendingForms } from "./PendingForms";
import { backgroundTasks } from "../lib/backgroundTasks";
import type { Thread } from "@tavcode/shared";
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  Check,
  ChevronDown,
  Copy,
  Folder,
  FolderOpen,
  GitBranch,
  Layers,
  PanelLeft,
  PanelRight,
  Search,
  Server,
  SquareMenu,
  WifiOff,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { contextPercent } from "../lib/usage";
import { copyText } from "../lib/format";
import { useIsMobile } from "../lib/useIsMobile";
import { usePresence } from "../lib/usePresence";
import { appActions as act, useAppStore, useThreadEvents } from "../store/useAppStore";
import { AutoScrollPre } from "./AutoScrollPre";
import { AutoResumeCard, pauseReason } from "./AutoResumeCard";
import { BottomSheet } from "./BottomSheet";
import { Composer } from "./Composer";
import { ContextCard } from "./ContextCard";
import { Disclosure } from "./Disclosure";
import { FolderBrowserModal } from "./FolderBrowserModal";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";
import { ProviderBadgeIcon } from "./ProviderIcons";
import { ProjectMark } from "./ThreadRows";
import { ThreadState } from "./ThreadState";
import { TimelineView } from "./TimelineView";
const BackgroundTaskStrip: React.FC<{ thread: Thread; child?: Thread }> = (props) => {
  const { events } = useThreadEvents(props.thread.id);
  const visible = useMemo(() => Boolean(props.child || props.thread.status === "waiting_subagent" ||
    backgroundTasks(events).some(task => task.active)), [events, props.child, props.thread.status]);
  // Keep the last task on screen while the strip folds away.
  const last = useRef(props);
  if (visible) last.current = props;
  return (
    <Disclosure open={visible}>
      <BackgroundTaskDetails {...last.current} />
    </Disclosure>
  );
};

const BackgroundTaskDetails: React.FC<{ thread: Thread; child?: Thread }> = ({ thread, child }) => {
  const { events } = useThreadEvents(thread.id);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [now, setNow] = useState(Date.now);

  const current = useMemo(() => backgroundTasks(events).find(task => task.active), [events]);
  const lastTool = useRef(current);
  if (current) lastTool.current = current;
  const activeTool = lastTool.current;

  const waiting = Boolean(child || thread.status === "waiting_subagent");
  const visible = Boolean(activeTool || waiting);

  useEffect(() => {
    if (!visible) {
      setDetailsOpen(false);
      return;
    }
    if (!waiting) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [visible, waiting]);

  if (!visible) return null;

  if (child || thread.status === "waiting_subagent") {
    const startMs = Date.parse(child?.updatedAt || thread.updatedAt) || now;
    const sec = Math.max(0, Math.floor((now - startMs) / 1000));
    const elapsed = sec < 60 ? `${sec}s` : `${Math.floor(sec / 60)}m ${sec % 60}s`;
    return (
      <div className="bg-task-wrap">
        <div className="bg-task-bar">
          <span style={{ color: "var(--accent)" }}>
            <Md3eLoader size={14} />
          </span>
          <span className="truncate">等待中 · {child?.title || "子代理"}</span>
          <time className="bg-task-time">{elapsed}</time>
          <button
            type="button"
            onClick={() => (child ? act.openSubagentTab(child) : act.openSurface("subagents"))}
          >
            詳情
          </button>
          {child && (
            <button type="button" onClick={() => void act.stopThread(child.id)}>
              停止
            </button>
          )}
        </div>
      </div>
    );
  }

  const { label, output } = activeTool!;
  return (
    <div className="bg-task-wrap">
      <Disclosure open={detailsOpen}>
        <AutoScrollPre className="bg-task-details" active text={output || `$ ${label}\n執行中…`} />
      </Disclosure>
      <div className="bg-task-bar">
        <span style={{ color: "var(--accent)" }}>
          <Md3eLoader size={14} />
        </span>
        <span className="truncate">背景執行 · {label}</span>
        <button type="button" onClick={() => setDetailsOpen((v) => !v)}>
          {detailsOpen ? "收合" : "詳情"}
        </button>
        <button type="button" onClick={() => act.openSurface("tasks")}>
          全部作業
        </button>
      </div>
    </div>
  );
};

export function Reply({ thread: t }: { thread: Thread }) {
  const running = t.status === "running" || t.status === "needs_approval" || t.status === "waiting_subagent";
  return (
    <>
      <AutoResumeCard thread={t} />
      <PendingForms thread={t} />
      <Composer
        key={t.id}
        draftId={t.id}
        environmentId={t.environmentId}
        isRunning={running}
        onStop={() => void act.stopThread(t.id)}
        schedule={t.autoResume ? (pauseReason(t) ? "paused" : "active") : undefined}
        onQueueAutoResume={({ content, attachments, resumeAt, reason }) =>
          act.queueAutoResume(t.id, content, { attachments, resumeAt, reason })
        }
        providerInstanceId={t.providerInstanceId}
        model={t.model}
        thinkingLevel={t.thinkingLevel}
        runtimeMode={t.runtimeMode}
        onModelChange={(patch) => void act.updateThreadModel(t.id, patch)}
        onSubmit={({ content, ...opts }) => act.sendMessage(t.id, content, opts)}
      />
    </>
  );
}
export function ChatPane({
  paneId,
  paneControls,
  lastPane = true,
  onOpenMobileSidebar,
  onBackMobile,
  backAriaLabel,
  threadIdOverride,
  isSubagentPage = false,
  active = true,
}: {
  paneId?: string | null;
  paneControls?: React.ReactNode;
  lastPane?: boolean;
  onOpenMobileSidebar?: () => void;
  onBackMobile?: () => void;
  backAriaLabel?: string;
  threadIdOverride?: string;
  isSubagentPage?: boolean;
  active?: boolean;
}) {
  const {
    activeThreadId,
    threads,
    projects,
    peers,
    localEnvironment,
    contextCardOpen,
    surfaceOpen,
    settingsOpen,
    usageOpen,
    draftEnvironment,
    newThreadCwd,
    draftSelection,
    inThreadFindRequest,
    connectionState,
    error,
  } = useAppStore();
  const [findOpen, setFindOpen] = useState(false);
  const [findSeedQuery, setFindSeedQuery] = useState("");
  const [findFocusNonce, setFindFocusNonce] = useState(0);
  const pane = useRef<HTMLElement>(null);
  const isMobile = useIsMobile();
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
  const id = threadIdOverride ?? (paneId === undefined ? activeThreadId : paneId);
  const focused = active && (paneId === undefined || id === activeThreadId);
  const t = threads.find((x) => x.id === id);
  const percent = t ? contextPercent(t.contextUsed, t.contextMax) : null;

  useEffect(() => {
    setFindOpen(false);
    setFindSeedQuery("");
  }, [id]);

  useEffect(() => {
    if (!t || !inThreadFindRequest || inThreadFindRequest.threadId !== t.id) return;
    setFindSeedQuery(inThreadFindRequest.query);
    setFindOpen(true);
    setFindFocusNonce(inThreadFindRequest.nonce);
  }, [inThreadFindRequest, t?.id]);

  useEffect(() => {
    if (!focused || !t || settingsOpen || usageOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        setFindOpen(true);
        setFindFocusNonce((n) => n + 1);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [focused, t?.id, settingsOpen, usageOpen]);
  const child =
    t &&
    threads.find(
      (x) =>
        x.parentThreadId === t.id && ["running", "needs_approval", "waiting_subagent"].includes(x.status),
    );
  const [worktree, setWorktree] = useState(false);
  const [projectMenuOpen, setProjectMenuOpen] = useState(false);
  const [folderBrowserOpen, setFolderBrowserOpen] = useState(false);
  const desktopProjectMenu = usePresence(projectMenuOpen && !isMobile, 180);
  const desktopContextCard = usePresence(visible && !isMobile, 180);

  const effectiveEnvId = draftEnvironment || localEnvironment?.id || "";
  const devices = [...(localEnvironment ? [localEnvironment] : []), ...peers.filter((p) => !p.isLocal)];
  const projectChoices = useMemo(() => {
    type Location = { environmentId: string; path: string };
    const groups = new Map<string, { key: string; name: string; path: string; locations: Location[] }>();
    const entries = [...projects, ...threads.filter((t) => !t.worktreePath && t.cwd &&
      !projects.some((p) => p.environmentId === t.environmentId && p.path === t.cwd))
      .map((t) => ({ environmentId: t.environmentId, path: t.cwd, name: t.projectName || t.cwd, repoKey: undefined }))];
    for (const p of entries) {
      const key = p.repoKey || JSON.stringify([p.environmentId, p.path]);
      const group = groups.get(key) ?? { key, name: p.name, path: p.path, locations: [] as Location[] };
      if (!group.locations.some((l) => l.environmentId === p.environmentId && l.path === p.path))
        group.locations.push(p);
      groups.set(key, group);
    }
    return [...groups.values()];
  }, [projects, threads]);
  const selectedProject = projectChoices.find((p) => p.locations.some((l) =>
    l.environmentId === effectiveEnvId && l.path === newThreadCwd));
  const envOptions = devices.filter((d) => !selectedProject ||
    selectedProject.locations.some((l) => l.environmentId === d.id));
  const deviceName = (d: typeof devices[number]) => d.name +
    (d.status !== "online" ? "（離線）" : d.isLocal && window.tavcodeDesktop ? "（本機）" : "");
  const device = devices.find((d) => d.id === effectiveEnvId);
  const effectiveEnvName = device ? deviceName(device) : "離線";
  const chooseProject = (project: typeof projectChoices[number], envId?: string) => {
    const key = "device:" + project.key;
    const preferred = envId || localStorage.getItem(key) || effectiveEnvId;
    const online = project.locations.filter((l) =>
      devices.some((d) => d.id === l.environmentId && d.status === "online"));
    const location = online.find((l) => l.environmentId === preferred) ?? online[0] ?? project.locations[0];
    localStorage.setItem(key, location.environmentId);
    act.setNewThreadCwd(location.path, location.environmentId);
  };
  const activeFolderLabel = selectedProject?.name || newThreadCwd.split(/[\\/]/).filter(Boolean).pop() || "選擇專案或資料夾";
  const autoPull = localStorage.getItem("autoPull") !== "false";
  const projectSubLabel = (p: typeof projectChoices[number]) => {
    const names = p.locations
      .map((l) => devices.find((d) => d.id === l.environmentId)?.name)
      .filter(Boolean);
    if (p.locations.length > 1) return names.join(" · ");
    if (devices.length > 1 && names[0]) return `${names[0]} · ${p.path}`;
    return p.path;
  };

  return (
    <section
      ref={pane}
      className="chat"
      data-workspace-area="conversation"
      data-chat-workspace-drop-target=""
    >
      <header data-chat-header="" className="bar">
        {onBackMobile ? (
          <button aria-label={backAriaLabel ?? "返回對話清單"} onClick={onBackMobile}>
            <ArrowLeft />
          </button>
        ) : (
          onOpenMobileSidebar && (
            <button data-pane-control="" title="開啟側邊欄" onClick={onOpenMobileSidebar}>
              <PanelLeft />
            </button>
          )
        )}
        {t ? (
          isSubagentPage ? (
            <>
              <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} />
              <button
                className="thread-title"
                title={"複製對話 ID · " + t.id}
                onClick={async () => {
                  if (await copyText(t.id)) act.toast("已複製對話 ID");
                }}
              >
                <span className="truncate">{t.title}</span>
              </button>
              <ThreadState thread={t} showIdle />
            </>
          ) : (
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
                {!isMobile && <Copy />}
              </button>
            </>
          )
        ) : (
          isMobile && <span className="truncate">新對話</span>
        )}
        <i className="grow" />
        {connectionState === "disconnected" && (
          <span className="conn-indicator" title="重新連線中…" aria-label="重新連線中…">
            <WifiOff />
          </span>
        )}
        {t && (
          <button
            aria-label="在對話中搜尋"
            title="在對話中搜尋 (Ctrl+F)"
            aria-pressed={findOpen}
            onClick={() => {
              setFindOpen((v) => !v);
              setFindFocusNonce((n) => n + 1);
            }}
          >
            <Search />
          </button>
        )}
        {t && !isMobile && (
          <button
            title={t.settled ? "取消結案" : "結案收納"}
            aria-pressed={t.settled}
            onClick={() => void act.organizeThread(t.id, { action: t.settled ? "unsettle" : "settle" })}
          >
            {t.settled ? <ArchiveRestore /> : <Archive />}
          </button>
        )}
        {t && (
          <button
            className={percent !== null ? "context-trigger" : undefined}
            title={percent === null ? "對話資訊" : `對話資訊 · 上下文已用 ${percent}%`}
            aria-label={percent === null ? "對話資訊" : `對話資訊，上下文已用 ${percent}%`}
            aria-expanded={visible}
            aria-pressed={visible}
            onClick={() => (room ? act.toggleContextCard() : show(!floating))}
          >
            {percent === null ? <SquareMenu /> : (
              <>
                <svg viewBox="0 0 20 20" fill="none" aria-hidden="true">
                  <circle cx="10" cy="10" r="8" stroke="currentColor" opacity=".18" />
                  <circle cx="10" cy="10" r="8" pathLength="100" stroke="var(--accent)"
                    strokeDasharray={`${percent} 100`} transform="rotate(-90 10 10)" />
                </svg>
                {percent}%
              </>
            )}
          </button>
        )}
        {paneControls}
        {!isSubagentPage && lastPane && !surfaceOpen && (!isMobile || Boolean(t)) && (
          <button
            data-pane-control=""
            aria-label={isMobile ? "開啟工作面板" : "開啟右側面板"}
            title={isMobile ? "開啟工作面板" : "開啟右側面板"}
            onClick={isMobile ? () => act.openSurface("files") : act.toggleSurface}
          >
            {isMobile ? <Layers /> : <PanelRight />}
          </button>
        )}
      </header>
      {t ? (
        <div className={"conversation " + (visible ? "details-on" : "")}>
          <div className="reading">
            <TimelineView
              key={t.id}
              threadId={t.id}
              findOpen={findOpen}
              initialFindQuery={findSeedQuery}
              findFocusNonce={findFocusNonce}
              onCloseFind={() => setFindOpen(false)}
            />
            <div className="compose-zone">
              <BackgroundTaskStrip thread={t} child={child} />
              <Reply thread={t} />
            </div>
          </div>
          {visible && !isMobile && !room && (
            <div className="absolute inset-0 z-[3]" onClick={() => show(false)} />
          )}
          {isMobile ? (
            <BottomSheet open={visible} title="對話資訊" zIndex={110} onClose={() => show(false)}>
              <ContextCard thread={t} onClose={() => show(false)} />
            </BottomSheet>
          ) : (
            desktopContextCard.mounted && <ContextCard thread={t} exiting={desktopContextCard.exiting} />
          )}
        </div>
      ) : (() => {
        const newChatComposer = (
          <Composer
            key="new"
            {...draftSelection}
            environmentId={effectiveEnvId || undefined}
            onModelChange={act.setDraftSelection}
            onQueueAutoResume={async ({ content, attachments, resumeAt, reason }) =>
              Boolean(
                await act.createDraftThread({
                  cwd: newThreadCwd,
                  prompt: content,
                  autoPull,
                  environmentId: effectiveEnvId || undefined,
                  attachments,
                  isolation: worktree ? "worktree" : "shared",
                  schedule: { resumeAt, reason },
                }),
              )
            }
            onSubmit={async ({ content, attachments }) =>
              Boolean(
                await act.createDraftThread({
                  cwd: newThreadCwd,
                  prompt: content,
                  autoPull,
                  environmentId: effectiveEnvId || undefined,
                  attachments,
                  isolation: worktree ? "worktree" : "shared",
                }),
              )
            }
          />
        );
        const cwdBar = (
          <div className={isMobile ? "cwd cwd-mobile" : "cwd"}>
            <div className="cwd-picker">
              <button
                type="button"
                className="cwd-folder-trigger"
                title={newThreadCwd || "選擇專案或資料夾"}
                onClick={() =>
                  projectChoices.length > 0 ? setProjectMenuOpen((v) => !v) : setFolderBrowserOpen(true)
                }
              >
                <FolderOpen />
                <span className="truncate">{activeFolderLabel}</span>
                <ChevronDown />
              </button>

              {isMobile ? (
                <BottomSheet
                  open={projectMenuOpen}
                  title="選擇專案"
                  subtitle={effectiveEnvName}
                  zIndex={115}
                  onClose={() => setProjectMenuOpen(false)}
                >
                  <div className="bs-options">
                    {projectChoices.map((p) => {
                      const selected = p.key === selectedProject?.key;
                      return (
                        <button
                          key={p.key}
                          type="button"
                          className="bs-option bs-option-two-line"
                          aria-pressed={selected}
                          onClick={() => {
                            chooseProject(p);
                            setProjectMenuOpen(false);
                          }}
                        >
                          <Folder className="shrink-0 opacity-70" />
                          <div className="min-w-0 flex-1">
                            <div className="truncate font-medium">{p.name}</div>
                            <div className="truncate text-[11.5px] opacity-60">{projectSubLabel(p)}</div>
                          </div>
                          {selected && <Check className="ml-auto shrink-0" />}
                        </button>
                      );
                    })}
                    <button
                      type="button"
                      className="bs-option bs-option-accent"
                      onClick={() => {
                        setProjectMenuOpen(false);
                        setFolderBrowserOpen(true);
                      }}
                    >
                      <FolderOpen className="shrink-0" />
                      <span>瀏覽其他資料夾…</span>
                    </button>
                  </div>
                </BottomSheet>
              ) : (
                desktopProjectMenu.mounted && (
                  <>
                    <div className="fixed inset-0 z-20" onClick={() => setProjectMenuOpen(false)} />
                    <div
                      data-slot="popover-popup"
                      data-state={desktopProjectMenu.exiting ? "exiting" : "open"}
                      className="popup cwd-menu"
                    >
                      <div className="cwd-menu-label">專案清單</div>
                      {projectChoices.map((p) => (
                        <button
                          key={p.key}
                          type="button"
                          aria-pressed={p.key === selectedProject?.key}
                          title={p.path}
                          onClick={() => {
                            chooseProject(p);
                            setProjectMenuOpen(false);
                          }}
                        >
                          <Folder />
                          <span className="truncate">{p.name}</span>
                          <small className="ml-auto truncate opacity-60">{projectSubLabel(p)}</small>
                        </button>
                      ))}
                      <button
                        type="button"
                        className="cwd-browse-action"
                        onClick={() => {
                          setProjectMenuOpen(false);
                          setFolderBrowserOpen(true);
                        }}
                      >
                        <FolderOpen />
                        瀏覽其他資料夾…
                      </button>
                    </div>
                  </>
                )
              )}
            </div>

            {(!isMobile || devices.length > 1) && (
              <div className="cwd-env">
                <Server />
                {envOptions.length > 1 ? (
                  <MdSelect
                    ariaLabel="執行裝置"
                    placement="top"
                    align="left"
                    value={effectiveEnvId}
                    options={envOptions.map((env) => ({ value: env.id, label: deviceName(env), disabled: env.status !== "online" }))}
                    onChange={(id) => selectedProject ? chooseProject(selectedProject, id) : act.setNewThreadCwd("", id)}
                  />
                ) : (
                  <span className="truncate text-[13px]">{effectiveEnvName}</span>
                )}
              </div>
            )}

            <button
              type="button"
              className="cwd-worktree-btn"
              aria-pressed={worktree}
              title="自動建立獨立的 Git Worktree"
              onClick={() => setWorktree(!worktree)}
            >
              <GitBranch />
              {isMobile ? "Worktree" : "新 Worktree"}
            </button>
          </div>
        );
        const folderBrowser = (
          <FolderBrowserModal
            open={folderBrowserOpen}
            initialDir={newThreadCwd}
            environmentId={effectiveEnvId || undefined}
            environmentName={effectiveEnvName}
            onSelect={(dir, envId) => act.setNewThreadCwd(dir, envId ?? effectiveEnvId)}
            onClose={() => setFolderBrowserOpen(false)}
          />
        );
        const autoResume = (
          <AutoResumeCard
            scopeId="new"
            providerInstanceId={draftSelection.providerInstanceId}
            environmentId={effectiveEnvId || undefined}
          />
        );

        if (isMobile) {
          return (
            <div className="conversation">
              <div className="reading">
                <div className="new-chat-spacer">
                  {error && <p className="minus text-center text-[13px]">{error}</p>}
                </div>
                <div className="compose-zone">
                  {autoResume}
                  {cwdBar}
                  {newChatComposer}
                </div>
              </div>
              {folderBrowser}
            </div>
          );
        }

        return (
          <div className="new-chat">
            <h1>新對話</h1>
            {error && <p className="minus mb-2 text-center text-[13px]">{error}</p>}
            {autoResume}
            {newChatComposer}
            {cwdBar}
            {folderBrowser}
          </div>
        );
      })()}
    </section>
  );
}
