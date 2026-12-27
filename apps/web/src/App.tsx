import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { appActions, useAppStore } from "./store/useAppStore";
import { Sidebar } from "./components/Sidebar";
import { ChatPane } from "./components/ChatPane";
import { SurfaceDrawer } from "./components/SurfaceDrawer";
import { SettingsModal } from "./components/SettingsModal";
import { UsageModal } from "./components/UsageModal";

function useIsNarrow(): boolean {
  const [narrow, setNarrow] = useState(() =>
    typeof window !== "undefined" ? window.matchMedia("(max-width: 899px)").matches : false
  );

  useEffect(() => {
    const mq = window.matchMedia("(max-width: 899px)");
    const update = () => setNarrow(mq.matches);
    update();
    mq.addEventListener("change", update);
    return () => mq.removeEventListener("change", update);
  }, []);

  return narrow;
}

export const App: React.FC = () => {
  const { surfaceOpen, surfaceExpanded, toasts } = useAppStore();
  const isNarrow = useIsNarrow();
  const [mobileSidebarOpen, setMobileSidebarOpen] = useState(false);

  useEffect(() => {
    void appActions.init();
  }, []);

  // Global keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n" && !e.shiftKey) {
        e.preventDefault();
        appActions.startNewThread();
      } else if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        appActions.openSettings("general");
      } else if (e.key === "Escape") {
        const s = appActions.getState();
        if (s.settingsOpen) appActions.closeSettings();
        else if (s.usageOpen) appActions.closeUsage();
        else if (mobileSidebarOpen) setMobileSidebarOpen(false);
        else if (isNarrow && s.surfaceOpen) appActions.setSurfaceOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [mobileSidebarOpen, isNarrow]);

  return (
    <div className="relative flex h-full w-full overflow-hidden" style={{ background: "var(--canvas)" }}>
      {/* Single-mount Left Sidebar (inline on >=900px, slide-over on <900px) */}
      {!isNarrow ? (
        <div className="h-full w-[268px] shrink-0">
          <Sidebar />
        </div>
      ) : (
        mobileSidebarOpen && (
          <div className="fixed inset-0 z-40 flex">
            <div
              className="modal-backdrop absolute inset-0"
              onClick={() => setMobileSidebarOpen(false)}
            />
            <div className="relative z-10 h-full w-[284px] max-w-[85vw] shadow-2xl">
              <Sidebar onSelectMobileClose={() => setMobileSidebarOpen(false)} />
            </div>
          </div>
        )
      )}

      {/* Center Conversation Pane */}
      <main className="flex h-full min-w-0 flex-1">
        <ChatPane
          onOpenMobileSidebar={isNarrow ? () => setMobileSidebarOpen(true) : undefined}
        />
      </main>

      {/* Single-mount Right Tabbed Surface Drawer */}
      {surfaceOpen &&
        (!isNarrow ? (
          <div
            className={`h-full shrink-0 ${
              surfaceExpanded ? "w-[52vw] min-w-[460px]" : "w-[380px] xl:w-[440px]"
            }`}
          >
            <SurfaceDrawer />
          </div>
        ) : (
          <div className="fixed inset-0 z-40 flex justify-end">
            <div
              className="modal-backdrop absolute inset-0"
              onClick={() => appActions.setSurfaceOpen(false)}
            />
            <div className="relative z-10 h-full w-full max-w-[440px] shadow-2xl">
              <SurfaceDrawer />
            </div>
          </div>
        ))}

      {/* Modals */}
      <SettingsModal />
      <UsageModal />

      {/* Toast stack */}
      {toasts.length > 0 && (
        <div className="pointer-events-none fixed bottom-4 right-4 z-[60] flex flex-col gap-2">
          {toasts.map((t) => (
            <div
              key={t.id}
              className="pointer-events-auto flex items-center gap-2 rounded-full border px-3.5 py-2 text-[12.5px] shadow-lg"
              style={{
                background: "var(--surface-overlay)",
                borderColor:
                  t.tone === "error"
                    ? "color-mix(in srgb, var(--error) 45%, var(--border))"
                    : "var(--border)",
                color: t.tone === "error" ? "var(--error)" : "var(--text)",
              }}
            >
              <span>{t.message}</span>
              <button
                type="button"
                onClick={() => appActions.dismissToast(t.id)}
                className="rounded-full p-0.5 opacity-60 hover:opacity-100"
              >
                <X className="h-3 w-3" />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
