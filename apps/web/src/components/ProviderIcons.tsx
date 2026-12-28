import type { DriverKind } from "@tavcode/shared";
import antigravity from "../marks/antigravity-color.svg";
import claude from "../marks/claude-color.svg";
import codex from "../marks/openai.svg";
import { useProviderInstances } from "../store/useAppStore";

type Props = { driver: DriverKind; size?: number; className?: string; badge?: string };
export function DriverIcon({ driver, size = 16, className = "" }: Props) {
  return (
    <img
      alt={driver}
      width={size}
      height={size}
      className={"mark " + driver + " " + className}
      src={{ claude, codex, antigravity }[driver]}
    />
  );
}
/** The badge tells accounts of one provider apart, so a provider with a single account has none. */
export function ProviderBadgeIcon({ badge, environmentId, ...props }: Props & { environmentId?: string }) {
  const instances = useProviderInstances(environmentId);
  let accounts = 0;
  for (const instance of instances) {
    if (instance.driver === props.driver && ++accounts > 1) break;
  }
  return (
    <span className="provider">
      <DriverIcon {...props} />
      {badge && accounts > 1 && <b>{badge.slice(0, 3)}</b>}
    </span>
  );
}
