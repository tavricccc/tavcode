import type { DriverKind } from "@tavcode/shared";
import { RefreshCw, X } from "lucide-react";
import React, { useMemo, useState } from "react";
import { formatResetCountdown } from "../lib/format";
import { appActions, getDriverLabel, useAppStore } from "../store/useAppStore";
import { DriverIcon } from "./ProviderIcons";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";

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

export const UsageModal: React.FC<{ exiting?: boolean }> = ({ exiting = false }) => {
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
    [usage, envFilter, driverFilter],
  );

  const [now, tick] = useState(Date.now);
  React.useEffect(() => {
    const timer = setInterval(() => tick(Date.now()), 30000);
    return () => clearInterval(timer);
  }, []);
  const state = exiting ? "exiting" : "open";
  return (
    <div
      className="modal-backdrop veil"
      data-state={state}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) appActions.closeUsage();
      }}
    >
      <div role="dialog" aria-label="用量" className="dialog usage" data-slot="dialog-popup" data-state={state}>
        <header>
          用量<span>/</span>
          <MdSelect
            ariaLabel="裝置"
            align="left"
            value={envFilter}
            options={[{ value: "all", label: "所有裝置" }, ...envOptions.map(([id, n]) => ({ value: id, label: n }))]}
            onChange={setEnvFilter}
          />
          <span>/</span>
          <MdSelect
            ariaLabel="供應商"
            align="left"
            value={driverFilter}
            options={[
              { value: "all", label: "所有供應商" },
              ...DRIVER_ORDER.map((d) => ({ value: d, label: getDriverLabel(d) })),
            ]}
            onChange={setDriverFilter}
          />
          <button
            disabled={refreshing}
            title="重新整理用量"
            onClick={async () => {
              setRefreshing(true);
              await appActions.refreshUsage();
              setRefreshing(false);
            }}
          >
            {refreshing ? <Md3eLoader size={14} /> : <RefreshCw />}
          </button>
          <button title="關閉用量" onClick={appActions.closeUsage}>
            <X />
          </button>
        </header>
        <section>
          <article>
            {!filtered.length && (
              <div className="empty">
                {refreshing ? <Md3eLoader size={20} contained label="讀取用量中…" /> : "尚無用量資料"}
              </div>
            )}
            {DRIVER_ORDER.map((driver) => {
              const accounts = filtered.filter((x) => x.driver === driver);
              if (!accounts.length) return null;
              const windows = accounts.flatMap((a) =>
                a.windows.map((w) => ({ ...w, account: a, remaining: 100 - w.usedPercent })),
              );
              const visibleErrors = accounts.filter(
                (a) => !a.windows.length && a.reason !== "not_signed_in" && a.reason !== "cli_missing",
              );
              if (!windows.length && !visibleErrors.length) return null;
              const labels = Array.from(new Set(windows.map((w) => w.label)));
              return (
                <div key={driver}>
                  <h3>
                    <DriverIcon driver={driver} />
                    {getDriverLabel(driver)}
                  </h3>
                  {labels.map((label) => {
                    const list = windows.filter((w) => w.label === label);
                    const avg = Math.round(list.reduce((v, x) => v + x.remaining, 0) / list.length);
                    return (
                      <div className="limit" key={label}>
                        <div>
                          {label
                            .replace(/session/i, "單次時段")
                            .replace(/weekly/i, "每週")
                            .replace("5h", "5 小時")}
                          <div>
                            <strong>{avg}%</strong> 剩餘
                          </div>
                        </div>
                        <div className="bars">
                          {list.map((x) => {
                            const duration = x.kind === "weekly" ? 168 : x.kind === "session" ? 5 : 0;
                            const pace =
                              x.resetsAt && duration
                                ? (Date.parse(x.resetsAt) - now) / 36000 / duration
                                : NaN;
                            return (
                              <div
                                className="quota"
                                key={x.account.environmentId + x.account.providerInstanceId}
                                style={{ "--tint": barTintForDriver(driver) } as React.CSSProperties}
                              >
                                <i style={{ width: x.remaining + "%" }} />
                                {pace > 0 && pace < 100 && (
                                  <b title="依剩餘時間估算的額度" style={{ left: pace + "%" }} />
                                )}
                                {list.length > 1 && (
                                  <span className="truncate">
                                    {x.account.displayName}
                                    {envFilter === "all" && envOptions.length > 1 ? ` (${x.account.environmentName})` : ""}
                                    {"　"}
                                    {Math.round(x.remaining)}%
                                  </span>
                                )}
                                {x.resetsAt && (
                                  <time title={new Date(x.resetsAt).toLocaleString("zh-TW")}>
                                    ↻ {formatResetCountdown(x.resetsAt, now)}
                                  </time>
                                )}
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })}
                  {accounts
                    .filter((a) => !a.windows.length && a.reason !== "not_signed_in" && a.reason !== "cli_missing")
                    .map((a) => (
                      <p
                        key={a.environmentId + a.providerInstanceId}
                        className="unavailable"
                        title={a.message}
                      >
                        {a.displayName}
                        {envFilter === "all" && envOptions.length > 1 ? ` (${a.environmentName})` : ""} ·{" "}
                        {a.message || "尚無額度資料"}
                      </p>
                    ))}
                </div>
              );
            })}
          </article>
        </section>
      </div>
    </div>
  );
};
