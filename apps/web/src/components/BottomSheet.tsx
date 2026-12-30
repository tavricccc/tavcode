import { X } from "lucide-react";
import React, { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { themedMs, usePresence } from "../lib/usePresence";

interface BottomSheetProps {
  /** Controlled open state for smooth exit animations. Defaults to true for legacy conditional mounts. */
  open?: boolean;
  title?: string;
  subtitle?: string;
  headerRight?: React.ReactNode;
  footer?: React.ReactNode;
  tall?: boolean;
  zIndex?: number;
  className?: string;
  onClose: () => void;
  children: React.ReactNode;
}

const EXIT_MS = 240;
/** The whole top of a sheet drags it, including the bars that surfaces draw themselves. */
const DRAG_AREA = ".sheet-handle, .bs-head, .m-surface-bar, .file-preview > header";

export const BottomSheet: React.FC<BottomSheetProps> = ({
  open,
  title,
  subtitle,
  headerRight,
  footer,
  tall = false,
  zIndex = 110,
  className = "",
  onClose,
  children,
}) => {
  const isControlled = open !== undefined;
  const effectiveOpen = isControlled ? open : true;
  const { mounted, exiting: propExiting } = usePresence(effectiveOpen, EXIT_MS);
  const [localExiting, setLocalExiting] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const backdrop = useRef<HTMLDivElement>(null);
  const dragStartRef = useRef<{ id: number; x: number; y: number; time: number } | null>(null);
  const moved = useRef(false);
  const closeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (effectiveOpen) {
      setLocalExiting(false);
      dragStartRef.current = null;
      panel.current?.style.removeProperty("--slide-y");
      backdrop.current?.style.removeProperty("--shade");
    }
  }, [effectiveOpen]);

  useEffect(() => {
    return () => {
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
    };
  }, []);

  const requestClose = useCallback(() => {
    if (localExiting || propExiting) return;
    if (isControlled) {
      onClose();
      return;
    }
    setLocalExiting(true);
    if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      onClose();
    }, themedMs(EXIT_MS));
  }, [localExiting, propExiting, isControlled, onClose]);

  useEffect(() => {
    if (!mounted) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !e.isComposing) {
        const sheets = document.querySelectorAll('.bs-sheet[data-state="open"]');
        if (sheets[sheets.length - 1] !== panel.current) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        requestClose();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [mounted, requestClose]);

  const dragHandlers = {
    onPointerDown(e: React.PointerEvent) {
      const target = e.target as Element;
      moved.current = false;
      // React also reports presses in sheets opened from this one.
      if (!e.isPrimary || e.button !== 0 || !panel.current?.contains(target)) return;
      if (!target.closest(DRAG_AREA) || target.closest("input,textarea,select")) return;
      dragStartRef.current = { id: e.pointerId, x: e.clientX, y: e.clientY, time: performance.now() };
    },
    onPointerMove(e: React.PointerEvent) {
      const start = dragStartRef.current;
      if (!start || start.id !== e.pointerId) return;
      const dy = e.clientY - start.y;
      if (!panel.current) return;
      if (!moved.current) {
        const dx = Math.abs(e.clientX - start.x);
        if (Math.max(dx, Math.abs(dy)) < 6) return;
        // Sideways scrolls the tabs.
        if (dx > Math.abs(dy)) {
          dragStartRef.current = null;
          return;
        }
        // Not before: a tap has to reach the button under the finger.
        moved.current = true;
        panel.current.setPointerCapture(e.pointerId);
      }
      panel.current.style.transition = "none";
      panel.current.style.setProperty("--slide-y", Math.max(0, dy) + "px");
      backdrop.current?.style.setProperty("--shade", String(Math.min(1, Math.max(0.15, 1 - dy / 360))));
    },
    onPointerUp: finishDrag,
    onPointerCancel: finishDrag,
    onLostPointerCapture(e: React.PointerEvent) {
      // A finger is first captured by what it touched; losing that is not the end.
      if (e.target === panel.current) finishDrag(e);
    },
    onClickCapture(e: React.MouseEvent) {
      if (!moved.current || !panel.current?.contains(e.target as Node)) return;
      moved.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  };

  function finishDrag(e: React.PointerEvent) {
    const start = dragStartRef.current;
    if (!start || start.id !== e.pointerId) return;
    dragStartRef.current = null;
    const dy = e.clientY - start.y;
    const velocity = dy / Math.max(1, performance.now() - start.time);
    const cancelled = e.type !== "pointerup";
    panel.current?.style.removeProperty("transition");
    if (!cancelled && moved.current && (dy > 84 || (dy > 24 && velocity > 0.55))) {
      requestClose();
    } else if (moved.current) {
      panel.current?.style.setProperty("--slide-y", "0px");
      backdrop.current?.style.setProperty("--shade", "1");
    }
  }

  if (!mounted) return null;
  const state = propExiting || localExiting ? "exiting" : "open";

  return createPortal(
    <>
      <div
        className="bs-backdrop"
        data-state={state}
        ref={backdrop}
        style={{ zIndex }}
        onClick={requestClose}
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title || "選單"}
        data-state={state}
        className={`bs-sheet ${tall ? "bs-tall" : ""} ${className}`}
        ref={panel}
        style={{ zIndex: zIndex + 1 }}
        {...dragHandlers}
      >
        <div
          className="sheet-handle"
          onClick={requestClose}
        >
          <span />
        </div>
        {(title || headerRight) && (
          <header className="bs-head">
            <div className="min-w-0 flex-1">
              {title && <h3 className="truncate">{title}</h3>}
              {subtitle && <p className="truncate">{subtitle}</p>}
            </div>
            {headerRight}
            <button
              type="button"
              className="bs-close"
              aria-label="關閉"
              onClick={requestClose}
            >
              <X />
            </button>
          </header>
        )}
        <div className="bs-body">{children}</div>
        {footer && <footer className="bs-footer">{footer}</footer>}
      </div>
    </>,
    document.body,
  );
};
