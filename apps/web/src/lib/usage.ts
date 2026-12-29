import type { DriverKind, ProviderUsageSnapshot } from "@tavcode/shared";

export const drivers: DriverKind[] = ["codex", "claude", "antigravity"];

export function usageGroups(usage: ProviderUsageSnapshot[], environment: string, driverFilter: string) {
  return drivers
    .filter((driver) => driverFilter === "all" || driverFilter === driver)
    .map((driver) => ({
      driver,
      accounts: usage.filter((account) =>
        account.driver === driver && (environment === "all" || account.environmentId === environment)),
    }))
    .filter((group) => group.accounts.length > 0);
}

export function accountLabel(account: ProviderUsageSnapshot, group: ProviderUsageSnapshot[]) {
  const name = account.displayName || account.providerInstanceName;
  const duplicate = group.some((other) =>
    other.environmentId === account.environmentId && other.providerInstanceId !== account.providerInstanceId &&
    (other.displayName || other.providerInstanceName) === name);
  return duplicate && account.providerInstanceName !== name ? `${name} · ${account.providerInstanceName}` : name;
}

export function remainingPercent(used: number) {
  return Math.max(0, Math.min(100, 100 - used));
}

export function windowLabel(label: string) {
  return label
    .replace(/Claude and GPT models/i, "其他模型")
    .replace(/5h\s*session/i, "5 小時")
    .replace(/session/i, "5 小時")
    .replace(/weekly/i, "每週")
    .replace(/5h/i, "5 小時");
}

export function contextPercent(used: number, max: number) {
  if (!Number.isFinite(used) || !Number.isFinite(max) || used < 0 || max <= 0) return null;
  return Math.min(100, Math.round((used / max) * 100));
}
