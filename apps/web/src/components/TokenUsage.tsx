import { useMemo, useState, type PointerEvent } from "react";
import {
  costLabel, dayLabel, formatTokens, summarizeTokens, tokenParts, tokenTotal, type TokenRank, type TokenSums,
} from "../lib/tokens";
import { useAppStore } from "../store/useAppStore";
import { Md3eLoader } from "./Md3eLoader";
import { DriverIcon } from "./ProviderIcons";

const ranges = [[1, "今天"], [7, "7 天"], [30, "30 天"]] as const;

function Days({ days }: { days: { day: string; sums: TokenSums }[] }) {
  const [picked, setPicked] = useState<number | null>(null);
  const totals = days.map((d) => tokenTotal(d.sums));
  const max = Math.max(1, ...totals);
  const peak = totals.lastIndexOf(max);
  const step = days.length > 10 ? 7 : 1;
  const shown = picked === null ? undefined : days[picked];
  const pick = (e: PointerEvent<HTMLElement>) => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    const at = Math.floor(((e.clientX - left) / width) * days.length);
    setPicked(Math.max(0, Math.min(days.length - 1, at)));
  };
  return (
    <div className="token-days" onPointerLeave={() => setPicked(null)}
      // By position, so a finger can slide along the days.
      onPointerDown={pick} onPointerMove={pick}>
      {days.map(({ day, sums }, i) => (
        <button key={day} type="button" aria-label={`${dayLabel(day)}，${formatTokens(totals[i])}，${costLabel(sums)}`}
          data-picked={picked === i || undefined}
          onFocus={() => setPicked(i)} onBlur={() => setPicked(null)}>
          <span className="token-bar">
            {i === peak && picked === null && <small>{formatTokens(max)}</small>}
            <i style={{ height: totals[i] ? `max(2px, ${(totals[i] / max) * 150}px)` : 0 }} />
          </span>
          <small>{(days.length - 1 - i) % step === 0 && dayLabel(day)}</small>
        </button>
      ))}
      {shown && picked !== null && (
        <div className="token-tip" role="status"
          style={{ left: `clamp(84px, ${((picked + 0.5) / days.length) * 100}%, calc(100% - 84px))` }}>
          <div><span>{dayLabel(shown.day)}</span><b>{formatTokens(tokenTotal(shown.sums))}</b></div>
          <div><span>估算</span><b>{costLabel(shown.sums)}</b></div>
          {tokenParts.map(([label, key]) => (
            <div key={key}><span>{label}</span><span>{formatTokens(shown.sums[key])}</span></div>
          ))}
        </div>
      )}
    </div>
  );
}

function Ranking({ title, rows }: { title: string; rows: TokenRank[] }) {
  const max = Math.max(1, ...rows.map((r) => tokenTotal(r.sums)));
  return (
    <table className="token-ranking">
      <thead>
        <tr>
          <th scope="col">{title}</th>
          {tokenParts.map(([label, key]) => <th key={key} scope="col" className="token-split">{label}</th>)}
          <th scope="col">合計</th>
          <th scope="col">估算</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.key}>
            <th scope="row">
              <div>
                <DriverIcon driver={row.driver} />
                <div>
                  <span><b>{row.name}</b>{row.device && <small>{row.device}</small>}</span>
                  <i><i style={{ width: `max(2px, ${(tokenTotal(row.sums) / max) * 100}%)` }} /></i>
                </div>
              </div>
            </th>
            {tokenParts.map(([, key]) => <td key={key} className="token-split">{formatTokens(row.sums[key])}</td>)}
            <td><b>{formatTokens(tokenTotal(row.sums))}</b></td>
            <td><b>{costLabel(row.sums)}</b></td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function TokenUsage({ environment, driver, loading }: {
  environment: string;
  driver: string;
  loading: boolean;
}) {
  const { tokenReports } = useAppStore();
  const [range, setRange] = useState(30);
  const { all, days, models, accounts } = useMemo(
    () => summarizeTokens(Object.values(tokenReports), environment, driver, range),
    [tokenReports, environment, driver, range],
  );
  const empty = tokenTotal(all) === 0;
  return (
    <div className="tokens">
      <div className="token-head">
        {!empty && (
          <div>
            <strong>{formatTokens(tokenTotal(all))}</strong>
            <strong>{costLabel(all)}</strong>
            {/* Subscriptions do not charge per token, so the amount must not read like a bill. */}
            <small>依 API 牌價估算{all.unpriced > 0 && `，${formatTokens(all.unpriced)} 查無價格`}</small>
          </div>
        )}
        <div className="md-segmented" role="group" aria-label="期間">
          {ranges.map(([value, label]) => (
            <button key={value} type="button" aria-pressed={range === value} onClick={() => setRange(value)}>{label}</button>
          ))}
        </div>
      </div>
      {empty ? (
        <div className="empty">
          {loading ? <Md3eLoader size={20} contained label="讀取對話紀錄中…" /> : "這段期間沒有使用紀錄"}
        </div>
      ) : (
        <>
          <dl className="token-parts">
            {tokenParts.map(([label, key]) => <div key={key}><dt>{label}</dt><dd>{formatTokens(all[key])}</dd></div>)}
          </dl>
          {range > 1 && <Days days={days} />}
          <Ranking title="模型" rows={models} />
          <Ranking title="帳號" rows={accounts} />
        </>
      )}
    </div>
  );
}
