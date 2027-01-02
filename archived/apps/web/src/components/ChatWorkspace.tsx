import { Columns2, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type DragEvent } from "react";
import {
  firstVisiblePane, insertPane, MAX_PANES, MIN_PANE_WIDTH, paneCapacity, resizePair, retainPanes,
  THREAD_DRAG_TYPE, type PaneId,
} from "../lib/chatLayout";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { ChatPane } from "./ChatPane";
import { Sidebar } from "./Sidebar";

interface WorkspaceProps {
  sidebar: boolean;
  toggleSidebar: () => void;
  collapseSidebar: (count: number) => void;
  children: React.ReactNode;
}

export function ChatWorkspace({ sidebar, toggleSidebar, collapseSidebar, children }: WorkspaceProps) {
  const state = useAppStore();
  const { paneIds, activeThreadId: active, settingsOpen, usageOpen } = state;
  const blocked = settingsOpen || usageOpen;
  const main = useRef<HTMLElement>(null);
  const side = useRef<HTMLDivElement>(null);
  const [{ width, sideWidth }, setWidth] = useState({ width: 0, sideWidth: 0 });
  const [start, setStart] = useState(0);
  const [sizes, setSizes] = useState<number[]>([]);
  const [dragId, setDragId] = useState<PaneId>(null);
  const [drop, setDrop] = useState<{ id: PaneId; after: boolean } | null>(null);
  const resize = useRef<{ x: number; widths: number[] } | null>(null);
  useLayoutEffect(() => {
    const measure = () => setWidth({
      width: main.current!.getBoundingClientRect().width,
      sideWidth: side.current!.getBoundingClientRect().width,
    });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(main.current!);
    observer.observe(side.current!);
    return () => observer.disconnect();
  }, []);

  const count = paneIds.length;
  const capacity = paneCapacity(width);
  const first = firstVisiblePane(paneIds.indexOf(active), count, capacity, start);
  const visible = paneIds.slice(first, first + capacity);
  const folded = count > visible.length;
  useLayoutEffect(() => setStart(first), [first]);
  useLayoutEffect(() => setSizes([]), [visible.length]);

  // The sidebar can yield space for a split on smaller laptops.
  const limit = paneCapacity(width + (sidebar ? sideWidth : 0));
  const full = count >= limit;
  const reason = count >= MAX_PANES ? `最多同時開啟 ${MAX_PANES} 欄` : "空間不足，請加寬視窗或收合工作面板";
  function focusEditor() {
    requestAnimationFrame(() => {
      main.current?.querySelector<HTMLElement>('[data-focused="true"] .composer-editor')?.focus({ preventScroll: true });
    });
  }
  function focus(id: PaneId) {
    if (active !== id) act.selectThread(id);
  }
  function split(id: PaneId, target = active, after = true) {
    if (paneIds.includes(id) && !dragId) {
      focus(id);
      if (id === null) act.toast("已有新對話，從側欄拖入其他對話即可分割");
    } else {
      const layout = insertPane(state, id, target, after, limit);
      if (!layout) return act.toast(reason);
      if (layout.paneIds.length > capacity && layout.paneIds.length > count) collapseSidebar(layout.paneIds.length);
      act.setChatLayout(layout);
    }
    focusEditor();
  }
  function close(id: PaneId) {
    if (count === 1) return;
    act.setChatLayout(retainPanes(state, p => p !== id));
    focusEditor();
  }
  function cycle(direction: number) {
    focus(paneIds[(paneIds.indexOf(active) + direction + count) % count]);
    focusEditor();
  }
  useEffect(() => {
    if (blocked) return;
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing || !(e.ctrlKey || e.metaKey) || document.querySelector('[role="dialog"]')) return;
      if (!e.altKey && (e.code === "Backslash" || e.key === "\\")) {
        e.preventDefault();
        if (!e.repeat) e.shiftKey ? close(active) : split(null);
      } else if (e.altKey && !e.shiftKey && count > 1 && ["ArrowLeft", "ArrowRight"].includes(e.key)) {
        e.preventDefault();
        cycle(e.key === "ArrowLeft" ? -1 : 1);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

  // Stable handlers keep the memoised sidebar rows from rendering on every update.
  const latestSplit = useRef(split);
  latestSplit.current = split;
  const splitThread = useCallback((id: string) => latestSplit.current(id), []);
  const dragThread = useCallback((id: PaneId) => {
    setDragId(id);
    setDrop(null);
  }, []);
  const blockedDrop = full && !paneIds.includes(dragId);
  function drag(e: DragEvent<HTMLDivElement>, id: PaneId) {
    if (!dragId || !e.dataTransfer.types.includes(THREAD_DRAG_TYPE)) return;
    e.preventDefault();
    const rect = e.currentTarget.getBoundingClientRect();
    const after = e.clientX >= rect.left + rect.width / 2;
    if (e.type === "drop") {
      if (e.dataTransfer.getData(THREAD_DRAG_TYPE) === dragId) split(dragId, id, after);
      dragThread(null);
    } else {
      e.dataTransfer.dropEffect = blockedDrop || id === dragId ? "none" : "move";
      if (drop?.id !== id || drop.after !== after) setDrop({ id, after });
    }
  }
  function widths() {
    return Array.from(main.current!.querySelectorAll<HTMLElement>(".chat-pane:not([hidden])"), p => p.getBoundingClientRect().width);
  }
  function adjust(index: number, delta: number, original = widths()) {
    setSizes(resizePair(original, index, delta).map(w => Math.max(0, w - MIN_PANE_WIDTH)));
  }

  return (
    <>
      <div ref={side} className="side-wrap" data-open={sidebar} inert={!sidebar || blocked}>
        <Sidebar onToggle={toggleSidebar} onSplit={splitThread} onDragThread={dragThread}
          openPanes={count > 1 ? paneIds : undefined} />
        {children}
      </div>
      <main ref={main} className="chat-workspace" inert={blocked} data-multiple={visible.length > 1}
        onDragLeave={e => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDrop(null); }}>
        {paneIds.map((id, i) => {
          const index = i - first;
          const last = index === visible.length - 1;
          const activeDrop = drop?.id === id && dragId && dragId !== id;
          return (
            <div className="chat-pane" key={id ?? "new"} hidden={index < 0 || index >= visible.length}
              style={visible.length > 1 ? { flexBasis: MIN_PANE_WIDTH, flexGrow: sizes[index] ?? 1 } : undefined}
              data-focused={id === active} data-last={last}
              onPointerDownCapture={e => { if (!(e.target as Element).closest("[data-pane-control]")) focus(id); }}
              onFocusCapture={e => { if (!e.target.closest("[data-pane-control]")) focus(id); }}
              onDragOverCapture={e => drag(e, id)} onDropCapture={e => drag(e, id)}>
              <ChatPane paneId={id} lastPane={last} onOpenMobileSidebar={!sidebar && index === 0 ? toggleSidebar : undefined}
                paneControls={<>
                  {folded && last && (
                    <button data-pane-control="" className="pane-count" onClick={() => cycle(1)}
                      aria-label="切換對話欄" aria-keyshortcuts="Control+Alt+ArrowLeft Control+Alt+ArrowRight"
                      title="切換對話欄 (Ctrl+Alt+← / →)">{paneIds.indexOf(active) + 1} / {count}</button>
                  )}
                  {id !== null && !paneIds.includes(null) && (
                    <button className="pane-split" aria-label="向右分割" aria-disabled={full} aria-keyshortcuts="Control+Backslash"
                      title={full ? reason : "向右分割 (Ctrl+\\) · 也可從側欄拖入對話"}
                      onClick={() => split(null, id)}><Columns2 /></button>
                  )}
                  {count > 1 && (
                    <button data-pane-control="" aria-label="關閉此欄" title={"關閉此欄 (Ctrl+Shift+\\)"} aria-keyshortcuts="Control+Shift+Backslash"
                      onClick={() => close(id)}><X /></button>
                  )}
                </>} />
              {!last && index >= 0 && index < visible.length && (
                <div className="pane-divider" data-pane-control="" role="separator" aria-orientation="vertical"
                  aria-label="調整對話欄寬" tabIndex={0} title="拖曳或按左右鍵調整欄寬，按兩下均分"
                  onPointerDown={e => {
                    if (e.button !== 0) return;
                    e.preventDefault();
                    resize.current = { x: e.clientX, widths: widths() };
                    e.currentTarget.setPointerCapture(e.pointerId);
                  }}
                  onPointerMove={e => {
                    if (resize.current && e.currentTarget.hasPointerCapture(e.pointerId))
                      adjust(index, e.clientX - resize.current.x, resize.current.widths);
                  }}
                  onLostPointerCapture={() => { resize.current = null; }}
                  onDoubleClick={() => setSizes([])}
                  onKeyDown={e => {
                    if (e.key === "Enter") setSizes([]);
                    else if (e.key === "ArrowLeft" || e.key === "ArrowRight") adjust(index, e.key === "ArrowLeft" ? -24 : 24);
                    else return;
                    e.preventDefault();
                  }} />
              )}
              {activeDrop && (
                <div className="pane-drop" data-side={blockedDrop ? "full" : drop.after ? "right" : "left"}>
                  <span><Columns2 />{blockedDrop ? reason : drop.after ? "在右側開啟" : "在左側開啟"}</span>
                </div>
              )}
            </div>
          );
        })}
      </main>
    </>
  );
}
