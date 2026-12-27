import type { DriverKind } from "@tavcode/shared";
import antigravity from "../marks/antigravity-color.svg";
import claude from "../marks/claude-color.svg";
import codex from "../marks/openai.svg";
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
export function ProviderBadgeIcon({ badge, ...props }: Props) {
  return (
    <span className="provider">
      <DriverIcon {...props} />
      {badge && <b>{badge.slice(0, 3)}</b>}
    </span>
  );
}
