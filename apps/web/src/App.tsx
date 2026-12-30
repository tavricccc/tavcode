import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { usePresence } from "./lib/usePresence";
import { entry, selectEntry } from "./lib/connections";
import { parseNotificationHash } from "./lib/webNotifications";
import { appActions as act, useAppStore } from "./store/useAppStore";
import { ChatWorkspace } from "./components/ChatWorkspace";
import { SurfaceDrawer } from "./components/SurfaceDrawer";
import { MobileShell } from "./components/MobileShell";
import { SettingsModal } from "./components/SettingsModal";
import { UsageModal } from "./components/UsageModal";
import "./workspace.css";
import "./fileIcons.css";

function Splitter({ left = false }: { left?: boolean }) {
  const name = left ? "--left" : "--right";
  return (
    <div
      className="grip"
      title="拖曳調整寬度，按兩下還原"
      onDoubleClick={() => {
        document.documentElement.style.removeProperty(name);
        localStorage.removeItem(name);
      }}
      onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
      onPointerMove={(e) => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
        const size = Math.round(left ? e.clientX : innerWidth - e.clientX) + "px";
        document.documentElement.style.setProperty(name, size);
        localStorage.setItem(name, size);
      }}
    />
  );
}
export function App() {
  const { surfaceOpen, surfaceExpanded, toasts, settingsOpen, usageOpen, needsPairing, paneIds } = useAppStore();
  const [pairHost, setPairHost] = useState(() => entry()),
    [pairCode, setPairCode] = useState(""),
    [pairBusy, setPairBusy] = useState(false),
    [pairError, setPairError] = useState("");
  const [phone, setPhone] = useState(innerWidth < 900),
    [hidden, setHidden] = useState(localStorage.hideSidebar === "1");
  const [collapseAt, setCollapseAt] = useState(0);
  useEffect(() => {
    if (paneIds.length < collapseAt) setCollapseAt(0);
  }, [paneIds.length, collapseAt]);
  useEffect(() => {
    const openFromHash = () => {
      const target = parseNotificationHash(location.hash);
      if (!target) return;
      history.replaceState(null, "", location.pathname + location.search);
      act.openThreadFromNotification(target.threadId, target.environmentId);
    };
    const onPushMessage = (event: MessageEvent) => {
      if (event.data?.type === "OPEN_THREAD" && typeof event.data.threadId === "string") {
        act.openThreadFromNotification(event.data.threadId, event.data.environmentId);
      } else if (event.data?.type === "PUSH_SUBSCRIPTION_CHANGED") {
        act.recoverWebPush();
      }
    };
    navigator.serviceWorker?.addEventListener("message", onPushMessage);
    window.addEventListener("hashchange", openFromHash);
    openFromHash();
    void act.init().then(() => {
      openFromHash();
    });
    for (const k of ["--left", "--right"])
      if (localStorage[k]) document.documentElement.style.setProperty(k, localStorage[k]);
    const resize = () => setPhone(innerWidth < 900);
    window.addEventListener("resize", resize);
    return () => {
      navigator.serviceWorker?.removeEventListener("message", onPushMessage);
      window.removeEventListener("hashchange", openFromHash);
      window.removeEventListener("resize", resize);
    };
  }, []);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing) return;
      const k = e.key.toLowerCase(),
        ctrl = e.ctrlKey || e.metaKey;
      if (k === "escape") {
        if (settingsOpen) return;
        else if (usageOpen) act.closeUsage();
        else if (surfaceOpen) act.setSurfaceOpen(false);
        return;
      }
      if (settingsOpen || usageOpen) return;
      if (ctrl && k === "n") {
        e.preventDefault();
        act.startNewThread();
        if (phone) {
          act.setSurfaceOpen(false);
          window.dispatchEvent(new Event("tavcode-open-chat"));
        }
      } else if (ctrl && k === ",") {
        e.preventDefault();
        act.openSettings();
      } else if (
        !ctrl &&
        !e.altKey &&
        !phone &&
        surfaceOpen &&
        !(e.target as Element)?.closest?.("input,textarea,select,[contenteditable]")
      ) {
        const kind = ({ b: "tasks", a: "subagents", d: "diff", f: "files" } as const)[k as "b" | "a" | "d" | "f"];
        if (kind) act.openSurface(kind);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [phone, settingsOpen, usageOpen, surfaceOpen]);
  const toggleDesktopSidebar = () => {
    if (collapseAt) return setCollapseAt(0);
    localStorage.hideSidebar = hidden ? "0" : "1";
    setHidden(!hidden);
  };
  const desktopSideVisible = !phone && !hidden && !collapseAt;
  const drawerPresence = usePresence(!phone && surfaceOpen, 220);
  const settingsPresence = usePresence(!phone && settingsOpen, 220);
  const usagePresence = usePresence(!phone && usageOpen, 220);
  if (needsPairing) {
    return (
      <div className="desk items-center justify-center p-6">
        <form
          className="w-full max-w-sm space-y-4 rounded-3xl p-6"
          style={{ background: "var(--muted)" }}
          onSubmit={async (e) => {
            e.preventDefault();
            if (!pairCode.trim() || pairBusy) return;
            setPairBusy(true);
            setPairError("");
            try {
              const target = pairHost.trim().replace(/\/+$/, "");
              if (target) selectEntry(target);
              await act.redeemPairingCode(pairCode);
              setPairCode("");
            } catch (err) {
              setPairError(err instanceof Error ? err.message : "配對碼無效或已過期");
            } finally {
              setPairBusy(false);
            }
          }}
        >
          <div className="space-y-1 text-center">
            <h1 className="text-[18px] font-semibold">連線到 tavcode</h1>
            <p className="text-[12.5px]" style={{ color: "var(--text-muted)" }}>
              在任一台電腦的「設定 → 裝置與連線」產生配對碼，輸入主機網址與配對碼即可連線
            </p>
          </div>
          <input
            type="url"
            value={pairHost}
            onChange={(e) => setPairHost(e.target.value)}
            placeholder="主機網址（例如 https://pc.example.com）"
            className="h-10 w-full rounded-(--pill) px-4 text-center text-[13.5px]"
            style={{ background: "var(--canvas)", color: "var(--text)" }}
          />
          <input
            type="text"
            value={pairCode}
            onChange={(e) => setPairCode(e.target.value.toUpperCase())}
            placeholder="輸入配對碼"
            className="h-10 w-full rounded-(--pill) px-4 text-center text-[15px] tracking-widest tabular-nums"
            style={{ background: "var(--canvas)", color: "var(--text)" }}
          />
          {pairError && <p className="minus text-center text-[12px]">{pairError}</p>}
          <button
            type="submit"
            disabled={pairBusy || !pairCode.trim()}
            className="folder-confirm w-full justify-center"
          >
            {pairBusy ? "驗證中…" : "連線"}
          </button>
        </form>
      </div>
    );
  }
  return (
    <div
      className={
        "desk " +
        (window.tavcodeDesktop && navigator.userAgent.includes("Windows") ? "windows " : "") +
        (!phone && surfaceOpen ? "split " : "") +
        (desktopSideVisible ? "with-side" : "")
      }
    >
      {phone ? (
        <MobileShell />
      ) : (
        <>
          <ChatWorkspace sidebar={desktopSideVisible} toggleSidebar={toggleDesktopSidebar} collapseSidebar={setCollapseAt}>
            <Splitter left />
          </ChatWorkspace>
          <div
            className={"drawer " + (surfaceExpanded ? "wide" : "")}
            data-open={surfaceOpen}
            inert={!surfaceOpen || settingsOpen || usageOpen}
          >
            {drawerPresence.mounted && (
              <>
                {!surfaceExpanded && <Splitter />}
                <SurfaceDrawer />
              </>
            )}
          </div>
          {settingsPresence.mounted && <SettingsModal exiting={settingsPresence.exiting} />}
          {usagePresence.mounted && <UsageModal exiting={usagePresence.exiting} />}
        </>
      )}
      <div className="notices">
        {toasts.map((t) => (
          <button key={t.id} onClick={() => act.dismissToast(t.id)}>
            {t.message}
            <X />
          </button>
        ))}
      </div>
    </div>
  );
}
