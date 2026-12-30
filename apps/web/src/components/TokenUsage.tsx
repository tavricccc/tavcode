import { useMemo, useState, type PointerEvent } from "react";
import { Server, X } from "lucide-react";
import {
  costLabel, formatTokens, metricOf, summarizeTokens, TOKEN_COLORS, tokenParts, tokenTotal,
  type TokenBar, type TokenFocus, type TokenGroup, type TokenMetric, type TokenRank, type TokenSums,
} from "../lib/tokens";
import { useAppStore } from "../store/useAppStore";
import { Md3eLoader } from "./Md3eLoader";
import { DriverIcon } from "./ProviderIcons";

const ranges = [[1, "今天"], [7, "7 天"], [30, "30 天"], [0, "全部"]] as const;
const metrics = [["tokens", "Token"], ["cost", "金額"]] as const;
const groups = [["model", "模型"], ["driver", "Agent"], ["account", "帳號"], ["device", "裝置"]] as const;
const tipRows = 5;

const color = (slot: number) => `var(--token-${slot})`;
const percent = (part: number) => part > 0 && part < .01 ? "< 1%" : `${Math.round(part * 100)}%`;
const amount = (sums: TokenSums, metric: TokenMetric) => metric === "cost" ? costLabel(sums) : formatTokens(tokenTotal(sums));

function Segmented<T extends string | number>({ label, options, value, onChange }: {
  label: string;
  options: readonly (readonly [T, string])[];
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <div className="md-segmented" role="group" aria-label={label}>
      {options.map(([option, text]) => (
        <button key={option} type="button" aria-pressed={value === option} onClick={() => onChange(option)}>{text}</button>
      ))}
    </div>
  );
}

function Bars({ bars, metric, picked, onPick }: {
  bars: TokenBar[];
  metric: TokenMetric;
  picked: string | null;
  onPick: (key: string | null) => void;
}) {
  const [hovered, setHovered] = useState<number | null>(null);
  const totals = bars.map((bar) => metricOf(bar.sums, metric));
  const max = Math.max(...totals) || 1;
  const peak = totals.lastIndexOf(max);
  const step = bars.length > 10 ? Math.max(7, Math.ceil(bars.length / 6)) : 1;
  const shown = hovered === null ? undefined : bars[hovered];
  const hover = (e: PointerEvent<HTMLElement>) => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    const at = Math.floor(((e.clientX - left) / width) * bars.length);
    setHovered(Math.max(0, Math.min(bars.length - 1, at)));
  };
  return (
    <div className="token-days" onPointerLeave={() => setHovered(null)}
      // By position, so a finger can slide along the bars.
      onPointerDown={hover} onPointerMove={hover}>
      {bars.map((bar, i) => {
        const stack = Array<number>(TOKEN_COLORS + 1).fill(0);
        for (const rank of bar.ranks) stack[rank.color] += metricOf(rank.sums, metric);
        const height = totals[i] ? Math.max(2, (totals[i] / max) * 150) : 0;
        // Slivers too thin to see would only leave a gap.
        const visible = (value: number) => value > 0 && (value / totals[i]) * height >= .5;
        return (
          <button key={bar.key} type="button" aria-pressed={picked === bar.key}
            aria-label={`${bar.title}，${formatTokens(tokenTotal(bar.sums))}，${costLabel(bar.sums)}`}
            data-hovered={hovered === i || undefined} data-dimmed={(picked !== null && picked !== bar.key) || undefined}
            onClick={() => onPick(picked === bar.key ? null : bar.key)}
            onFocus={(e) => e.currentTarget.matches(":focus-visible") && setHovered(i)} onBlur={() => setHovered(null)}>
            <span className="token-bar">
              {i === peak && hovered === null && totals[i] > 0 && <small>{amount(bar.sums, metric)}</small>}
              <span style={{ height }}>
                {stack.map((value, slot) => visible(value) && <i key={slot} style={{ flexGrow: value, background: color(slot) }} />)}
              </span>
            </span>
            <small>{(bars.length - 1 - i) % step === 0 && bar.label}</small>
          </button>
        );
      })}
      {shown && hovered !== null && (
        <div className="token-tip" role="status"
          style={{ left: `clamp(112px, ${((hovered + 0.5) / bars.length) * 100}%, calc(100% - 112px))` }}>
          <div><span>{shown.title}</span><b>{formatTokens(tokenTotal(shown.sums))}　{costLabel(shown.sums)}</b></div>
          {shown.ranks.slice(0, tipRows).map((rank) => (
            <div key={rank.key}>
              <span><i style={{ background: color(rank.color) }} />{rank.name}</span>
              <span>{amount(rank.sums, metric)}</span>
            </div>
          ))}
          {shown.ranks.length > tipRows && <div><span>還有 {shown.ranks.length - tipRows} 項</span></div>}
        </div>
      )}
    </div>
  );
}

function Ranking({ title, rows, metric, focused, onFocus }: {
  title: string;
  rows: TokenRank[];
  metric: TokenMetric;
  focused?: string;
  onFocus: (row: TokenRank) => void;
}) {
  const values = rows.map((r) => metricOf(r.sums, metric));
  const max = Math.max(...values) || 1;
  const sum = values.reduce((a, b) => a + b, 0) || 1;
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
        {rows.map((row, i) => (
          <tr key={row.key} data-dimmed={(focused !== undefined && focused !== row.key) || undefined} onClick={() => onFocus(row)}>
            <th scope="row">
              <button type="button" aria-pressed={focused === row.key}>
                {row.driver ? <DriverIcon driver={row.driver} /> : <Server />}
                <div>
                  <span><b>{row.name}</b>{row.device && <small>{row.device}</small>}<small>{percent(values[i] / sum)}</small></span>
                  <i><i style={{ width: `max(2px, ${(values[i] / max) * 100}%)`, background: color(row.color) }} /></i>
                </div>
              </button>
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
  const [group, setGroup] = useState<TokenGroup>("model");
  const [metric, setMetric] = useState<TokenMetric>("tokens");
  const [focus, setFocus] = useState<TokenFocus>({});
  const [picked, setPicked] = useState<string | null>(null);
  const reports = useMemo(() => Object.values(tokenReports), [tokenReports]);
  const { all, activeDays, bars, ranks } = useMemo(
    () => summarizeTokens(reports, { device: environment, driver, range, group, metric, focus, picked }),
    [reports, environment, driver, range, group, metric, focus, picked],
  );
  const empty = tokenTotal(all) === 0;
  const pickedBar = bars.find((bar) => bar.key === picked);
  const toggle = (row: TokenRank) =>
    setFocus((now) => ({ ...now, [group]: now[group]?.key === row.key ? undefined : { key: row.key, name: row.name } }));
  const chips = [
    ...(picked ? [{ key: "day", name: pickedBar?.title ?? picked, clear: () => setPicked(null) }] : []),
    ...groups.flatMap(([g]) => focus[g]
      ? [{ key: g, name: focus[g].name, clear: () => setFocus((now) => ({ ...now, [g]: undefined })) }] : []),
  ];
  return (
    <div className="tokens">
      <div className="token-head">
        {!empty && (
          <div>
            <strong>{formatTokens(tokenTotal(all))}</strong>
            <strong>{costLabel(all)}</strong>
            {all.unpriced > 0 && <small>{formatTokens(all.unpriced)} 查無價格</small>}
          </div>
        )}
        <Segmented label="期間" options={ranges} value={range} onChange={(value) => { setRange(value); setPicked(null); }} />
      </div>
      <div className="token-controls">
        <Segmented label="分類" options={reports.length > 1 ? groups : groups.slice(0, 3)} value={group} onChange={setGroup} />
        <Segmented label="圖表數值" options={metrics} value={metric} onChange={setMetric} />
      </div>
      {chips.length > 0 && (
        <div className="token-chips">
          {chips.map((chip) => (
            <button key={chip.key} type="button" aria-label={`取消篩選 ${chip.name}`} onClick={chip.clear}><span>{chip.name}</span><X /></button>
          ))}
        </div>
      )}
      {empty && !picked ? (
        <div className="empty">
          {loading ? <Md3eLoader size={20} contained label="讀取對話紀錄中…" />
            : chips.length ? "沒有符合篩選條件的紀錄" : "這段期間沒有使用紀錄"}
        </div>
      ) : (
        <>
          <dl className="token-parts">
            {tokenParts.map(([label, key]) => <div key={key}><dt>{label}</dt><dd>{formatTokens(all[key])}</dd></div>)}
            {activeDays > 1 && (
              <>
                <div><dt>使用天數</dt><dd>{activeDays} 天</dd></div>
                <div><dt>使用日平均</dt><dd>{metric === "cost" ? costLabel({ ...all, cost: all.cost / activeDays }) : formatTokens(Math.round(tokenTotal(all) / activeDays))}</dd></div>
              </>
            )}
          </dl>
          {bars.length > 1 && <Bars bars={bars} metric={metric} picked={picked} onPick={setPicked} />}
          {ranks.length > 0 && (
            <Ranking title={groups.find(([g]) => g === group)![1]} rows={ranks} metric={metric}
              focused={focus[group]?.key} onFocus={toggle} />
          )}
        </>
      )}
    </div>
  );
}
