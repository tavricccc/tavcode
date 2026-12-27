import { X } from "lucide-react";
import React, { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { usePresence } from "../lib/usePresence";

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
  const [dragY, setDragY] = useState(0);
  const [dragging, setDragging] = useState(false);
  const dragStartRef = useRef<{ y: number; time: number } | null>(null);
  const closeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (effectiveOpen) {
      setLocalExiting(false);
      setDragY(0);
      setDragging(false);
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
    }, EXIT_MS);
  }, [localExiting, propExiting, isControlled, onClose]);

  useEffect(() => {
    if (!mounted) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        requestClose();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [mounted, requestClose]);

  const onDragStart = (e: React.PointerEvent) => {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    dragStartRef.current = { y: e.clientY, time: performance.now() };
    setDragging(true);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onDragMove = (e: React.PointerEvent) => {
    if (!dragStartRef.current) return;
    const dy = Math.max(0, e.clientY - dragStartRef.current.y);
    setDragY(dy);
  };

  const onDragEnd = (e: React.PointerEvent) => {
    if (!dragStartRef.current) return;
    const dy = Math.max(0, e.clientY - dragStartRef.current.y);
    const dt = Math.max(1, performance.now() - dragStartRef.current.time);
    const velocity = dy / dt;
    dragStartRef.current = null;
    setDragging(false);
    if (dy > 84 || velocity > 0.55) {
      setDragY(0);
      requestClose();
    } else {
      setDragY(0);
    }
  };

  if (!mounted) return null;

  const isClosing = propExiting || localExiting;
  const state = isClosing ? "exiting" : "open";

  const sheetStyle: React.CSSProperties = {
    zIndex: zIndex + 1,
    ...(dragging || dragY > 0
      ? {
          transform: `translate3d(0, ${dragY}px, 0)`,
          transition: dragging ? "none" : "transform 0.28s var(--ios-spring)",
          animation: "none",
        }
      : {}),
  };

  const backdropOpacity = dragging && dragY > 0 ? Math.max(0.15, 1 - dragY / 360) : undefined;

  return createPortal(
    <>
      <div
        className="bs-backdrop"
        data-state={state}
        style={{ zIndex, ...(backdropOpacity !== undefined ? { opacity: backdropOpacity } : {}) }}
        onClick={requestClose}
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title || "選單"}
        data-state={state}
        className={`bs-sheet ${tall ? "bs-tall" : ""} ${className}`}
        style={sheetStyle}
      >
        <div
          className="sheet-handle"
          onPointerDown={onDragStart}
          onPointerMove={onDragMove}
          onPointerUp={onDragEnd}
          onPointerCancel={onDragEnd}
          onClick={() => {
            if (dragY < 6) requestClose();
          }}
        >
          <span />
        </div>
        {(title || headerRight) && (
          <header
            className="bs-head"
            onPointerDown={onDragStart}
            onPointerMove={onDragMove}
            onPointerUp={onDragEnd}
            onPointerCancel={onDragEnd}
          >
            <div className="min-w-0 flex-1">
              {title && <h3 className="truncate">{title}</h3>}
              {subtitle && <p className="truncate">{subtitle}</p>}
            </div>
            {headerRight}
            <button
              type="button"
              className="bs-close"
              title="關閉"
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
