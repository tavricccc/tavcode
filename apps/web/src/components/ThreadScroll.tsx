import { useLayoutEffect, useRef, useState, type ReactNode } from "react";

export function ThreadScroll({ className, children }: { className: string; children: ReactNode }) {
  const list = useRef<HTMLDivElement>(null);
  const grip = useRef<HTMLDivElement>(null);
  const offset = useRef(0);
  const [preview, setPreview] = useState("");
  useLayoutEffect(() => {
    const el = list.current!;
    const thumb = grip.current!;
    const sync = () => {
      const range = el.scrollHeight - el.clientHeight;
      thumb.hidden = range <= 0;
      if (range <= 0) return;
      const travel = thumb.parentElement!.clientHeight - thumb.offsetHeight;
      thumb.style.top = Math.max(0, Math.min(1, el.scrollTop / range)) * travel + "px";
    };
    const observer = new ResizeObserver(sync);
    observer.observe(el);
    observer.observe(el.firstElementChild!);
    el.addEventListener("scroll", sync);
    sync();
    return () => {
      observer.disconnect();
      el.removeEventListener("scroll", sync);
    };
  }, []);
  return (
    <div className="thread-scroll">
      <div ref={list} className={className}><div>{children}</div></div>
      <div className="thread-track">
        <div ref={grip} className="thread-grip" data-dragging={preview ? "" : undefined}
          onPointerDown={e => {
            if (!e.isPrimary || e.button !== 0) return;
            e.preventDefault();
            e.currentTarget.setPointerCapture(e.pointerId);
            offset.current = e.clientY - e.currentTarget.getBoundingClientRect().top;
          }}
          onPointerMove={e => {
            const thumb = e.currentTarget;
            if (!thumb.hasPointerCapture(e.pointerId)) return;
            const el = list.current!;
            const track = thumb.parentElement!.getBoundingClientRect();
            const ratio = (e.clientY - track.top - offset.current) / Math.max(1, track.height - thumb.offsetHeight);
            el.scrollTop = Math.max(0, Math.min(1, ratio)) * (el.scrollHeight - el.clientHeight);
            const box = el.getBoundingClientRect();
            const rows = el.firstElementChild!.getBoundingClientRect();
            const y = Math.max(rows.top + 1, Math.min(rows.bottom - 1, track.bottom - 1, e.clientY));
            const row = document.elementFromPoint(box.left + box.width / 2, y)?.closest("button");
            setPreview(row && el.contains(row) ? row.querySelector("strong")?.textContent || "" : "");
          }}
          onLostPointerCapture={() => setPreview("")}>
          {preview && <div className="turns-preview"><span className="turns-preview-text">{preview}</span></div>}
        </div>
      </div>
    </div>
  );
}
