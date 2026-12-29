import React, { useLayoutEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronUp, Copy, WrapText } from "lucide-react";
import { copyText } from "../lib/format";
import { appActions } from "../store/useAppStore";

export function Source({ text, line, endLine }: { text: string; line?: number; endLine?: number }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [wrap, setWrap] = useState(true);
  const focus = useRef<HTMLElement>(null);
  const matches = useMemo(() => {
    if (!query) return [];
    const literal = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const pattern = new RegExp(literal, "giu");
    const offsets: number[] = [];
    while (pattern.exec(text)) offsets.push(pattern.lastIndex - query.length);
    return offsets;
  }, [text, query]);
  const range = useMemo(() => {
    if (!line) return;
    const lines = text.split("\n");
    if (line > lines.length) return;
    const start = lines.slice(0, line - 1).reduce((n, row) => n + row.length + 1, 0);
    return [start, start + lines.slice(line - 1, Math.max(line, endLine || line)).join("\n").length];
  }, [line, endLine, text]);
  const hit = matches[index];
  const [start, end] = query ? [hit, hit + query.length] : range ?? [];
  useLayoutEffect(() => {
    const target = focus.current;
    const panel = target?.closest("article");
    if (!target || !panel) return;
    const box = panel.getBoundingClientRect();
    const rect = target.getBoundingClientRect();
    panel.scrollTop += rect.top - box.top - box.height / 3;
    panel.scrollLeft = wrap ? 0 : panel.scrollLeft + rect.left - box.left - 36;
  }, [start, end, wrap, text]);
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
      <button className="file-preview-btn" title="自動換行" aria-pressed={wrap} onClick={() => setWrap(!wrap)}><WrapText /></button>
      <button className="file-preview-btn" title="複製預覽文字" onClick={() => void copyText(text).then(ok =>
        appActions.toast(ok ? "已複製預覽文字" : "複製失敗", ok ? "info" : "error"))}><Copy /></button>
    </div>
    {!query && line && !range && <p>預覽範圍內沒有第 {line} 行</p>}
    <pre className="source-text" style={{ whiteSpace: wrap ? "pre-wrap" : "pre" }}>{start === undefined ? text :
      <>{text.slice(0, start)}<mark ref={focus}>{text.slice(start, end) || " "}</mark>{text.slice(end)}</>}</pre>
  </>;
}
