import { X } from "lucide-react";
import React, { useEffect } from "react";
import { createPortal } from "react-dom";

interface BottomSheetProps {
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

export const BottomSheet: React.FC<BottomSheetProps> = ({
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
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return createPortal(
    <>
      <div
        className="bs-backdrop"
        style={{ zIndex }}
        onClick={onClose}
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title || "選單"}
        className={`bs-sheet ${tall ? "bs-tall" : ""} ${className}`}
        style={{ zIndex: zIndex + 1 }}
      >
        <div className="sheet-handle" onClick={onClose}>
          <span />
        </div>
        {(title || headerRight) && (
          <header className="bs-head">
            <div className="min-w-0 flex-1">
              {title && <h3 className="truncate">{title}</h3>}
              {subtitle && <p className="truncate">{subtitle}</p>}
            </div>
            {headerRight}
            <button type="button" className="bs-close" title="關閉" onClick={onClose}>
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
