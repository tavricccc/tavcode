import { Check, ChevronDown } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

export interface MdSelectOption {
  value: string;
  label: string;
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
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const active = options.find((o) => o.value === value) ?? options[0];

  useEffect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  return (
    <div ref={wrapRef} className={`md-select ${className}`}>
      <button
        type="button"
        disabled={disabled}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        className="md-select-trigger"
        onClick={() => !disabled && setOpen((v) => !v)}
      >
        <span className="truncate">{active?.label ?? value}</span>
        <ChevronDown className={open ? "rotate-180" : ""} />
      </button>

      {open && (
        <div
          role="listbox"
          aria-label={ariaLabel}
          data-slot="popover-popup"
          className={`popup md-select-menu md-select-${placement} md-select-${align}`}
        >
          {options.map((opt) => {
            const selected = opt.value === value;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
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
        </div>
      )}
    </div>
  );
};
