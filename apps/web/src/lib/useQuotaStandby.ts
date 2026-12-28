import { useEffect, useState } from "react";
import { appActions, autoResumeEnabled, getQuotaExhaustedResetAt } from "../store/useAppStore";

// Both the card and the composer subscribe to store updates. A reset can also
// expire without a new usage snapshot, including when the card is bypassed.
export function useQuotaStandby(scopeId: string, providerId?: string, environmentId?: string) {
  const [revision, refresh] = useState(0);
  const resetAt = getQuotaExhaustedResetAt(providerId, environmentId);
  useEffect(() => {
    if (!resetAt) return;
    const delay = Math.min(2_147_483_647, Math.max(0, Date.parse(resetAt) - Date.now()));
    const timer = setTimeout(() => refresh(n => n + 1), delay);
    return () => clearTimeout(timer);
  }, [resetAt, revision]);

  const defaultEnabled = autoResumeEnabled(environmentId);
  const overrideKey = resetAt ? `${providerId}:${resetAt}` : "";
  const override = appActions.getState().autoResumeOverride[scopeId];
  const enabled = override?.key === overrideKey ? override.enabled : defaultEnabled;
  return { resetAt, overrideKey, defaultEnabled, active: Boolean(resetAt && enabled) };
}
