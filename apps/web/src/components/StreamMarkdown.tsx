import React, { useLayoutEffect, useRef } from "react";
import { createStreamParser, renderMarkdown } from "../lib/markdown";
import { applyInk, inkFadeMs, patchChildren, placeDot, trackInk } from "../lib/streamDom";
import { characterBoundary, stabilizeMarkdown } from "../lib/streamMarkdown";

interface StreamMarkdownProps {
  text: string;
  conversation?: boolean;
  /** More text is expected. */
  streaming?: boolean;
  /** Survives remounts, e.g. when a reply moves into a work group. */
  streamId: string;
  /** Text already on screen elsewhere should appear at once instead of replaying. */
  skipReveal?: boolean;
  /** Keep a scrollable container pinned to the bottom while active. */
  autoScroll?: boolean;
  /** Show the trailing pulse dot while text is being written. */
  showDot?: boolean;
  className?: string;
  onClick?: React.MouseEventHandler<HTMLDivElement>;
}

/** Characters already revealed for replies still being written out. */
const revealed = new Map<string, number>();
const minCharsPerSecond = 45;
const dotPulseMs = 1400;
const dotIdleMs = 280;

function toFragment(html: string): DocumentFragment {
  const template = document.createElement("template");
  template.innerHTML = html;
  return template.content;
}

class StreamWriter {
  private frame = 0;
  private lastTime = 0;
  private speed = 0;
  private shown: number;
  private frozenNodes = 0;
  private frozenText = "";
  private tailText = "";
  private births: number[] = [];
  private parser = createStreamParser(true);
  private dot = document.createElement("span");
  private active = false;
  private settling = false;
  private settledAt = 0;
  private caughtUpAt = 0;
  private dotGone = false;
  private text = "";
  private conversation?: boolean;
  private streaming = false;
  private showDot = false;

  constructor(private root: HTMLElement, private id: string, skipReveal: boolean) {
    this.shown = skipReveal ? Infinity : revealed.get(id) ?? -1;
    this.dot.className = "stream-dot";
  }

  update(text: string, conversation: boolean, streaming: boolean, showDot: boolean) {
    this.text = text.replace(/\r\n?/g, "\n");
    this.conversation = conversation;
    this.streaming = streaming;
    this.showDot = showDot;
    if (!this.active) {
      const pending = this.shown >= 0 && this.shown < this.text.length;
      if (!streaming && !pending) {
        patchChildren(this.root, toFragment(renderMarkdown(this.text, conversation)));
        return;
      }
      this.active = true;
      this.root.dataset.live = "";
      this.shown = Math.min(Math.max(0, this.shown), this.text.length);
      // Text that was visible before this mount must not fade in again.
      if (this.shown > 0) {
        if (this.shown >= this.text.length) {
          this.caughtUpAt = -Infinity;
          this.dotGone = true;
        }
        this.draw(performance.now() - inkFadeMs);
      }
    }
    if (this.settling && streaming) this.restart();
    if (!this.frame) {
      this.lastTime = performance.now();
      this.step(this.lastTime);
    }
  }

  stop() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
  }

  private restart() {
    this.settling = false;
    this.parser = createStreamParser(true);
  }

  private step = (now: number) => {
    this.frame = 0;
    const seconds = Math.min(0.1, Math.max(0, now - this.lastTime) / 1000);
    this.lastTime = now;
    const backlog = this.text.length - this.shown;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) this.shown = this.text.length;
    else if (backlog > 0) {
      // Follow the arrival rate a moment behind it, so bursts read as a steady flow.
      const target = Math.max(minCharsPerSecond, backlog / (this.streaming ? 0.4 : 0.18));
      this.speed += (target - this.speed) * Math.min(1, seconds * 8);
      this.shown = Math.min(this.text.length, this.shown + Math.max(this.speed * seconds, 0));
    }
    revealed.set(this.id, this.shown);
    const fading = this.draw(now);
    if (fading || this.shown < this.text.length) this.frame = requestAnimationFrame(this.step);
    else if (!this.streaming) this.finish();
  };

  private draw(now: number): boolean {
    const caughtUp = this.shown >= this.text.length;
    if (!caughtUp) {
      this.caughtUpAt = 0;
      this.dotGone = false;
    } else if (!this.caughtUpAt) {
      this.caughtUpAt = now;
    }
    const complete = !this.streaming && caughtUp;
    if (complete && !this.settling) {
      this.settling = true;
      this.settledAt = this.dotGone ? -Infinity : now;
      this.births = [...new Array<number>(this.frozenText.length).fill(-Infinity), ...this.births];
      this.tailText = this.frozenText + this.tailText;
      this.frozenText = "";
      this.frozenNodes = 0;
    }
    let head = "", tail: string, commit = () => {};
    if (complete) tail = renderMarkdown(this.text, this.conversation);
    else {
      const visible = this.text.slice(0, characterBoundary(this.text, Math.floor(this.shown)));
      ({ head, tail, commit } = this.parser(stabilizeMarkdown(visible)));
    }
    const headContent = toFragment(head);
    const headNodes = headContent.childNodes.length;
    const headText = headContent.textContent ?? "";
    const content = toFragment(head + tail);
    const nextText = content.textContent ?? "";
    this.births = trackInk(this.tailText, this.births, nextText, now);
    this.tailText = nextText;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const inkFading = !reduced && applyInk(content, this.births, now);
    let showDot = false;
    let dotFading = false;
    let dotOpacity = "";
    if (!this.showDot) {
      this.dotGone = true;
    } else if (!caughtUp) {
      showDot = true;
    } else if (!reduced && !this.dotGone) {
      const fadeStart = complete ? this.settledAt : this.caughtUpAt + dotIdleMs;
      if (now < fadeStart) {
        showDot = true;
        dotFading = true;
      } else if (now - fadeStart < inkFadeMs) {
        showDot = true;
        dotFading = true;
        dotOpacity = Math.max(0, 1 - (now - fadeStart) / inkFadeMs).toFixed(3);
      } else {
        this.dotGone = true;
      }
    } else if (reduced) {
      this.dotGone = true;
    }
    const fading = inkFading || dotFading;
    this.dot.remove();
    patchChildren(this.root, content, this.frozenNodes);
    if (headNodes && this.births.slice(0, headText.length).every(birth => now - birth >= inkFadeMs)) {
      commit();
      this.frozenNodes += headNodes;
      this.frozenText += headText;
      this.tailText = this.tailText.slice(headText.length);
      this.births = this.births.slice(headText.length);
    }
    if (showDot) {
      placeDot(this.root, this.dot);
      // Moving the node restarts its pulse, so resume at the shared phase.
      this.dot.style.animationDelay = `-${Math.round(performance.now() % dotPulseMs)}ms`;
      this.dot.style.opacity = dotOpacity;
    }
    return fading;
  }

  private finish() {
    this.active = false;
    this.settling = false;
    this.caughtUpAt = 0;
    this.dotGone = false;
    this.shown = Infinity;
    this.dot.remove();
    delete this.root.dataset.live;
    revealed.delete(this.id);
  }
}

export function StreamMarkdown({
  text, conversation = false, streaming = false, streamId, skipReveal = false, autoScroll = false, showDot = false, className = "", onClick,
}: StreamMarkdownProps) {
  const root = useRef<HTMLDivElement>(null);
  const writer = useRef<StreamWriter | null>(null);
  const pinned = useRef(autoScroll);
  const lastTop = useRef(0);
  useLayoutEffect(() => {
    if (autoScroll) pinned.current = true;
  }, [autoScroll]);
  useLayoutEffect(() => {
    writer.current ??= new StreamWriter(root.current!, streamId, skipReveal);
    writer.current.update(text, conversation, streaming, showDot);
  }, [text, conversation, streaming, showDot]);
  useLayoutEffect(() => {
    const el = root.current;
    if (!el || !autoScroll) return;
    const sync = () => {
      if (!pinned.current) return;
      el.scrollTop = el.scrollHeight;
      lastTop.current = el.scrollTop;
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    const mo = new MutationObserver(sync);
    mo.observe(el, { childList: true, subtree: true, characterData: true });
    return () => {
      ro.disconnect();
      mo.disconnect();
    };
  }, [autoScroll, text]);
  useLayoutEffect(() => () => writer.current?.stop(), []);
  return (
    <div
      ref={root}
      className={`chat-markdown ${className}`}
      onClick={onClick}
      onScroll={autoScroll ? (ev) => {
        const el = ev.currentTarget;
        if (el.scrollHeight - el.scrollTop - el.clientHeight <= 4) pinned.current = true;
        else if (el.scrollTop < lastTop.current) pinned.current = false;
        lastTop.current = el.scrollTop;
      } : undefined}
    />
  );
}
