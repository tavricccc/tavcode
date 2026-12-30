import type { DriverKind, TokenUsageReport, TokenUsageRow } from "@tavcode/shared";

/** The longest range offered. Shorter ones are cut from the same report. */
export const TOKEN_DAYS = 30;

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
  driver: DriverKind;
  name: string;
  device?: string;
  sums: TokenSums;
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

/** Same rules as `summarize` in `native/desktop/src/ui/tokens.rs`. */
export function summarizeTokens(reports: TokenUsageReport[], device: string, driver: string, range: number) {
  const shown = reports.filter((r) => device === "all" || r.environmentId === device);
  // Devices in different time zones can disagree about today; the furthest one ends the chart.
  const today = shown.map((r) => r.today).sort().at(-1);
  const all = zero();
  const days = new Map<string, TokenSums>();
  if (today) for (let back = range - 1; back >= 0; back--) days.set(dayBefore(today, back), zero());
  const models = new Map<string, TokenRank>();
  const accounts = new Map<string, TokenRank>();
  const rank = (into: Map<string, TokenRank>, key: string, row: TokenUsageRow, name: string, on?: string) => {
    let entry = into.get(key);
    if (!entry) into.set(key, entry = { key, driver: row.driver, name, device: on, sums: zero() });
    add(entry.sums, row);
  };
  for (const report of shown) for (const row of report.rows) {
    const day = days.get(row.day);
    if (!day || (driver !== "all" && driver !== row.driver)) continue;
    add(day, row);
    add(all, row);
    rank(models, JSON.stringify([row.driver, row.model]), row, row.model === "unknown" ? "未知模型" : row.model);
    rank(accounts, JSON.stringify([report.environmentId, row.driver, row.source]), row, row.account,
      shown.length > 1 ? report.environmentName : undefined);
  }
  const sorted = (rows: Map<string, TokenRank>) => [...rows.values()]
    .filter((r) => tokenTotal(r.sums) > 0)
    .sort((a, b) => tokenTotal(b.sums) - tokenTotal(a.sums) || a.name.localeCompare(b.name));
  return {
    all,
    /** Oldest first, with a zero for each day nothing was used. */
    days: Array.from(days, ([day, sums]) => ({ day, sums })),
    models: sorted(models),
    accounts: sorted(accounts),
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

export function dayLabel(day: string) {
  return day.slice(5).split("-").map(Number).join("/");
}
