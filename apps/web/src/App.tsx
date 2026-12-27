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
  const { surfaceOpen, surfaceExpanded, toasts, settingsOpen, usageOpen } = useAppStore();
  const [phone, setPhone] = useState(innerWidth < 900),
    [drawer, setDrawer] = useState(false),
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
        else if (drawer) setDrawer(false);
        else act.setSurfaceOpen(false);
        return;
      }
      if (settingsOpen || usageOpen) return;
      if (ctrl && k === "n") {
        e.preventDefault();
        act.startNewThread();
        setDrawer(false);
        if (phone) act.setSurfaceOpen(false);
      } else if (ctrl && k === ",") {
        e.preventDefault();
        act.openSettings();
      } else if (
        !ctrl &&
        !e.altKey &&
        !drawer &&
        surfaceOpen &&
        !(e.target as Element)?.closest?.("input,textarea,select,[contenteditable]")
      ) {
        const kind = ({ a: "subagents", d: "diff", f: "files" } as const)[k as "a" | "d" | "f"];
        if (kind) act.openSurface(kind);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [drawer, phone, settingsOpen, usageOpen, surfaceOpen]);
  const toggle = () => {
    if (phone) setDrawer(!drawer);
    else {
      localStorage.hideSidebar = hidden ? "0" : "1";
      setHidden(!hidden);
    }
  };
  const visible = phone ? drawer : !hidden;
  return (
    <div
      className={
        "desk " +
        (window.tavcodeDesktop && navigator.userAgent.includes("Windows") ? "windows " : "") +
        (surfaceOpen ? "split " : "") +
        (visible ? "with-side" : "")
      }
    >
      {phone && drawer && <div className="modal-backdrop fixed inset-0 z-40" onClick={toggle} />}
      {visible && (
        <div className="side-wrap">
          <Sidebar onToggle={toggle} onSelectMobileClose={phone ? () => setDrawer(false) : undefined} />
          {!phone && <Splitter left />}
        </div>
      )}
      <main>
        <ChatPane onOpenMobileSidebar={visible ? undefined : toggle} />
      </main>
      {surfaceOpen && (
        <div className={"drawer " + (surfaceExpanded ? "wide" : "")}>
          {!phone && !surfaceExpanded && <Splitter />}
          <SurfaceDrawer />
        </div>
      )}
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
