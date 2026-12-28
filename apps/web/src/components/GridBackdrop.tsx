import { useEffect, useRef } from "react";

const GLOW = 440;

/** Faint grid behind the conversation whose lines light up softly around the pointer. */
export function GridBackdrop() {
  const root = useRef<HTMLDivElement>(null);
  const glow = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const host = root.current?.parentElement;
    const light = glow.current;
    if (!host || !light) return;
    const still = matchMedia("(prefers-reduced-motion: reduce)");
    let frame = 0;
    let lit = false;
    let x = 0, y = 0, targetX = 0, targetY = 0;

    const draw = () => {
      const ease = still.matches ? 1 : 0.2;
      x += (targetX - x) * ease;
      y += (targetY - y) * ease;
      const done = Math.abs(targetX - x) < 0.5 && Math.abs(targetY - y) < 0.5;
      const left = Math.round(x - GLOW / 2);
      const top = Math.round(y - GLOW / 2);
      light.style.transform = `translate(${left}px, ${top}px)`;
      // Counter the movement so the bright lines stay on the grid.
      light.style.backgroundPosition = `${-left}px ${-top}px`;
      frame = done ? 0 : requestAnimationFrame(draw);
    };
    const move = (e: PointerEvent) => {
      if (e.pointerType === "touch") return;
      const box = host.getBoundingClientRect();
      targetX = e.clientX - box.left - host.clientLeft;
      targetY = e.clientY - box.top - host.clientTop;
      if (!lit) {
        lit = true;
        x = targetX;
        y = targetY;
        light.style.opacity = "1";
      }
      frame ||= requestAnimationFrame(draw);
    };
    const leave = () => {
      lit = false;
      light.style.opacity = "0";
    };
    host.addEventListener("pointermove", move, { passive: true });
    host.addEventListener("pointerleave", leave);
    return () => {
      cancelAnimationFrame(frame);
      host.removeEventListener("pointermove", move);
      host.removeEventListener("pointerleave", leave);
    };
  }, []);

  return (
    <div ref={root} className="grid-backdrop" aria-hidden="true">
      <div ref={glow} style={{ width: GLOW, height: GLOW }} />
    </div>
  );
}
