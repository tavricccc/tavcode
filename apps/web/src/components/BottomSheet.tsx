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
  const dragStartRef = useRef<{ id: number; y: number; time: number } | null>(null);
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
      if (!e.isPrimary || e.button !== 0 || (e.target as Element).closest("button,input,a")) return;
      moved.current = false;
      dragStartRef.current = { id: e.pointerId, y: e.clientY, time: performance.now() };
      e.currentTarget.setPointerCapture(e.pointerId);
    },
    onPointerMove(e: React.PointerEvent) {
      const start = dragStartRef.current;
      if (!start || start.id !== e.pointerId) return;
      const dy = e.clientY - start.y;
      if (Math.abs(dy) >= 6) moved.current = true;
      if (!moved.current || !panel.current) return;
      panel.current.style.transition = "none";
      panel.current.style.setProperty("--slide-y", Math.max(0, dy) + "px");
      backdrop.current?.style.setProperty("--shade", String(Math.min(1, Math.max(0.15, 1 - dy / 360))));
    },
    onPointerUp: finishDrag,
    onPointerCancel: finishDrag,
    onLostPointerCapture: finishDrag,
  };

  function finishDrag(e: React.PointerEvent) {
    const start = dragStartRef.current;
    if (!start || start.id !== e.pointerId) return;
    dragStartRef.current = null;
    const dy = e.clientY - start.y;
    const velocity = dy / Math.max(1, performance.now() - start.time);
    const cancelled = e.type !== "pointerup";
    if (cancelled || Math.abs(dy) >= 6) moved.current = true;
    panel.current?.style.removeProperty("transition");
    if (!cancelled && (dy > 84 || (dy > 24 && velocity > 0.55))) {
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
      >
        <div
          className="sheet-handle"
          {...dragHandlers}
          onClick={() => {
            if (!moved.current) requestClose();
          }}
        >
          <span />
        </div>
        {(title || headerRight) && (
          <header
            className="bs-head"
            {...dragHandlers}
          >
            <div className="min-w-0 flex-1">
              {title && <h3 className="truncate">{title}</h3>}
              {subtitle && <p className="truncate">{subtitle}</p>}
            </div>
            {headerRight}
            <button
              type="button"
              className="bs-close"
              aria-label="關閉"
              onPointerDown={(e) => e.stopPropagation()}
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
