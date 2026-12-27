import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { appActions as act, useAppStore } from "./store/useAppStore";
import { Sidebar } from "./components/Sidebar";
import { ChatPane } from "./components/ChatPane";
import { SurfaceDrawer } from "./components/SurfaceDrawer";
import { SettingsModal } from "./components/SettingsModal";
import { UsageModal } from "./components/UsageModal";
import "./workspace.css";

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
  const { surfaceOpen, surfaceExpanded, toasts, settingsOpen, usageOpen, needsPairing } = useAppStore();
  const [pairCode, setPairCode] = useState(""),
    [pairBusy, setPairBusy] = useState(false),
    [pairError, setPairError] = useState("");
  const [phone, setPhone] = useState(innerWidth < 900),
    [mobileView, setMobileView] = useState<"home" | "chat">("home"),
    [hidden, setHidden] = useState(localStorage.hideSidebar === "1");
  useEffect(() => {
    void act.init();
    for (const k of ["--left", "--right"])
      if (localStorage[k]) document.documentElement.style.setProperty(k, localStorage[k]);
    const resize = () => setPhone(innerWidth < 900);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing) return;
      const k = e.key.toLowerCase(),
        ctrl = e.ctrlKey || e.metaKey;
      if (k === "escape") {
        if (settingsOpen) act.closeSettings();
        else if (usageOpen) act.closeUsage();
        else if (surfaceOpen) act.setSurfaceOpen(false);
        else if (phone && mobileView === "chat") setMobileView("home");
        return;
      }
      if (settingsOpen || usageOpen) return;
      if (ctrl && k === "n") {
        e.preventDefault();
        act.startNewThread();
        if (phone) {
          act.setSurfaceOpen(false);
          setMobileView("chat");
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
        const kind = ({ a: "subagents", d: "diff", f: "files" } as const)[k as "a" | "d" | "f"];
        if (kind) act.openSurface(kind);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [phone, mobileView, settingsOpen, usageOpen, surfaceOpen]);
  const toggleDesktopSidebar = () => {
    localStorage.hideSidebar = hidden ? "0" : "1";
    setHidden(!hidden);
  };
  const desktopSideVisible = !phone && !hidden;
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
              請在電腦版「設定 → 裝置與連線」產生配對碼後輸入
            </p>
          </div>
          <input
            autoFocus
            type="text"
            value={pairCode}
            onChange={(e) => setPairCode(e.target.value.toUpperCase())}
            placeholder="輸入配對碼"
            className="h-10 w-full rounded-full px-4 text-center font-mono text-[15px] tracking-widest"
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
        mobileView === "home" ? (
          <div className="mobile-home">
            <Sidebar
              isMobileHome
              onToggle={() => {}}
              onSelectMobileClose={() => {
                act.setSurfaceOpen(false);
                setMobileView("chat");
              }}
            />
          </div>
        ) : (
          <main className="mobile-chat">
            <ChatPane
              onBackMobile={() => {
                act.setSurfaceOpen(false);
                setMobileView("home");
              }}
            />
          </main>
        )
      ) : (
        <>
          {desktopSideVisible && (
            <div className="side-wrap">
              <Sidebar onToggle={toggleDesktopSidebar} />
              <Splitter left />
            </div>
          )}
          <main>
            <ChatPane onOpenMobileSidebar={desktopSideVisible ? undefined : toggleDesktopSidebar} />
          </main>
        </>
      )}
      {surfaceOpen &&
        (phone ? (
          <>
            <div className="sheet-backdrop" onClick={() => act.setSurfaceOpen(false)} />
            <div className="sheet-drawer">
              <div className="sheet-handle" onClick={() => act.setSurfaceOpen(false)}>
                <span />
              </div>
              <SurfaceDrawer isMobileSheet />
            </div>
          </>
        ) : (
          <div className={"drawer " + (surfaceExpanded ? "wide" : "")}>
            {!surfaceExpanded && <Splitter />}
            <SurfaceDrawer />
          </div>
        ))}
      {settingsOpen && <SettingsModal />}
      {usageOpen && <UsageModal />}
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
