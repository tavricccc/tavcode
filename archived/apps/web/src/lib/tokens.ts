import type { DriverKind, TokenUsageReport, TokenUsageRow } from "@tavcode/shared";

/** Everything ever counted. Every range and filter is cut from this one report. */
export const TOKEN_DAYS = 36_500;

/** Colours for the busiest names of a grouping; the rest share `OTHER_COLOR`. */
export const TOKEN_COLORS = 7;
export const OTHER_COLOR = TOKEN_COLORS;

export type TokenGroup = "model" | "driver" | "account" | "device";
export type TokenMetric = "tokens" | "cost";

/** One picked name per grouping. */
export type TokenFocus = Partial<Record<TokenGroup, { key: string; name: string }>>;

export interface TokenQuery {
  device: string;
  driver: string;
  /** Days up to today, or 0 for all of them. */
  range: number;
  group: TokenGroup;
  metric: TokenMetric;
  focus: TokenFocus;
  /** The `key` of one bar, which everything but the chart is then limited to. */
  picked: string | null;
}

export interface TokenSums {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  /** Estimated dollars, without the tokens in `unpriced`. */
  cost: number;
  unpriced: number;
}

export interface TokenRank {
  key: string;
  driver?: DriverKind;
  name: string;
  device?: string;
  color: number;
  sums: TokenSums;
}

/** A bar: one day, or a week or month in a long range. */
export interface TokenBar {
  key: string;
  label: string;
  title: string;
  sums: TokenSums;
  ranks: TokenRank[];
}

export const tokenParts = [
  ["輸入", "input"],
  ["輸出", "output"],
  ["快取讀取", "cacheRead"],
  ["快取寫入", "cacheWrite"],
] as const;

const zero = (): TokenSums => ({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, cost: 0, unpriced: 0 });

export function tokenTotal(s: Pick<TokenSums, "input" | "output" | "cacheRead" | "cacheWrite">) {
  return s.input + s.output + s.cacheRead + s.cacheWrite;
}

function add(sums: TokenSums, row: TokenUsageRow) {
  sums.input += row.input;
  sums.output += row.output;
  sums.cacheRead += row.cacheRead;
  sums.cacheWrite += row.cacheWrite;
  if (row.cost === null) sums.unpriced += tokenTotal(row);
  else sums.cost += row.cost;
}

function dayBefore(today: string, back: number) {
  const date = new Date(today + "T00:00:00Z");
  date.setUTCDate(date.getUTCDate() - back);
  return date.toISOString().slice(0, 10);
}

const driverNames: Record<DriverKind, string> = { claude: "Claude", codex: "Codex", antigravity: "Antigravity" };

function describe(group: TokenGroup, report: TokenUsageReport, row: TokenUsageRow) {
  switch (group) {
    case "model": return { key: JSON.stringify([row.driver, row.model]), name: row.model === "unknown" ? "未知模型" : row.model };
    case "driver": return { key: row.driver, name: driverNames[row.driver] };
    case "account": return { key: JSON.stringify([report.environmentId, row.driver, row.source]), name: row.account };
    case "device": return { key: report.environmentId, name: report.environmentName };
  }
}

/** By all-time use, so no filter or range repaints a name. */
function colorsOf(reports: TokenUsageReport[], group: TokenGroup) {
  const totals = new Map<string, number>();
  for (const report of reports) for (const row of report.rows) {
    const { key } = describe(group, report, row);
    totals.set(key, (totals.get(key) ?? 0) + tokenTotal(row));
  }
  return new Map([...totals]
    .sort(([a, x], [b, y]) => y - x || (a < b ? -1 : 1))
    .map(([key], i) => [key, Math.min(i, OTHER_COLOR)]));
}

/** Bars stay readable: days up to two months, then weeks up to a year, then months. */
function barOf(day: string, days: number) {
  if (days <= 62) return { key: day, label: dayLabel(day), title: dayLabel(day) };
  if (days <= 371) {
    const weekday = (new Date(day + "T00:00:00Z").getUTCDay() + 6) % 7;
    const monday = dayBefore(day, weekday);
    return { key: monday, label: dayLabel(monday), title: `${dayLabel(monday)}–${dayLabel(dayBefore(monday, -6))}` };
  }
  const month = day.slice(0, 7);
  return { key: month, label: `${Number(month.slice(5))} 月`, title: month.replace("-", "/") };
}

export const metricOf = (sums: TokenSums, metric: TokenMetric) => metric === "cost" ? sums.cost : tokenTotal(sums);

/** Same rules as `summarize` in `native/client-ui/src/ui/tokens.rs`. */
export function summarizeTokens(reports: TokenUsageReport[], query: TokenQuery) {
  const { group, metric, focus, picked } = query;
  const shown = reports.filter((r) => query.device === "all" || r.environmentId === query.device);
  // Devices in different time zones can disagree about today; the furthest one ends the chart.
  const today = shown.map((r) => r.today).sort().at(-1);
  const all = zero();
  const bars = new Map<string, Omit<TokenBar, "ranks"> & { ranks: Map<string, TokenRank> }>();
  const ranks = new Map<string, TokenRank>();
  const activeDays = new Set<string>();
  const colors = colorsOf(reports, group);
  const first = shown.flatMap((r) => r.rows.map((row) => row.day)).reduce((a, b) => (a < b ? a : b), today ?? "");
  const from = today && query.range ? dayBefore(today, query.range - 1) : first;
  const span = today ? Math.max(1, Math.round((Date.parse(today) - Date.parse(from)) / 864e5) + 1) : 0;
  for (let back = span - 1; back >= 0; back--) {
    const bar = barOf(dayBefore(today!, back), span);
    if (!bars.has(bar.key)) bars.set(bar.key, { ...bar, sums: zero(), ranks: new Map() });
  }
  const rank = (into: Map<string, TokenRank>, report: TokenUsageReport, row: TokenUsageRow) => {
    const { key, name } = describe(group, report, row);
    let entry = into.get(key);
    if (!entry) into.set(key, entry = {
      key, name, sums: zero(), color: colors.get(key) ?? OTHER_COLOR,
      driver: group === "device" ? undefined : row.driver,
      device: group === "account" && shown.length > 1 ? report.environmentName : undefined,
    });
    add(entry.sums, row);
  };
  for (const report of shown) for (const row of report.rows) {
    if (!today || row.day < from || row.day > today || (query.driver !== "all" && query.driver !== row.driver)) continue;
    const missed = (Object.keys(focus) as TokenGroup[])
      .filter((g) => focus[g] && focus[g].key !== describe(g, report, row).key);
    const bar = bars.get(barOf(row.day, span).key)!;
    const inPicked = !picked || bar.key === picked;
    // The list keeps the names beside the picked one, so another can be picked directly.
    if (inPicked && missed.every((g) => g === group)) rank(ranks, report, row);
    if (missed.length) continue;
    add(bar.sums, row);
    rank(bar.ranks, report, row);
    if (inPicked) {
      add(all, row);
      if (tokenTotal(row) > 0) activeDays.add(row.day);
    }
  }
  const sorted = (rows: Map<string, TokenRank>) => [...rows.values()]
    .filter((r) => tokenTotal(r.sums) > 0)
    .sort((a, b) => metricOf(b.sums, metric) - metricOf(a.sums, metric)
      || tokenTotal(b.sums) - tokenTotal(a.sums) || a.name.localeCompare(b.name));
  return {
    all,
    activeDays: activeDays.size,
    /** Oldest first, with an empty bar where nothing was used. */
    bars: Array.from(bars.values(), (bar): TokenBar => ({ ...bar, ranks: sorted(bar.ranks) })),
    ranks: sorted(ranks),
  };
}

export function formatTokens(n: number) {
  if (n < 10_000) return String(n);
  // From here 萬 would round up to 10000.
  const [value, unit] = n < 99_995_000 ? [n / 1e4, "萬"] : [n / 1e8, "億"];
  return `${value.toFixed(value < 9.995 ? 2 : value < 99.95 ? 1 : 0)} ${unit}`;
}

/** US dollars with cents, or whole dollars once cents stop mattering. */
export function formatUsd(usd: number) {
  if (usd > 0 && usd < 0.01) return "< $0.01";
  if (usd < 99.995) return "$" + usd.toFixed(2);
  return "$" + usd.toFixed(0).replace(/\B(?=(\d{3})+$)/g, ",");
}

export function costLabel(sums: TokenSums) {
  return sums.unpriced > 0 && sums.unpriced === tokenTotal(sums) ? "—" : formatUsd(sums.cost);
}

/** The share of the prompt that came from the cache. */
export function cacheHitLabel(sums: TokenSums) {
  const prompt = sums.input + sums.cacheRead + sums.cacheWrite;
  return prompt ? `${((sums.cacheRead / prompt) * 100).toFixed(1)}%` : "—";
}

export function dayLabel(day: string) {
  return day.slice(5).split("-").map(Number).join("/");
}
