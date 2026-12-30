import { flushSync } from "react-dom";
import { ThreadScroll } from "./ThreadScroll";
import { ThreadRows } from "./ThreadRows";
import {
  Activity,
  ArrowLeft,
  BarChart3,
  Bot,
  ChevronRight,
  MessageSquare,
  Mic,
  Moon,
  Palette,
  Search,
  Server,
  Settings,
  SlidersHorizontal,
  SquarePen,
  Sun,
  X,
} from "lucide-react";
import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  computeMobileOverlayDepth,
  createMobileHistorySync,
  type MobileSubagentEntry,
} from "../lib/mobileSubagentNav";
import { usePresence } from "../lib/usePresence";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { BottomSheet } from "./BottomSheet";
import { ChatPane } from "./ChatPane";
import { useThreadList } from "../lib/useThreadList";
import { MdSelect } from "./MdSelect";
import { UsageModal } from "./UsageModal";
import { EnvironmentsSection } from "./SettingsEnvironments";
import { AppearanceSection, GeneralSection, VoiceSection } from "./SettingsPreferences";
import { ProcessesSection } from "./SettingsProcesses";
import { useSettingsNavigation, type SettingsNavigation } from "./useSettingsNavigation";
import { ProvidersSection } from "./SettingsProviders";
import { SurfaceDrawer } from "./SurfaceDrawer";

type MobileTab = "threads" | "usage" | "settings";
type SettingsPageId = "general" | "appearance" | "voice" | "providers" | "environments" | "processes";

const SETTINGS_GROUPS: Array<{
  title?: string;
  items: Array<{ id: SettingsPageId; label: string; icon: React.ComponentType<{ className?: string }> }>;
}> = [
  {
    items: [
      { id: "general", label: "一般", icon: SlidersHorizontal },
      { id: "appearance", label: "外觀", icon: Palette },
      { id: "voice", label: "語音輸入", icon: Mic },
    ],
  },
  {
    title: "代理程式",
    items: [{ id: "providers", label: "服務供應商", icon: Bot }],
  },
  {
    title: "連線與維護",
    items: [
      { id: "environments", label: "裝置與連線", icon: Server },
      { id: "processes", label: "處理程序", icon: Activity },
    ],
  },
];

const SETTINGS_COMPONENTS: Record<SettingsPageId, { title: string; Component: React.ComponentType<{ navigation: SettingsNavigation }> }> = {
  general: { title: "一般", Component: GeneralSection },
  appearance: { title: "外觀", Component: AppearanceSection },
  voice: { title: "語音輸入", Component: VoiceSection },
  providers: { title: "服務供應商", Component: ProvidersSection },
  environments: { title: "裝置與連線", Component: EnvironmentsSection },
  processes: { title: "處理程序", Component: ProcessesSection },
};

const MobileThreadsHome: React.FC<{ onOpenThread: () => void }> = ({ onOpenThread }) => {
  const { filteredThreads, filters, searchMatches, activeThreadId, resolvedAppearance,
    envOptions, showDevice, hasActiveFilter, reset, empty } = useThreadList();
  const [searchOpen, setSearchOpen] = useState(Boolean(filters.query));
  const searchInput = useRef<HTMLInputElement>(null);
  const closeSearch = () => {
    act.setFilters({ query: "" });
    setSearchOpen(false);
  };
  return (
    <div className="m-page">
      <header className="m-top">
        <h1 className="flex items-center gap-2">
          <img src="/icon.svg" width={26} height={26} alt="" />
          tavcode
        </h1>
        <div className="m-top-pill">
          <button type="button" aria-label="切換外觀" onClick={act.toggleAppearance}>
            {resolvedAppearance === "dark" ? <Sun /> : <Moon />}
          </button>
          <button
            type="button"
            aria-label={searchOpen ? "關閉搜尋" : "搜尋對話"}
            aria-pressed={searchOpen}
            onClick={() => {
              if (searchOpen) closeSearch();
              else {
                flushSync(() => setSearchOpen(true));
                searchInput.current?.focus();
              }
            }}
          >
            {searchOpen ? <X /> : <Search />}
          </button>
        </div>
      </header>

      <div className="m-search" hidden={!searchOpen}>
        <Search />
        <input
          ref={searchInput}
          placeholder="搜尋標題、內容、專案或裝置"
          onKeyDown={(e) => {
            if (e.key === "Escape" && !e.nativeEvent.isComposing) closeSearch();
          }}
          value={filters.query}
          onChange={(e) => act.setFilters({ query: e.target.value })}
        />
        {filters.query && (
          <button type="button" aria-label="清除搜尋" onClick={() => { act.setFilters({ query: "" }); searchInput.current?.focus(); }}>
            <X />
          </button>
        )}
      </div>

      <div className="m-filters">
        {showDevice && <MdSelect
          ariaLabel="裝置"
          align="left"
          className="m-chip-select"
          value={filters.environmentId}
          options={[{ value: "all", label: "所有裝置" }, ...envOptions.map(([id, name]) => ({ value: id, label: name }))]}
          onChange={(v) => act.setFilters({ environmentId: v })}
        />}
        <MdSelect
          ariaLabel="狀態"
          align="left"
          className="m-chip-select"
          value={filters.status}
          options={[
            { value: "all", label: "全部狀態" },
            { value: "active", label: "執行中" },
            { value: "waiting", label: "等待中" },
            { value: "error", label: "發生錯誤" },
          ]}
          onChange={(v) => act.setFilters({ status: v as typeof filters.status })}
        />
        <button
          type="button"
          className="m-chip-btn"
          aria-pressed={filters.includeSubagents}
          onClick={() => act.setFilters({ includeSubagents: !filters.includeSubagents })}
        >
          含子代理
        </button>
        <button
          type="button"
          className="m-chip-btn"
          aria-pressed={filters.showSettled}
          onClick={() => act.setFilters({ showSettled: !filters.showSettled })}
        >
          含已結案
        </button>
      </div>

      <ThreadScroll className="m-list">
        <ThreadRows mobile threads={filteredThreads} activeId={activeThreadId} showDevice={showDevice}
          query={filters.query.trim()} matches={searchMatches} onSelect={onOpenThread} />
        {!filteredThreads.length && (
          <div className="empty">{empty}{hasActiveFilter && <button type="button" className="reset-filters" onClick={reset}>清除篩選</button>}</div>
        )}
      </ThreadScroll>
    </div>
  );
};

function useEdgeSwipeBack(active: boolean, onBack: () => void, resetOnBack = false) {
  const background = useRef<HTMLDivElement>(null);
  const start = useRef<{ x: number; y: number; time: number; locked: boolean } | null>(null);

  function settle(panel: HTMLElement, close = false) {
    const locked = start.current?.locked;
    start.current = null;
    if (!locked) return;
    panel.style.removeProperty("transition");
    if (!close || resetOnBack) panel.style.setProperty("--slide-x", "0px");
    const bg = background.current;
    if (bg) {
      bg.style.removeProperty("transition");
      bg.style.removeProperty("opacity");
      bg.style.removeProperty("transform");
    }
    if (close) onBack();
  }

  // Update only the two composited layers while tracking a finger. Do not
  // re-render the entire conversation or thread list on every touchmove.
  const handlers = {
    onTouchStart(e: React.TouchEvent<HTMLElement>) {
      if (!active || e.touches.length !== 1) return settle(e.currentTarget);
      const t = e.touches[0];
      if (t.clientX > 36 || (e.target as Element).closest("input,textarea,pre,[role=slider]")) return;
      start.current = { x: t.clientX, y: t.clientY, time: performance.now(), locked: false };
    },
    onTouchMove(e: React.TouchEvent<HTMLElement>) {
      const s = start.current;
      if (!s) return;
      if (!active || e.touches.length !== 1) return settle(e.currentTarget);
      const dx = Math.max(0, e.touches[0].clientX - s.x);
      const dy = Math.abs(e.touches[0].clientY - s.y);
      if (!s.locked) {
        if (dx < 8 && dy < 8) return;
        if (dx <= dy * 1.25) return settle(e.currentTarget);
        s.locked = true;
        e.currentTarget.style.transition = "none";
      }
      e.currentTarget.style.setProperty("--slide-x", dx + "px");
      const progress = Math.min(1, dx / window.innerWidth);
      const bg = background.current;
      if (bg) {
        bg.style.transition = "none";
        bg.style.transform = `translate3d(${-18 * (1 - progress)}%, 0, 0)`;
        bg.style.opacity = String(0.72 + 0.28 * progress);
      }
    },
    onTouchEnd(e: React.TouchEvent<HTMLElement>) {
      const s = start.current;
      if (!s) return;
      const dx = e.changedTouches[0].clientX - s.x;
      const velocity = dx / Math.max(1, performance.now() - s.time);
      settle(e.currentTarget, active && (dx > window.innerWidth * 0.28 || (dx > 32 && velocity > 0.45)));
    },
    onTouchCancel(e: React.TouchEvent<HTMLElement>) {
      settle(e.currentTarget);
    },
  };

  return { handlers, background };
}

const MobileSettingsStack: React.FC<{
  page: SettingsPageId | null;
  onOpenPage: (p: SettingsPageId) => void;
  onBack: () => void;
  direct?: boolean;
}> = ({ page, onOpenPage, onBack, direct }) => {
  const { processes, settingsOpen, usageOpen } = useAppStore();
  const orphanCount = processes.filter((p) => p.status === "orphan").length;
  const [renderedPage, setRenderedPage] = useState<SettingsPageId | null>(page);
  const subpage = usePresence(Boolean(page), 260);
  const navigation = useSettingsNavigation();
  const back = () => void navigation.leave(navigation.detail ? undefined : onBack);
  const swipe = useEdgeSwipeBack(Boolean(page) && !subpage.exiting, back, true);
  useEffect(() => {
    if (!page || (!direct && (settingsOpen || usageOpen))) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !e.isComposing && !(e.target as Element)?.closest?.("[inert]")) {
        e.preventDefault();
        back();
      }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  });

  useEffect(() => {
    if (page) setRenderedPage(page);
  }, [page]);

  const activeDef = renderedPage ? SETTINGS_COMPONENTS[renderedPage] : null;

  return (
    <div className="m-stack-host">
      {!direct && <div className="m-page" data-pushed={Boolean(page)} inert={Boolean(page)} ref={navigation.detail ? undefined : swipe.background}>
        <header className="m-top">
          <h1>設定</h1>
        </header>
        <div className="m-scroll-body">
          {SETTINGS_GROUPS.map((group, idx) => (
            <div key={idx} className="m-settings-group">
              {group.title && <small>{group.title}</small>}
              <div className="m-settings-card">
                {group.items.map(({ id, label, icon: Icon }) => (
                  <button key={id} type="button" className="m-settings-row" onClick={() => onOpenPage(id)}>
                    <Icon />
                    <span>{label}</span>
                    {id === "processes" && orphanCount > 0 && (
                      <span className="m-badge-warn">{orphanCount}</span>
                    )}
                    <ChevronRight className="ml-auto opacity-45" />
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>}

      {subpage.mounted && activeDef && (
        <div
          className="m-page m-subpage"
          data-state={subpage.exiting ? "exiting" : "open"}
          {...swipe.handlers}
        >
          <header className="m-sub-bar">
            <button type="button" aria-label={navigation.detail ? "返回供應商清單" : direct ? "返回對話" : "返回設定"} onClick={back}>
              <ArrowLeft />
            </button>
            <h2 className="truncate">{navigation.detail?.title ?? activeDef.title}</h2>
          </header>
          <div className="m-scroll-body m-settings-detail">
            <activeDef.Component navigation={navigation} />
          </div>
        </div>
      )}
    </div>
  );
};

export const MobileShell: React.FC = () => {
  const {
    surfaceOpen,
    activeSurfaceTabId,
    surfaceTabs,
    threads,
    mobileSubagentStack,
    usageOpen,
    settingsOpen,
    settingsSection,
  } = useAppStore();
  const shortcut = usePresence(settingsOpen || usageOpen, 260);
  const [shortcutPage, setShortcutPage] = useState<SettingsPageId | "usage">("usage");
  useEffect(() => {
    if (surfaceOpen && (settingsOpen || usageOpen)) act.setSurfaceOpen(false);
    if (settingsOpen) setShortcutPage(settingsSection);
    else if (usageOpen) setShortcutPage("usage");
  }, [surfaceOpen, usageOpen, settingsOpen, settingsSection]);
  const [tab, setTab] = useState<MobileTab>("threads");
  const [chatOpen, setChatOpen] = useState(() => new URLSearchParams(location.hash.slice(1)).has("thread"));
  useEffect(() => {
    const open = () => setChatOpen(true);
    window.addEventListener("tavcode-open-chat", open);
    return () => window.removeEventListener("tavcode-open-chat", open);
  }, []);
  useEffect(() => {
    act.setMobileChatOpen(chatOpen);
    return () => act.setMobileChatOpen(false);
  }, [chatOpen]);
  // A restored desktop drawer can become visible after resizing or switching threads.
  // Route it through the same page navigation as a tap on a mobile conversation.
  const restoredTab = surfaceOpen ? surfaceTabs.find(t => t.id === activeSurfaceTabId) : undefined;
  const restoredChild = restoredTab?.kind === "subagent"
    ? threads.find(t => t.id === restoredTab.threadId)
    : undefined;
  React.useLayoutEffect(() => {
    if (!restoredChild || settingsOpen || usageOpen) return;
    setChatOpen(true);
    act.openSubagentTab(restoredChild);
  }, [restoredChild, settingsOpen, usageOpen]);
  const [settingsPage, setSettingsPage] = useState<SettingsPageId | null>(null);
  const chatPresence = usePresence(chatOpen, 260);
  const subagentOpen = chatOpen && mobileSubagentStack.length > 0;
  const subagentPresence = usePresence(subagentOpen, 260);
  const [renderedSubagentStack, setRenderedSubagentStack] = useState<MobileSubagentEntry[]>([]);
  useEffect(() => {
    if (mobileSubagentStack.length > 0) {
      setRenderedSubagentStack(mobileSubagentStack);
    } else if (!subagentPresence.mounted) {
      setRenderedSubagentStack([]);
    }
  }, [mobileSubagentStack, subagentPresence.mounted]);

  const openChat = useCallback(() => {
    act.setSurfaceOpen(false);
    setChatOpen(true);
  }, []);
  const closeChat = useCallback(() => {
    act.setSurfaceOpen(false);
    act.clearMobileSubagents();
    setChatOpen(false);
  }, []);
  const closeSurfaceSheet = act.closeMobilePreview;
  const handleSubagentBack = useCallback(() => {
    act.popMobileSubagent();
  }, []);

  const chatSwipe = useEdgeSwipeBack(chatOpen && !chatPresence.exiting && !surfaceOpen && !subagentOpen, closeChat);
  const subagentSwipe = useEdgeSwipeBack(
    subagentOpen && !subagentPresence.exiting && !surfaceOpen,
    handleSubagentBack,
    true,
  );

  const overlayDepth = computeMobileOverlayDepth({
    surfaceOpen: chatOpen && surfaceOpen,
    stack: chatOpen ? mobileSubagentStack : [],
  });
  const historySyncRef = useRef<ReturnType<typeof createMobileHistorySync> | null>(null);
  if (!historySyncRef.current && typeof window !== "undefined") {
    historySyncRef.current = createMobileHistorySync(window.history, (steps) => {
      for (let i = 0; i < steps; i += 1) {
        act.popMobileOverlay();
      }
    });
  }
  useEffect(() => {
    const sync = historySyncRef.current;
    if (!sync) return;
    const onPopState = (event: PopStateEvent) => {
      sync.handlePopState(event.state);
    };
    window.addEventListener("popstate", onPopState);
    return () => window.removeEventListener("popstate", onPopState);
  }, []);
  useEffect(() => {
    historySyncRef.current?.syncDepth(overlayDepth);
  }, [overlayDepth]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing || settingsOpen || usageOpen) return;
      if (surfaceOpen) closeSurfaceSheet();
      else if (subagentOpen) handleSubagentBack();
      else if (chatOpen) closeChat();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [surfaceOpen, subagentOpen, chatOpen, settingsOpen, usageOpen, closeSurfaceSheet, handleSubagentBack, closeChat]);

  const tabIndex = tab === "threads" ? 0 : tab === "usage" ? 1 : 2;

  return (
    <div className="m-shell">
      <div className="m-root-layer" inert={chatOpen || shortcut.mounted} data-pushed={chatOpen} ref={chatSwipe.background}>
        <div className="m-tab-page" hidden={tab !== "threads"}>
          <MobileThreadsHome onOpenThread={openChat} />
        </div>
        <div className="m-tab-page" hidden={tab !== "usage"}>
          <UsageModal mobile active={tab === "usage"} />
        </div>
        {tab === "settings" && (
          <MobileSettingsStack
            key="settings"
            page={settingsPage}
            onOpenPage={setSettingsPage}
            onBack={() => setSettingsPage(null)}
          />
        )}

        <div className="m-dock" inert={tab === "settings" && Boolean(settingsPage)}>
          <nav className="m-tabbar" aria-label="主導覽">
            <span
              className="m-tabbar-pill"
              aria-hidden="true"
              style={{ transform: `translate3d(${tabIndex * 100}%, 0, 0)` }}
            />
            <button
              type="button"
              aria-label="對話"
              aria-current={tab === "threads" ? "page" : undefined}
              onClick={() => setTab("threads")}
            >
              <MessageSquare />
            </button>
            <button
              type="button"
              aria-label="用量"
              aria-current={tab === "usage" ? "page" : undefined}
              onClick={() => setTab("usage")}
            >
              <BarChart3 />
            </button>
            <button
              type="button"
              aria-label="設定"
              aria-current={tab === "settings" ? "page" : undefined}
              onClick={() => setTab("settings")}
            >
              <Settings />
            </button>
          </nav>

          <button
            type="button"
            className="m-fab"
            aria-label="新對話"
            onClick={() => {
              act.startNewThread();
              openChat();
            }}
          >
            <SquarePen />
          </button>
        </div>
      </div>

      {chatPresence.mounted && (
        <main
          className="mobile-chat"
          ref={renderedSubagentStack.length <= 1 ? subagentSwipe.background : undefined}
          data-pushed={subagentOpen}
          inert={shortcut.mounted || subagentOpen}
          data-state={chatPresence.exiting ? "exiting" : "open"}
          {...chatSwipe.handlers}
        >
          <ChatPane
            onBackMobile={closeChat}
            active={!chatPresence.exiting && !shortcut.mounted && !subagentOpen && !surfaceOpen}
          />
        </main>
      )}

      {subagentPresence.mounted && renderedSubagentStack.map((entry, idx) => {
        const isTop = idx === renderedSubagentStack.length - 1;
        const isSwipeBackdrop = renderedSubagentStack.length > 1 && idx === renderedSubagentStack.length - 2;
        const backAriaLabel =
          idx > 0
            ? "返回上一個子代理"
            : entry.returnTo === "list"
              ? "返回子代理清單"
              : "返回對話";
        return (
          <div
            key={entry.threadId}
            ref={isSwipeBackdrop ? subagentSwipe.background : undefined}
            className="mobile-chat mobile-subagent-page"
            data-subagent-page="true"
            data-thread-id={entry.threadId}
            data-pushed={!isTop}
            inert={shortcut.mounted || !isTop}
            data-state={isTop && subagentPresence.exiting ? "exiting" : "open"}
            style={{ zIndex: Math.min(38, 30 + idx) }}
            {...(isTop ? subagentSwipe.handlers : {})}
          >
            <ChatPane
              threadIdOverride={entry.threadId}
              isSubagentPage
              backAriaLabel={backAriaLabel}
              active={isTop && !subagentPresence.exiting && !shortcut.mounted && !surfaceOpen}
              onBackMobile={handleSubagentBack}
            />
          </div>
        );
      })}

      {shortcut.mounted && (
        <div className="m-shortcut" data-state={shortcut.exiting ? "exiting" : "open"}>
          {shortcutPage === "usage" ? (
            <UsageModal mobile onBack={act.closeUsage} />
          ) : (
            <MobileSettingsStack page={shortcutPage} onBack={act.closeSettings} onOpenPage={act.setSettingsSection} direct />
          )}
        </div>
      )}

      <BottomSheet
        open={surfaceOpen && !restoredChild}
        tall
        zIndex={110}
        className="bs-surface"
        onClose={closeSurfaceSheet}
      >
        <SurfaceDrawer isMobileSheet />
      </BottomSheet>
    </div>
  );
};
