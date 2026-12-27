import React, { useEffect, useState } from "react";
import { usePresence } from "../lib/usePresence";

interface DisclosureProps {
  open: boolean;
  durationMs?: number;
  className?: string;
  children: React.ReactNode;
}

/**
 * Smooth height-based expand/collapse container (grid-template-rows 0fr <-> 1fr)
 * that unmounts hidden children after the collapse transition completes.
 */
export const Disclosure: React.FC<DisclosureProps> = ({
  open,
  durationMs = 240,
  className = "",
  children,
}) => {
  const { mounted } = usePresence(open, durationMs);
  const [expanded, setExpanded] = useState(open);

  useEffect(() => {
    if (!open) {
      setExpanded(false);
      return;
    }
    const raf = window.requestAnimationFrame(() => setExpanded(true));
    return () => window.cancelAnimationFrame(raf);
  }, [open]);

  if (!mounted) return null;

  return (
    <div className={`disclosure ${className}`} data-open={expanded}>
      <div className="disclosure-inner">{children}</div>
    </div>
  );
};
