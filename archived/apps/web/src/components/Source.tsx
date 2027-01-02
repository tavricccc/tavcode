import React, { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronUp, Copy, WrapText } from "lucide-react";
import { copyText } from "../lib/format";
import { findMatches, inOrder, pickLines, splitLines, type Lines } from "../lib/sourceLines";
import { appActions } from "../store/useAppStore";

const Row = memo(function Row({ text, line, target, picked, at, length = 0 }: {
  text: string; line: number; target: boolean; picked: boolean; at?: number; length?: number;
}) {
  return <div className="source-line" data-target={target || undefined} data-picked={picked || undefined}>
    <span className="source-number" data-line={line} />
    <span>{at === undefined ? text || "\n" :
      <>{text.slice(0, at)}<mark>{text.slice(at, at + length)}</mark>{text.slice(at + length)}</>}</span>
  </div>;
});

export function Source({ text, line, endLine }: { text: string; line?: number; endLine?: number }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [wrap, setWrap] = useState(true);
  const [selected, setSelected] = useState<Lines>();
  const pre = useRef<HTMLPreElement>(null);
  const lines = useMemo(() => splitLines(text), [text]);
  const matches = useMemo(() => findMatches(lines, query), [lines, query]);
  const hit = matches[index];
  const missing = Boolean(line && line > lines.length);
  const target = !query && line && !missing ? [line, Math.max(line, endLine || line)] : undefined;
  const picked = selected && inOrder(selected);
  const chosen = picked && lines.slice(picked[0] - 1, picked[1]).join("\n");
  const pickedLabel = picked && (picked[0] === picked[1] ? `第 ${picked[0]} 行` : `第 ${picked[0]}–${picked[1]} 行`);

  useEffect(() => setSelected(undefined), [text]);
  useEffect(() => {
    if (chosen === undefined) return;
    const onCopy = (e: ClipboardEvent) => {
      const at = document.activeElement;
      if (at instanceof HTMLElement && (at.isContentEditable || /^(INPUT|TEXTAREA)$/.test(at.tagName))) return;
      if (!window.getSelection()?.isCollapsed) return;
      e.clipboardData?.setData("text/plain", chosen);
      e.preventDefault();
    };
    document.addEventListener("copy", onCopy);
    return () => document.removeEventListener("copy", onCopy);
  }, [chosen]);

  const focusLine = hit ? hit.line + 1 : target?.[0];
  useLayoutEffect(() => {
    if (!focusLine) return;
    const show = () => {
      const row = pre.current?.children[focusLine - 1];
      const panel = row?.closest("article");
      if (!row || !panel) return;
      const box = panel.getBoundingClientRect();
      const rect = (row.querySelector("mark") ?? row).getBoundingClientRect();
      panel.scrollTop += rect.top - box.top - box.height / 3;
      panel.scrollLeft = wrap || !hit ? 0 : panel.scrollLeft + rect.left - box.left - 80;
    };
    show();
    // Lines off screen only have a guessed height until they are drawn.
    const frame = requestAnimationFrame(show);
    return () => cancelAnimationFrame(frame);
  }, [focusLine, hit, wrap, lines]);
  function step(delta: number) {
    if (matches.length) setIndex(i => (i + delta + matches.length) % matches.length);
  }
  return <>
    <div className="source-tools">
      <input type="search" placeholder="搜尋文字" aria-label="搜尋文件文字" value={query}
        onChange={e => { setQuery(e.target.value); setIndex(0); }}
        onKeyDown={e => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            step(e.shiftKey ? -1 : 1);
          }
          if (e.key === "Escape" && query) {
            e.stopPropagation();
            setQuery("");
            setIndex(0);
          }
        }} />
      {query && <>
        <span aria-live="polite">{matches.length ? index + 1 : 0}/{matches.length}</span>
        <button className="file-preview-btn" title="上一筆" disabled={!matches.length} onClick={() => step(-1)}><ChevronUp /></button>
        <button className="file-preview-btn" title="下一筆" disabled={!matches.length} onClick={() => step(1)}><ChevronDown /></button>
      </>}
      {pickedLabel && <span aria-live="polite">{pickedLabel}</span>}
      <button className="file-preview-btn" title="自動換行" aria-pressed={wrap} onClick={() => setWrap(!wrap)}><WrapText /></button>
      <button className="file-preview-btn" title={`複製${pickedLabel ?? "預覽文字"}`} onClick={() => void copyText(chosen ?? text).then(ok =>
        appActions.toast(ok ? `已複製${pickedLabel ?? "預覽文字"}` : "複製失敗", ok ? "info" : "error"))}><Copy /></button>
    </div>
    {!query && missing && <p>預覽範圍內沒有第 {line} 行</p>}
    <pre ref={pre} className="source-text" data-wrap={wrap} style={{ "--digits": String(lines.length).length } as React.CSSProperties}
      onMouseDown={e => { if (e.shiftKey && (e.target as Element).matches(".source-number")) e.preventDefault(); }}
      onClick={e => {
        const number = Number((e.target as HTMLElement).dataset.line);
        if (number) setSelected(pickLines(selected, number, e.shiftKey));
      }}>
      {lines.map((row, i) => <Row key={i} text={row} line={i + 1}
        target={Boolean(target && i + 1 >= target[0] && i + 1 <= target[1])}
        picked={Boolean(picked && i + 1 >= picked[0] && i + 1 <= picked[1])}
        at={hit?.line === i ? hit.at : undefined} length={hit?.line === i ? hit.length : undefined} />)}
    </pre>
  </>;
}
