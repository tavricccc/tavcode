import type { ProviderUsageSnapshot, UsageWindow } from "@tavcode/shared";
import { ArrowLeft, ListFilter, RefreshCw, X } from "lucide-react";
import { useEffect, useState } from "react";
import { formatResetCountdown } from "../lib/format";
import { accountLabel, drivers, remainingPercent, usageGroups, windowLabel } from "../lib/usage";
import { appActions, getDriverLabel, useAppStore } from "../store/useAppStore";
import { Disclosure } from "./Disclosure";
import { DriverIcon } from "./ProviderIcons";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";
import { TokenUsage } from "./TokenUsage";

function Quota({ window: w, now }: { window: UsageWindow; now: number }) {
  const remaining = remainingPercent(w.usedPercent);
  const duration = w.kind === "weekly" ? 168 : w.kind === "session" ? 5 : 0;
  const pace = w.resetsAt && duration ? (Date.parse(w.resetsAt) - now) / 36000 / duration : NaN;
  const countdown = formatResetCountdown(w.resetsAt, now);
  return (
    <div className="quota">
      <div>
        <span>{windowLabel(w.label)}</span>
        <strong>{Math.round(remaining)}%</strong>
      </div>
      <div className="quota-track" aria-hidden="true">
        <i style={{ width: remaining + "%" }} />
        {pace > 0 && pace < 100 && <b title="依剩餘時間估算的額度" style={{ left: pace + "%" }} />}
      </div>
      {countdown && w.resetsAt ? (
        <time dateTime={w.resetsAt} title={new Date(w.resetsAt).toLocaleString("zh-TW")}>
          {countdown}{Date.parse(w.resetsAt) > now && " 後重設"}
        </time>
      ) : remaining >= 100 ? (
        <time>使用後開始計時</time>
      ) : null}
    </div>
  );
}

function unavailable(account: ProviderUsageSnapshot) {
  switch (account.reason) {
    case "not_signed_in": return "尚未登入";
    case "cli_missing": return "尚未安裝 CLI";
    case "probe_failed": return "暫時無法取得額度";
    default: return "尚無額度資料";
  }
}

export function UsageModal({ exiting = false, mobile = false, active = true, onBack }: {
  exiting?: boolean;
  mobile?: boolean;
  active?: boolean;
  onBack?: () => void;
}) {
  const { usage, peers, localEnvironment } = useAppStore();
  const [environment, setEnvironment] = useState("all");
  const [driverFilter, setDriverFilter] = useState("all");
  const [filterOpen, setFilterOpen] = useState(false);
  const [tab, setTab] = useState<"quota" | "tokens">("quota");
  const [refreshing, setRefreshing] = useState(false);
  const [countingTokens, setCountingTokens] = useState(false);
  const [now, tick] = useState(Date.now);
  useEffect(() => {
    if (!active) return;
    tick(Date.now());
    const timer = setInterval(() => tick(Date.now()), 30000);
    return () => clearInterval(timer);
  }, [active]);
  if (!active) return null;

  const countTokens = async () => {
    if (countingTokens) return;
    setCountingTokens(true);
    await appActions.refreshTokenUsage().finally(() => setCountingTokens(false));
  };
  const tabs = (
    <div className="md-segmented" role="group" aria-label="用量">
      <button type="button" aria-pressed={tab === "quota"} onClick={() => setTab("quota")}>剩餘額度</button>
      <button type="button" aria-pressed={tab === "tokens"} onClick={() => {
        setTab("tokens");
        if (tab !== "tokens") void countTokens();
      }}>Token</button>
    </div>
  );
  const busy = tab === "tokens" ? countingTokens : refreshing;

  const devices = new Map<string, string>();
  if (localEnvironment) devices.set(localEnvironment.id, localEnvironment.name);
  for (const p of peers) devices.set(p.id, p.name);
  for (const u of usage) devices.set(u.environmentId, u.environmentName);
  const groups = usageGroups(usage, environment, driverFilter);
  const filtered = environment !== "all" || driverFilter !== "all";
  const filters = (
    <>
      {(devices.size > 1 || environment !== "all") && (
        <MdSelect ariaLabel="裝置" align="left" className={mobile ? "m-chip-select" : ""}
          value={environment} onChange={setEnvironment}
          options={[{ value: "all", label: "所有裝置" }, ...Array.from(devices, ([value, label]) => ({ value, label }))]} />
      )}
      <MdSelect ariaLabel="供應商" align="left" className={mobile ? "m-chip-select" : ""}
        value={driverFilter} onChange={setDriverFilter}
        options={[{ value: "all", label: "所有供應商" }, ...drivers.map(value => ({ value, label: getDriverLabel(value) }))]} />
    </>
  );
  const refresh = (
    <button disabled={busy} title="重新整理用量" aria-label="重新整理用量" onClick={async () => {
      if (tab === "tokens") return countTokens();
      setRefreshing(true);
      try {
        await appActions.refreshUsage();
        tick(Date.now());
      } finally {
        setRefreshing(false);
      }
    }}>
      {busy ? <Md3eLoader size={16} /> : <RefreshCw />}
    </button>
  );

  const body = tab === "tokens" ? (
    <TokenUsage environment={environment} driver={driverFilter} loading={countingTokens} />
  ) : (
    <div className="usage-groups">
      {!groups.length && (
        <div className="empty">
          {refreshing ? <Md3eLoader size={20} contained label="讀取用量中…" /> :
            filtered ? "沒有符合篩選條件的帳號" : "尚無用量資料"}
          {filtered && <button className="md-btn md-btn-tonal" onClick={() => {
            setEnvironment("all");
            setDriverFilter("all");
          }}>清除篩選</button>}
        </div>
      )}
      {groups.map(({ driver, accounts }) => (
        <div key={driver} className="usage-group">
          <h3><DriverIcon driver={driver} />{getDriverLabel(driver)}</h3>
          <div className="usage-accounts">
            {accounts.map((account) => (
              <div className="usage-account" key={JSON.stringify([account.environmentId, account.providerInstanceId])}>
                <div className="usage-name">
                  {accountLabel(account, accounts)}
                  {devices.size > 1 && environment === "all" && <small>{account.environmentName}</small>}
                </div>
                {account.windows.length ? (
                  <div className="usage-windows">
                    {account.windows.map((w) => <Quota key={w.id} window={w} now={now} />)}
                  </div>
                ) : (
                  <span className="usage-unavailable" title={account.message}>{unavailable(account)}</span>
                )}
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  );

  if (mobile) return (
    <div className="m-page">
      <header className="m-top">
        {onBack && <button className="m-return" aria-label="返回對話" onClick={onBack}><ArrowLeft /></button>}
        <div className="mr-auto">{tabs}</div>
        <div className="m-top-pill">
          {refresh}
          <button aria-label="篩選用量" aria-expanded={filterOpen} aria-pressed={filterOpen || filtered}
            onClick={() => setFilterOpen((v) => !v)}><ListFilter /></button>
        </div>
      </header>
      <Disclosure open={filterOpen}><div className="m-filters">{filters}</div></Disclosure>
      <div className="m-scroll-body">{body}</div>
    </div>
  );

  const state = exiting ? "exiting" : "open";
  return (
    <div className="modal-backdrop veil" data-state={state} onMouseDown={(e) => {
      if (e.target === e.currentTarget) appActions.closeUsage();
    }}>
      <div role="dialog" aria-label="用量" className="dialog usage" data-slot="dialog-popup" data-state={state}>
        <header>
          {tabs}
          {filters}
          {refresh}
          <button title="關閉用量" onClick={appActions.closeUsage}><X /></button>
        </header>
        <section><article>{body}</article></section>
      </div>
    </div>
  );
}
