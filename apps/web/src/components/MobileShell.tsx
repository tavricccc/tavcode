import { ThreadState } from "./ThreadState";
import type { DriverKind, Thread } from "@tavcode/shared";
import {
  Activity,
  ArrowLeft,
  BarChart3,
  Bot,
  ChevronRight,
  ListFilter,
  MessageSquare,
  Moon,
  Palette,
  RefreshCw,
  Search,
  Server,
  Settings,
  SlidersHorizontal,
  SquarePen,
  Sun,
  X,
} from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";
import { formatCompactCount, formatRelativeTime, formatResetCountdown } from "../lib/format";
import { usePresence } from "../lib/usePresence";
import { appActions as act, getDriverLabel, useAppStore } from "../store/useAppStore";
import { BottomSheet } from "./BottomSheet";
import { ChatPane } from "./ChatPane";
import { Disclosure } from "./Disclosure";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";
import { EnvironmentsSection } from "./SettingsEnvironments";
import { AppearanceSection, GeneralSection } from "./SettingsPreferences";
import { ProcessesSection } from "./SettingsProcesses";
import { ProvidersSection } from "./SettingsProviders";
import { ProjectMark } from "./Sidebar";
import { SurfaceDrawer } from "./SurfaceDrawer";

type MobileTab = "threads" | "usage" | "settings";
type SettingsPageId = "general" | "appearance" | "providers" | "environments" | "processes";

const DRIVER_ORDER: DriverKind[] = ["codex", "claude", "antigravity"];

function barTintForDriver(driver: DriverKind): string {
  switch (driver) {
    case "claude":
      return "rgba(217, 119, 87, 0.55)";
    case "antigravity":
      return "rgba(124, 92, 230, 0.48)";
    case "codex":
    default:
      return "rgba(100, 116, 139, 0.55)";
  }
}

const SETTINGS_GROUPS: Array<{
  title?: string;
  items: Array<{ id: SettingsPageId; label: string; icon: React.ComponentType<{ className?: string }> }>;
}> = [
  {
    items: [
      { id: "general", label: "一般", icon: SlidersHorizontal },
      { id: "appearance", label: "外觀", icon: Palette },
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

const SETTINGS_COMPONENTS: Record<SettingsPageId, { title: string; Component: React.FC }> = {
  general: { title: "一般", Component: GeneralSection },
  appearance: { title: "外觀", Component: AppearanceSection },
  providers: { title: "服務供應商", Component: ProvidersSection },
  environments: { title: "裝置與連線", Component: EnvironmentsSection },
  processes: { title: "處理程序", Component: ProcessesSection },
};

const MobileThreadsHome: React.FC<{ onOpenThread: (t: Thread) => void }> = ({ onOpenThread }) => {
  const { threads, activeThreadId, filters, searchMatches, peers, localEnvironment, resolvedAppearance } = useAppStore();
  const [searchOpen, setSearchOpen] = useState(Boolean(filters.query));
  const [, tick] = useState(0);

  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 30_000);
    return () => clearInterval(timer);
  }, []);

  const envOptions = useMemo(() => {
    const map = new Map<string, string>();
    if (localEnvironment) map.set(localEnvironment.id, localEnvironment.name);
    for (const p of peers) map.set(p.id, p.name);
    for (const t of threads) map.set(t.environmentId, t.environmentName);
    return Array.from(map.entries());
  }, [localEnvironment, peers, threads]);

  const filteredThreads = useMemo(() => {
    const q = filters.query.trim().toLowerCase();
    return threads.filter((t) => {
      if (!filters.includeSubagents && t.parentThreadId) return false;
      if (!filters.showSettled && !q && t.settled) return false;
      if (filters.environmentId !== "all" && t.environmentId !== filters.environmentId) return false;
      if (filters.status === "active" && t.status !== "running" && t.status !== "waiting_subagent")
        return false;
      if (filters.status === "waiting" && t.status !== "waiting_subagent" && t.status !== "needs_approval")
        return false;
      if (filters.status === "error" && t.status !== "error") return false;
      if (q) {
        const hay =
          `${t.id} ${t.title} ${t.projectName ?? ""} ${t.branch ?? ""} ${t.environmentName} ${t.providerInstanceName}`.toLowerCase();
        if (!hay.includes(q) && !searchMatches[t.id]) return false;
      }
      return true;
    });
  }, [threads, filters, searchMatches]);

  return (
    <div className="m-page">
      <header className="m-top">
        <h1>tavcode</h1>
        <div className="m-top-pill">
          <button type="button" title="切換外觀" onClick={act.toggleAppearance}>
            {resolvedAppearance === "dark" ? <Sun /> : <Moon />}
          </button>
          <button
            type="button"
            title="搜尋"
            aria-pressed={searchOpen}
            onClick={() => {
              if (searchOpen && filters.query) act.setFilters({ query: "" });
              setSearchOpen((v) => !v);
            }}
          >
            {searchOpen ? <X /> : <Search />}
          </button>
        </div>
      </header>

      <Disclosure open={searchOpen}>
        <div className="m-search">
          <Search />
          <input
            placeholder="搜尋標題、內容、專案或裝置"
            value={filters.query}
            onChange={(e) => act.setFilters({ query: e.target.value })}
          />
          {filters.query && (
            <button type="button" title="清除" onClick={() => act.setFilters({ query: "" })}>
              <X />
            </button>
          )}
        </div>
      </Disclosure>

      <div className="m-filters">
        <MdSelect
          ariaLabel="裝置"
          align="left"
          className="m-chip-select"
          value={filters.environmentId}
          options={[{ value: "all", label: "所有裝置" }, ...envOptions.map(([id, name]) => ({ value: id, label: name }))]}
          onChange={(v) => act.setFilters({ environmentId: v })}
        />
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
          已結案
        </button>
      </div>

      <div className="m-list">
        {filteredThreads.map((t) => (
          <button
            key={t.id}
            type="button"
            className="m-thread-row"
            data-active={activeThreadId === t.id}
            onClick={() => {
              const q = filters.query.trim();
              if (q && searchMatches[t.id]) {
                act.requestInThreadFind(t.id, q);
              }
              onOpenThread(t);
            }}
          >
            <div className="m-thread-top">
              <ProjectMark thread={t} />
              <strong className="truncate">{t.title}</strong>
              <span className="m-thread-time">{formatRelativeTime(t.lastMessageAt)}</span>
            </div>
            {filters.query.trim() && searchMatches[t.id] && (
              <div className="search-snippet truncate">{searchMatches[t.id].snippet}</div>
            )}
            <div className="m-thread-sub">
              <Server />
              <span className="truncate">{t.environmentName}</span>
              <ThreadState status={t.status} />
              <i className="grow" />
              {!!t.totalSubagents && (
                <span className="m-stat">
                  <Bot />
                  {t.totalSubagents}
                </span>
              )}
              {!!t.diffAdded && <em className="plus">+{formatCompactCount(t.diffAdded)}</em>}
              {!!t.diffRemoved && <em className="minus">−{formatCompactCount(t.diffRemoved)}</em>}
              <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} size={15} />
            </div>
          </button>
        ))}
        {!filteredThreads.length && (
          <p className="empty">{threads.length ? "找不到符合的對話" : "尚無對話"}</p>
        )}
      </div>
    </div>
  );
};

const MobileUsagePage: React.FC = () => {
  const { usage, peers, localEnvironment } = useAppStore();
  const [envFilter, setEnvFilter] = useState("all");
  const [driverFilter, setDriverFilter] = useState("all");
  const [filterOpen, setFilterOpen] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);

  const envOptions = useMemo(() => {
    const map = new Map<string, string>();
    if (localEnvironment) map.set(localEnvironment.id, localEnvironment.name);
    for (const p of peers) map.set(p.id, p.name);
    for (const u of usage) map.set(u.environmentId, u.environmentName);
    return Array.from(map.entries());
  }, [localEnvironment, peers, usage]);

  const filtered = useMemo(
    () =>
      usage.filter((u) => {
        if (envFilter !== "all" && u.environmentId !== envFilter) return false;
        if (driverFilter !== "all" && u.driver !== driverFilter) return false;
        return true;
      }),
    [usage, envFilter, driverFilter],
  );

  return (
    <div className="m-page">
      <header className="m-top">
        <h1>用量</h1>
        <div className="m-top-pill">
          <button
            type="button"
            title="重新整理"
            disabled={refreshing}
            onClick={async () => {
              setRefreshing(true);
              await act.refreshUsage();
              setRefreshing(false);
            }}
          >
            {refreshing ? <Md3eLoader size={16} /> : <RefreshCw />}
          </button>
          <button
            type="button"
            title="篩選"
            aria-pressed={filterOpen || envFilter !== "all" || driverFilter !== "all"}
            onClick={() => setFilterOpen((v) => !v)}
          >
            <ListFilter />
          </button>
        </div>
      </header>

      <Disclosure open={filterOpen}>
        <div className="m-filters">
          <MdSelect
            ariaLabel="裝置"
            align="left"
            className="m-chip-select"
            value={envFilter}
            options={[{ value: "all", label: "所有裝置" }, ...envOptions.map(([id, n]) => ({ value: id, label: n }))]}
            onChange={setEnvFilter}
          />
          <MdSelect
            ariaLabel="供應商"
            align="left"
            className="m-chip-select"
            value={driverFilter}
            options={[
              { value: "all", label: "所有供應商" },
              ...DRIVER_ORDER.map((d) => ({ value: d, label: getDriverLabel(d) })),
            ]}
            onChange={setDriverFilter}
          />
        </div>
      </Disclosure>

      <div className="m-scroll-body">
        {!filtered.length && (
          <div className="empty">
            {refreshing ? <Md3eLoader size={20} contained label="讀取用量中…" /> : "尚無用量資料"}
          </div>
        )}
        {DRIVER_ORDER.map((driver) => {
          const accounts = filtered.filter((x) => x.driver === driver);
          if (!accounts.length) return null;
          const windows = accounts.flatMap((a) =>
            a.windows.map((w) => ({ ...w, account: a, remaining: Math.max(0, 100 - w.usedPercent) })),
          );
          const visibleErrors = accounts.filter(
            (a) => !a.windows.length && a.reason !== "not_signed_in" && a.reason !== "cli_missing",
          );
          if (!windows.length && !visibleErrors.length) return null;
          const labels = Array.from(new Set(windows.map((w) => w.label)));
          return (
            <section className="m-usage-card" key={driver}>
              <header className="m-usage-head">
                <DriverIcon driver={driver} size={18} />
                <h2>{getDriverLabel(driver)}</h2>
              </header>

              {labels.map((label) => {
                const list = windows.filter((w) => w.label === label);
                const avg = Math.round(list.reduce((v, x) => v + x.remaining, 0) / list.length);
                const displayLabel = label
                  .replace(/session/i, "單次時段")
                  .replace(/weekly/i, "每週")
                  .replace("5h", "5 小時");
                const firstReset = list.find((x) => x.resetsAt)?.resetsAt;
                return (
                  <div className="m-usage-group" key={label}>
                    <div className="m-usage-row-head">
                      <span>{displayLabel}</span>
                      <strong>{avg}% 剩餘</strong>
                    </div>
                    <div className="m-usage-bars">
                      {list.map((x) => {
                        const duration = x.kind === "weekly" ? 168 : x.kind === "session" ? 5 : 0;
                        const pace =
                          x.resetsAt && duration ? (Date.parse(x.resetsAt) - now) / 36000 / duration : NaN;
                        return (
                          <div
                            key={x.account.environmentId + x.account.providerInstanceId}
                            className="m-usage-track"
                            style={{ "--tint": barTintForDriver(driver) } as React.CSSProperties}
                          >
                            <i style={{ width: `${x.remaining}%` }} />
                            {pace > 0 && pace < 100 && <b style={{ left: `${pace}%` }} />}
                          </div>
                        );
                      })}
                    </div>
                    {list.length === 1 && firstReset && (
                      <div className="m-usage-meta">↻ {formatResetCountdown(firstReset, now)}</div>
                    )}
                    {list.length > 1 && (
                      <div className="m-usage-accounts">
                        {list.map((x, idx) => (
                          <div key={x.account.environmentId + x.account.providerInstanceId} className="m-usage-acc">
                            <span className="m-usage-acc-idx">{idx + 1}</span>
                            <span className="truncate">
                              {x.account.displayName}
                              {envFilter === "all" && envOptions.length > 1 ? ` (${x.account.environmentName})` : ""}
                            </span>
                            <span className="ml-auto tabular-nums">{Math.round(x.remaining)}%</span>
                            {x.resetsAt && <time>↻ {formatResetCountdown(x.resetsAt, now)}</time>}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}

              {accounts
                .filter((a) => !a.windows.length && a.reason !== "not_signed_in" && a.reason !== "cli_missing")
                .map((a) => (
                  <p key={a.environmentId + a.providerInstanceId} className="m-usage-empty">
                    {a.displayName}
                    {envFilter === "all" && envOptions.length > 1 ? ` (${a.environmentName})` : ""} ·{" "}
                    {a.message || "尚無額度資料"}
                  </p>
                ))}
            </section>
          );
        })}
      </div>
    </div>
  );
};

function useEdgeSwipeBack(active: boolean, onBack: () => void) {
  const [swipeX, setSwipeX] = useState(0);
  const [swiping, setSwiping] = useState(false);
  const startRef = useRef<{ x: number; y: number; time: number; locked: boolean | null } | null>(null);

  useEffect(() => {
    if (!active) {
      setSwipeX(0);
      setSwiping(false);
      startRef.current = null;
    }
  }, [active]);

  const handlers = {
    onTouchStart: (e: React.TouchEvent) => {
      if (!active || e.touches.length !== 1) return;
      const t = e.touches[0];
      if (t.clientX > 36) return;
      startRef.current = { x: t.clientX, y: t.clientY, time: performance.now(), locked: null };
    },
    onTouchMove: (e: React.TouchEvent) => {
      const s = startRef.current;
      if (!s || e.touches.length !== 1) return;
      const t = e.touches[0];
      const dx = t.clientX - s.x;
      const dy = t.clientY - s.y;
      if (s.locked === null) {
        if (Math.abs(dx) < 8 && Math.abs(dy) < 8) return;
        s.locked = dx > 0 && dx > Math.abs(dy) * 1.25;
        if (!s.locked) {
          startRef.current = null;
          return;
        }
        setSwiping(true);
      }
      if (s.locked) {
        setSwipeX(Math.max(0, dx));
      }
    },
    onTouchEnd: () => {
      const s = startRef.current;
      startRef.current = null;
      if (!s?.locked) return;
      const dt = Math.max(1, performance.now() - s.time);
      const velocity = swipeX / dt;
      const width = window.innerWidth || 390;
      setSwiping(false);
      if (swipeX > width * 0.28 || velocity > 0.45) {
        setSwipeX(0);
        onBack();
      } else {
        setSwipeX(0);
      }
    },
    onTouchCancel: () => {
      startRef.current = null;
      setSwiping(false);
      setSwipeX(0);
    },
  };

  const progress = swiping && swipeX > 0 ? Math.min(1, swipeX / (window.innerWidth || 390)) : 0;
  const fgStyle: React.CSSProperties | undefined =
    swiping || swipeX > 0
      ? {
          transform: `translate3d(${swipeX}px, 0, 0)`,
          transition: swiping ? "none" : "transform 0.28s var(--ios-spring)",
          animation: "none",
        }
      : undefined;
  const bgStyle: React.CSSProperties | undefined =
    swiping && swipeX > 0
      ? {
          transform: `translate3d(${(-18 * (1 - progress)).toFixed(2)}%, 0, 0)`,
          opacity: Number((0.72 + 0.28 * progress).toFixed(3)),
          transition: "none",
        }
      : undefined;

  return { handlers, fgStyle, bgStyle };
}

const MobileSettingsStack: React.FC<{
  page: SettingsPageId | null;
  onOpenPage: (p: SettingsPageId) => void;
  onBack: () => void;
}> = ({ page, onOpenPage, onBack }) => {
  const { processes } = useAppStore();
  const orphanCount = processes.filter((p) => p.status === "orphan").length;
  const [renderedPage, setRenderedPage] = useState<SettingsPageId | null>(page);
  const subpage = usePresence(Boolean(page), 260);
  const swipe = useEdgeSwipeBack(Boolean(page) && !subpage.exiting, onBack);

  useEffect(() => {
    if (page) setRenderedPage(page);
  }, [page]);

  const activeDef = renderedPage ? SETTINGS_COMPONENTS[renderedPage] : null;

  return (
    <div className="m-stack-host">
      <div className="m-page" data-pushed={Boolean(page)} style={swipe.bgStyle}>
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
      </div>

      {subpage.mounted && activeDef && (
        <div
          className="m-page m-subpage"
          data-state={subpage.exiting ? "exiting" : "open"}
          style={swipe.fgStyle}
          {...swipe.handlers}
        >
          <header className="m-sub-bar">
            <button type="button" title="返回設定" onClick={onBack}>
              <ArrowLeft />
            </button>
            <h2>{activeDef.title}</h2>
          </header>
          <div className="m-scroll-body m-settings-detail">
            <activeDef.Component />
          </div>
        </div>
      )}
    </div>
  );
};

export const MobileShell: React.FC = () => {
  const { surfaceOpen } = useAppStore();
  const [tab, setTab] = useState<MobileTab>("threads");
  const [chatOpen, setChatOpen] = useState(false);
  const [settingsPage, setSettingsPage] = useState<SettingsPageId | null>(null);
  const chatPresence = usePresence(chatOpen, 260);
  const closeChat = () => {
    act.setSurfaceOpen(false);
    setChatOpen(false);
  };
  const chatSwipe = useEdgeSwipeBack(chatOpen && !chatPresence.exiting && !surfaceOpen, closeChat);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (surfaceOpen) act.setSurfaceOpen(false);
      else if (chatOpen) setChatOpen(false);
      else if (settingsPage) setSettingsPage(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [surfaceOpen, chatOpen, settingsPage]);

  const showTabBar = !chatOpen && !settingsPage;
  const tabIndex = tab === "threads" ? 0 : tab === "usage" ? 1 : 2;

  return (
    <div className="m-shell">
      <div className="m-root-layer" data-pushed={chatOpen} style={chatSwipe.bgStyle}>
        {tab === "threads" ? (
          <MobileThreadsHome
            key="threads"
            onOpenThread={(t) => {
              act.selectThread(t.id);
              act.setSurfaceOpen(false);
              setChatOpen(true);
            }}
          />
        ) : tab === "usage" ? (
          <MobileUsagePage key="usage" />
        ) : (
          <MobileSettingsStack
            key="settings"
            page={settingsPage}
            onOpenPage={setSettingsPage}
            onBack={() => setSettingsPage(null)}
          />
        )}
      </div>

      {chatPresence.mounted && (
        <main
          className="mobile-chat"
          data-state={chatPresence.exiting ? "exiting" : "open"}
          style={chatSwipe.fgStyle}
          {...chatSwipe.handlers}
        >
          <ChatPane onBackMobile={closeChat} />
        </main>
      )}

      <div className="m-dock" data-hidden={!showTabBar}>
        <nav className="m-tabbar" aria-label="主導覽">
          <span
            className="m-tabbar-pill"
            aria-hidden="true"
            style={{ transform: `translate3d(${tabIndex * 100}%, 0, 0)` }}
          />
          <button
            type="button"
            aria-current={tab === "threads" ? "page" : undefined}
            onClick={() => setTab("threads")}
          >
            <MessageSquare />
          </button>
          <button
            type="button"
            aria-current={tab === "usage" ? "page" : undefined}
            onClick={() => setTab("usage")}
          >
            <BarChart3 />
          </button>
          <button
            type="button"
            aria-current={tab === "settings" ? "page" : undefined}
            onClick={() => setTab("settings")}
          >
            <Settings />
          </button>
        </nav>

        <button
          type="button"
          className="m-fab"
          title="新對話"
          onClick={() => {
            act.startNewThread();
            act.setSurfaceOpen(false);
            setChatOpen(true);
          }}
        >
          <SquarePen />
        </button>
      </div>

      <BottomSheet
        open={surfaceOpen}
        tall
        zIndex={110}
        className="bs-surface"
        onClose={() => act.setSurfaceOpen(false)}
      >
        <SurfaceDrawer isMobileSheet />
      </BottomSheet>
    </div>
  );
};
