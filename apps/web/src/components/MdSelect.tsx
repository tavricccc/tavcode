import { Check, ChevronDown } from "lucide-react";
import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useIsMobile } from "../lib/useIsMobile";
import { usePresence } from "../lib/usePresence";
import { BottomSheet } from "./BottomSheet";

export interface MdSelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

interface MdSelectProps {
  value: string;
  options: MdSelectOption[];
  onChange: (value: string) => void;
  ariaLabel?: string;
  className?: string;
  disabled?: boolean;
  placement?: "top" | "bottom";
  align?: "left" | "right";
}

export const MdSelect: React.FC<MdSelectProps> = ({
  value,
  options,
  onChange,
  ariaLabel,
  className = "",
  disabled = false,
  placement = "bottom",
  align = "right",
}) => {
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const desktopMenu = usePresence(open && !isMobile, 180);
  const [pos, setPos] = useState<React.CSSProperties>({});
  const wrapRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const active = options.find((o) => o.value === value) ?? options[0];

  useLayoutEffect(() => {
    if (!open || isMobile || !wrapRef.current || !desktopMenu.mounted) return;
    const update = () => {
      const rect = wrapRef.current?.getBoundingClientRect();
      if (!rect) return;
      const gap = 8;
      const menu = menuRef.current;
      const minWidth = Math.min(Math.max(152, rect.width), innerWidth - gap * 2);
      const width = Math.max(minWidth, menu?.offsetWidth ?? 0);
      const height = Math.min(240, menu?.scrollHeight ?? 240);
      const below = innerHeight - rect.bottom - gap * 2;
      const above = rect.top - gap * 2;
      const top = placement === "top" ? above >= height || above >= below : below < height && above > below;
      const x = align === "left" ? rect.left : rect.right - width;
      const next: React.CSSProperties = {
        minWidth,
        maxWidth: innerWidth - gap * 2,
        maxHeight: Math.max(0, Math.min(240, top ? above : below)),
        left: Math.max(gap, Math.min(x, innerWidth - width - gap)),
        ...(top ? { bottom: innerHeight - rect.top + gap } : { top: rect.bottom + gap }),
      };
      setPos(next);
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [open, isMobile, placement, align, desktopMenu.mounted]);

  useEffect(() => {
    if (!open || isMobile) return;
    const onPointer = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!wrapRef.current?.contains(target) && !menuRef.current?.contains(target)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        wrapRef.current?.querySelector("button")?.focus({ preventScroll: true });
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open, isMobile]);

  return (
    <div ref={wrapRef} className={`md-select ${className}`}>
      <button
        type="button"
        disabled={disabled}
        aria-label={ariaLabel}
        title={active?.label}
        aria-haspopup="listbox"
        aria-expanded={open}
        className="md-select-trigger"
        onClick={() => !disabled && setOpen((v) => !v)}
      >
        <span className="truncate">{active?.label ?? value}</span>
        <ChevronDown className={open ? "rotate-180" : ""} />
      </button>

      {isMobile ? (
        <BottomSheet
          open={open}
          title={ariaLabel || "請選擇"}
          zIndex={140}
          onClose={() => setOpen(false)}
        >
          <div role="listbox" aria-label={ariaLabel} className="bs-options">
            {options.map((opt) => {
              const selected = opt.value === value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  disabled={opt.disabled}
                  aria-selected={selected}
                  aria-pressed={selected}
                  className="bs-option"
                  onClick={() => {
                    onChange(opt.value);
                    setOpen(false);
                  }}
                >
                  <span className="truncate">{opt.label}</span>
                  {selected && <Check className="ml-auto shrink-0" />}
                </button>
              );
            })}
          </div>
        </BottomSheet>
      ) : (
        desktopMenu.mounted &&
        createPortal(
          <div
            ref={menuRef}
            role="listbox"
            aria-label={ariaLabel}
            data-slot="popover-popup"
            data-state={desktopMenu.exiting ? "exiting" : "open"}
            data-placement={placement}
            data-align={align}
            className="popup md-select-menu"
            style={pos}
          >
            {options.map((opt) => {
              const selected = opt.value === value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  disabled={opt.disabled}
                  aria-selected={selected}
                  aria-pressed={selected}
                  onClick={() => {
                    onChange(opt.value);
                    setOpen(false);
                  }}
                >
                  <span className="truncate">{opt.label}</span>
                  {selected && <Check className="ml-auto" />}
                </button>
              );
            })}
          </div>,
          document.body,
        )
      )}
    </div>
  );
};
