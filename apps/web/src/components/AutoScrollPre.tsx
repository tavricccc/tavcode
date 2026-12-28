import React, { useLayoutEffect, useRef } from "react";

interface AutoScrollPreProps {
  text: string;
  active?: boolean;
  className?: string;
}

/** Keeps a scrollable output box pinned to the bottom while active, yielding if the user scrolls up. */
export const AutoScrollPre: React.FC<AutoScrollPreProps> = ({ text, active = false, className }) => {
  const ref = useRef<HTMLPreElement>(null);
  const pinned = useRef(active);
  const lastTop = useRef(0);

  useLayoutEffect(() => {
    if (active) pinned.current = true;
  }, [active]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const sync = () => {
      if (!pinned.current) return;
      el.scrollTop = el.scrollHeight;
      lastTop.current = el.scrollTop;
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text, active]);

  return (
    <pre
      ref={ref}
      className={className}
      onScroll={(ev) => {
        const el = ev.currentTarget;
        if (el.scrollHeight - el.scrollTop - el.clientHeight <= 4) pinned.current = true;
        else if (el.scrollTop < lastTop.current) pinned.current = false;
        lastTop.current = el.scrollTop;
      }}
    >
      {text}
    </pre>
  );
};
