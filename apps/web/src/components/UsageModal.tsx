import React, { useMemo, useState } from "react";
import { RefreshCw, X } from "lucide-react";
import type { DriverKind, ProviderUsageSnapshot } from "@tavcode/shared";
import { appActions, getDriverLabel, useAppStore } from "../store/useAppStore";
import { formatResetCountdown } from "../lib/format";
import { DriverIcon } from "./ProviderIcons";

const DRIVER_ORDER: DriverKind[] = ["codex", "claude", "antigravity"];

function barTintForDriver(driver: DriverKind): string {
  switch (driver) {
    case "claude":
      return "rgba(217, 119, 87, 0.36)";
    case "antigravity":
      return "rgba(124, 92, 230, 0.32)";
    case "codex":
    default:
      return "rgba(100, 116, 139, 0.42)";
  }
}

export const UsageModal: React.FC = () => {
  const { usageOpen, usage, peers, localEnvironment } = useAppStore();
  const [envFilter, setEnvFilter] = useState<string>("all");
  const [driverFilter, setDriverFilter] = useState<string>("all");
  const [refreshing, setRefreshing] = useState(false);

  const envOptions = useMemo(() => {
    const map = new Map<string, string>();
    if (localEnvironment) map.set(localEnvironment.id, localEnvironment.name);
    for (const p of peers) map.set(p.id, p.name);
    for (const u of usage) map.set(u.environmentId, u.environmentName);
    return Array.from(map.entries());
  }, [localEnvironment, peers, usage]);

  const filtered = useMemo(
    () =>
      usage.filter((u) => {
        if (envFilter !== "all" && u.environmentId !== envFilter) return false;
        if (driverFilter !== "all" && u.driver !== driverFilter) return false;
        return true;
      }),
    [usage, envFilter, driverFilter]
  );

  const grouped = useMemo(() => {
    const map = new Map<DriverKind, ProviderUsageSnapshot[]>();
    for (const driver of DRIVER_ORDER) {
      const list = filtered.filter((u) => u.driver === driver);
      if (list.length > 0) map.set(driver, list);
    }
    return Array.from(map.entries());
  }, [filtered]);

  if (!usageOpen) return null;

  const handleRefresh = async () => {
    setRefreshing(true);
    try {
      await appActions.refreshUsage();
    } finally {
      setRefreshing(false);
    }
  };

  return (
    <div
      className="modal-backdrop fixed inset-0 z-50 flex items-center justify-center p-2 sm:p-6"
      onClick={() => appActions.closeUsage()}
    >
      <div
        data-slot="dialog-popup"
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[88vh] w-full max-w-[920px] flex-col overflow-hidden rounded-[26px] border shadow-2xl"
        style={{
          background: "var(--surface-overlay)",
          borderColor: "var(--border)",
          color: "var(--text)",
        }}
      >
        {/* Header */}
        <div
          className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b px-5 py-3.5"
          style={{ borderColor: "var(--border)" }}
        >
          <div className="flex flex-wrap items-center gap-2.5">
            <h2 className="text-[14.5px] font-semibold">Usage / Limits</h2>
            <select
              value={envFilter}
              onChange={(e) => setEnvFilter(e.target.value)}
              className="h-7 rounded-full border px-2.5 text-[12px] outline-none"
              style={{ background: "var(--surface)", borderColor: "var(--border)", color: "var(--text)" }}
            >
              <option value="all">All environments</option>
              {envOptions.map(([id, name]) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </select>
            <select
              value={driverFilter}
              onChange={(e) => setDriverFilter(e.target.value)}
              className="h-7 rounded-full border px-2.5 text-[12px] outline-none"
              style={{ background: "var(--surface)", borderColor: "var(--border)", color: "var(--text)" }}
            >
              <option value="all">All providers</option>
              {DRIVER_ORDER.map((d) => (
                <option key={d} value={d}>
                  {getDriverLabel(d)}
                </option>
              ))}
            </select>
          </div>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              data-slot="button"
              disabled={refreshing}
              onClick={() => void handleRefresh()}
              className="flex h-8 w-8 items-center justify-center rounded-full hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/10"
              title="重新整理額度"
              aria-label="重新整理額度"
            >
              <RefreshCw className={`h-4 w-4 ${refreshing ? "animate-spin" : ""}`} />
            </button>
            <button
              type="button"
              data-slot="button"
              onClick={() => appActions.closeUsage()}
              className="flex h-8 w-8 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              aria-label="關閉"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="min-h-0 flex-1 space-y-6 overflow-y-auto px-5 py-5 sm:px-8">
          {grouped.length === 0 ? (
            <div className="py-16 text-center text-[13px]" style={{ color: "var(--text-muted)" }}>
              目前尚無額度資料，請點右上角重新整理
            </div>
          ) : (
            grouped.map(([driver, snapshots]) => {
              // Gather unique window labels in stable order
              const windowOrder: string[] = [];
              for (const snap of snapshots) {
                for (const w of snap.windows) {
                  if (!windowOrder.includes(w.label)) windowOrder.push(w.label);
                }
              }

              const unavailableSnaps = snapshots.filter((s) => !s.available);

              return (
                <section key={driver} className="space-y-2.5">
                  <div className="flex items-center gap-2 text-[13.5px] font-medium">
                    <DriverIcon driver={driver} size={17} />
                    <span>{getDriverLabel(driver)}</span>
                  </div>

                  {windowOrder.length === 0 && unavailableSnaps.length > 0 && (
                    <div
                      className="rounded-2xl border px-4 py-3 text-[12.5px]"
                      style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
                    >
                      {unavailableSnaps.map((s) => `${s.displayName}: ${s.message || s.reason || "無法讀取額度"}`).join(" · ")}
                    </div>
                  )}

                  {windowOrder.map((winLabel) => {
                    const segments = snapshots
                      .map((snap) => ({
                        snap,
                        win: snap.windows.find((w) => w.label === winLabel),
                      }))
                      .filter((x): x is { snap: ProviderUsageSnapshot; win: NonNullable<typeof x.win> } => Boolean(x.win));

                    if (segments.length === 0) return null;

                    const avgUsed =
                      segments.reduce((acc, s) => acc + Math.min(100, Math.max(0, s.win.usedPercent)), 0) /
                      segments.length;
                    const leftPct = Math.round(100 - avgUsed);
                    const nextReset = segments
                      .map((s) => s.win.resetsAt)
                      .filter((r): r is string => Boolean(r))
                      .sort((a, b) => Date.parse(a) - Date.parse(b))[0];

                    const fillBg = barTintForDriver(driver);

                    return (
                      <div
                        key={`${driver}-${winLabel}`}
                        className="flex flex-col gap-3 rounded-2xl border px-4 py-3.5 sm:flex-row sm:items-center sm:gap-6"
                        style={{
                          background: "var(--surface)",
                          borderColor: "var(--border)",
                        }}
                      >
                        <div className="w-full shrink-0 sm:w-36">
                          <div className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
                            {winLabel}
                          </div>
                          <div className="flex items-baseline gap-1.5">
                            <span className="text-[26px] font-semibold tracking-tight tabular-nums">
                              {leftPct}%
                            </span>
                            <span className="text-[12px]" style={{ color: "var(--text-muted)" }}>
                              left
                            </span>
                          </div>
                          {nextReset && (
                            <div className="text-[11px] tabular-nums" style={{ color: "var(--text-muted)" }}>
                              ↻ {formatResetCountdown(nextReset)}
                            </div>
                          )}
                        </div>

                        {/* Segmented per-instance bars matching screenshot 7 */}
                        <div className="flex min-w-0 flex-1 flex-col gap-2 sm:flex-row sm:items-center">
                          {segments.map(({ snap, win }) => {
                            const used = Math.min(100, Math.max(0, Math.round(win.usedPercent)));
                            const resetText = formatResetCountdown(win.resetsAt);
                            return (
                              <div
                                key={`${snap.environmentId}-${snap.providerInstanceId}-${win.id}`}
                                className="usage-stripe relative h-8 min-w-0 flex-1 overflow-hidden rounded-full border"
                                style={{ borderColor: "var(--border)" }}
                                title={`${snap.displayName} (${snap.environmentName}) — 已用 ${used}%`}
                              >
                                <div
                                  className="absolute inset-y-0 left-0 rounded-full transition-all"
                                  style={{ width: `${used}%`, background: fillBg }}
                                />
                                <div className="relative flex h-full items-center justify-between gap-2 px-3 text-[11.5px]">
                                  <span className="truncate font-medium tabular-nums">
                                    {snap.displayName}{" "}
                                    <span className="opacity-85">{used}%</span>
                                  </span>
                                  {resetText && (
                                    <span
                                      className="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] tabular-nums"
                                      style={{
                                        background: "var(--surface-raised)",
                                        color: "var(--text-muted)",
                                      }}
                                    >
                                      {resetText}
                                    </span>
                                  )}
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })}
                </section>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
