import { useEffect, useState } from "react";

export type PresenceState = "entering" | "entered" | "exiting";

/** Scales a duration by the active theme's --motion, matching the CSS side. */
export function themedMs(ms: number): number {
  const motion = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--motion"));
  return motion >= 0 ? ms * motion : ms;
}

/**
 * Keeps an element mounted during its CSS exit transition/animation.
 * Returns { mounted, exiting } so callers can set `data-state={exiting ? "exiting" : "open"}`.
 */
export function usePresence(open: boolean, exitMs = 240): { mounted: boolean; exiting: boolean } {
  const [mounted, setMounted] = useState(open);
  const [exiting, setExiting] = useState(false);

  useEffect(() => {
    if (open) {
      setMounted(true);
      setExiting(false);
      return;
    }
    if (!mounted) return;
    setExiting(true);
    const timer = window.setTimeout(() => {
      setMounted(false);
      setExiting(false);
    }, themedMs(exitMs));
    return () => window.clearTimeout(timer);
  }, [open, mounted, exitMs]);

  return { mounted, exiting };
}
