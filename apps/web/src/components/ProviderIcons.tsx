import React from "react";
import type { DriverKind } from "@tavcode/shared";

interface DriverIconProps {
  driver: DriverKind;
  size?: number;
  className?: string;
}

/** Crisp brand icons for the 3 ACP drivers matching reference screenshots. */
export const DriverIcon: React.FC<DriverIconProps> = ({ driver, size = 16, className = "" }) => {
  if (driver === "claude") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        className={className}
        aria-label="Claude"
      >
        <path
          d="M12 2.5v5.2M12 16.3v5.2M2.5 12h5.2M16.3 12h5.2M5.28 5.28l3.68 3.68M15.04 15.04l3.68 3.68M18.72 5.28l-3.68 3.68M8.96 15.04l-3.68 3.68M8.3 3.2l2.1 4.7M13.6 16.1l2.1 4.7M20.8 8.3l-4.7 2.1M7.9 13.6l-4.7 2.1"
          stroke="#D97757"
          strokeWidth="2.1"
          strokeLinecap="round"
        />
      </svg>
    );
  }

  if (driver === "codex") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        className={className}
        aria-label="Codex"
      >
        <path
          d="M12 3.2a4.6 4.6 0 0 1 4.4 3.2 4.6 4.6 0 0 1 3.7 5.5 4.6 4.6 0 0 1-1.9 5.3 4.6 4.6 0 0 1-6.2 2.5 4.6 4.6 0 0 1-6.2-2.5 4.6 4.6 0 0 1-1.9-5.3 4.6 4.6 0 0 1 3.7-5.5A4.6 4.6 0 0 1 12 3.2Z"
          stroke="currentColor"
          strokeWidth="1.75"
        />
        <circle cx="12" cy="12" r="3" stroke="currentColor" strokeWidth="1.75" />
      </svg>
    );
  }

  // Antigravity
  const gradId = React.useId();
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      className={className}
      aria-label="Antigravity"
    >
      <defs>
        <linearGradient id={gradId} x1="4" y1="20" x2="20" y2="4" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#3B82F6" />
          <stop offset="50%" stopColor="#22C55E" />
          <stop offset="100%" stopColor="#EF4444" />
        </linearGradient>
      </defs>
      <path
        d="M5 19.5c2.2-1.8 4.2-7.5 6.2-12.7.3-.8 1.3-.8 1.6 0 2 5.2 4 10.9 6.2 12.7-2.6-1.4-4.8-3.8-7-3.8s-4.4 2.4-7 3.8Z"
        fill={`url(#${gradId})`}
      />
    </svg>
  );
};

interface ProviderBadgeIconProps {
  driver: DriverKind;
  badge?: string;
  size?: number;
  className?: string;
}

/** Driver icon with tiny corner instance badge (e.g. SH, NI, CD) matching T3 reference screenshots. */
export const ProviderBadgeIcon: React.FC<ProviderBadgeIconProps> = ({
  driver,
  badge,
  size = 16,
  className = "",
}) => {
  const showBadge = Boolean(badge && badge.trim());
  return (
    <span
      className={`relative inline-flex shrink-0 items-center justify-center ${className}`}
      style={{ width: size + (showBadge ? 6 : 0), height: size + (showBadge ? 2 : 0) }}
    >
      <DriverIcon driver={driver} size={size} />
      {showBadge && (
        <span
          className="pointer-events-none absolute -bottom-0.5 -right-0.5 rounded-[3px] px-[2.5px] font-mono text-[8px] font-bold leading-[10px] tracking-tight"
          style={{
            background: "var(--surface-raised)",
            color: "var(--text)",
            border: "1px solid var(--border)",
          }}
        >
          {badge!.slice(0, 2).toUpperCase()}
        </span>
      )}
    </span>
  );
};
