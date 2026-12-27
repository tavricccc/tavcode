import type { ThreadEvent } from "@tavcode/shared";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  KeyRound,
  Maximize2,
  Minimize2,
  RefreshCw,
  ShieldAlert,
  Terminal,
  X,
} from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";
import { copyText, formatClockTime } from "../lib/format";
import { renderMarkdown, renderTextWithThreadRefs } from "../lib/markdown";
import { appActions, useAppStore, useThreadEvents } from "../store/useAppStore";

interface TimelineViewProps {
  threadId: string;

  compact?: boolean;
}

const ApprovalCard: React.FC<{ threadId: string; event: ThreadEvent }> = ({ threadId, event }) => {
  const [busy, setBusy] = useState(false);
  const p = event.payload;
  const requestId = String(p.requestId ?? event.id);
  const tool = p.toolCall as { title?: string; rawInput?: unknown } | undefined;
  const title = String(tool?.title ?? p.title ?? p.toolName ?? "請求權限核准");
  const description = String(p.description ?? p.command ?? JSON.stringify(tool?.rawInput, null, 2) ?? "");
  const resolved = Boolean(p.resolved);
  const decision = p.decision ? String(p.decision) : null;

  const decide = async (choice: "approve" | "approve_always" | "deny") => {
    setBusy(true);
    try {
      await appActions.approveTool(threadId, requestId, choice);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-timeline-row-kind="approval"
      className="my-2 rounded-2xl border p-3.5 text-[12.5px]"
      style={{
        background: "var(--surface-raised)",
        borderColor: resolved ? "var(--border)" : "color-mix(in srgb, var(--accent) 45%, var(--border))",
      }}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2 font-medium" style={{ color: "var(--text)" }}>
          <ShieldAlert
            className="h-4 w-4 shrink-0"
            style={{ color: resolved ? "var(--text-muted)" : "var(--accent)" }}
          />
          <span className="truncate">{title}</span>
        </div>
        {resolved && (
          <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
            {decision === "deny" ? "已拒絕" : decision === "approve_always" ? "已永遠允許" : "已允許"}
          </span>
        )}
      </div>

      {description && (
        <pre
          className="mt-2 max-h-40 overflow-auto rounded-lg border px-2.5 py-2 font-mono text-[11.5px] whitespace-pre-wrap break-all"
          style={{
            background: "var(--code-background)",
            borderColor: "var(--border)",
            color: "var(--code-foreground)",
          }}
        >
          {description}
        </pre>
      )}

      {!resolved && (
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-slot="button"
            disabled={busy}
            onClick={() => void decide("approve")}
            className="rounded-full px-3 py-1 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ background: "var(--accent)" }}
          >
            允許一次
          </button>
          {Array.isArray(p.options) && p.options.some((o) => o.kind === "allow_always") && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void decide("approve_always")}
              className="rounded-full border px-3 py-1 text-[12px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)", color: "var(--text)" }}
            >
              總是允許
            </button>
          )}
          <button
            type="button"
            data-slot="button"
            disabled={busy}
            onClick={() => void decide("deny")}
            className="rounded-full border px-3 py-1 text-[12px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)", color: "var(--error)" }}
          >
            拒絕
          </button>
        </div>
      )}
    </div>
  );
};

const SecretRequestCard: React.FC<{
  threadId: string;
  event: ThreadEvent;
  resolvedStatus?: string;
}> = ({ threadId, event, resolvedStatus }) => {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const p = event.payload;
  const requestId = String(p.requestId ?? event.id);
  const label = String(p.label ?? "請輸入密鑰");
  const reason = p.reason ? String(p.reason) : "";
  const delivery = p.delivery === "file" ? "file" : "value";
  const resolved = Boolean(resolvedStatus);

  const submit = async (cancelled: boolean) => {
    setBusy(true);
    try {
      await appActions.submitSecret(threadId, {
        requestId,
        value: cancelled ? undefined : value,
        cancelled,
      });
      setValue("");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-timeline-row-kind="secret"
      className="my-2 rounded-2xl border p-3.5 text-[13px]"
      style={{
        background: "var(--surface-raised)",
        borderColor: resolved ? "var(--border)" : "color-mix(in srgb, var(--accent) 45%, var(--border))",
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2 font-medium" style={{ color: "var(--text)" }}>
          <KeyRound
            className="h-4 w-4 shrink-0"
            style={{ color: resolved ? "var(--text-muted)" : "var(--accent)" }}
          />
          <span className="truncate">{label}</span>
        </div>
        <span className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
          {resolved
            ? resolvedStatus === "submitted"
              ? "已安全提交"
              : resolvedStatus === "timeout"
                ? "已逾時"
                : "已取消"
            : delivery === "file"
              ? "暫存檔傳遞 · 不留紀錄"
              : "一次性傳遞 · 不留紀錄"}
        </span>
      </div>
      {reason && (
        <p className="mt-1.5 text-[12.5px]" style={{ color: "var(--text-muted)" }}>
          {reason}
        </p>
      )}
      {!resolved && (
        <form
          className="mt-3 flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (value && !busy) void submit(false);
          }}
        >
          <input
            type="password"
            value={value}
            onChange={(e) => setValue(e.target.value)}
            placeholder="輸入密鑰（不會寫入對話紀錄）"
            className="h-9 min-w-[180px] flex-1 rounded-full px-3.5 text-[13px] outline-none"
            style={{ background: "var(--muted)", color: "var(--text)" }}
          />
          <button
            type="submit"
            disabled={busy || !value}
            className="h-9 rounded-full px-4 text-[13px] font-medium text-white disabled:opacity-50"
            style={{ background: "var(--accent)" }}
          >
            送出
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void submit(true)}
            className="h-9 rounded-full border px-3.5 text-[13px] font-medium disabled:opacity-50"
            style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
          >
            取消
          </button>
        </form>
      )}
    </div>
  );
};

function buildLiveHtmlDoc(rawHtml: string, frameId: string, appearance: "light" | "dark"): string {
  const cs = getComputedStyle(document.documentElement);
  const v = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  const dark = appearance === "dark";
  const baseStyle = `<style data-tavcode-live>
:root {
  --background: ${v("--canvas", dark ? "#19181E" : "#FFFFFF")};
  --foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --muted: ${v("--muted", dark ? "#222129" : "#F5F4F8")};
  --muted-foreground: ${v("--text-muted", dark ? "#ADAAB8" : "#605C68")};
  --card: ${v("--surface", dark ? "#121216" : "#FFFFFF")};
  --card-foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --popover: ${v("--surface-overlay", dark ? "#26242F" : "#F5F4F8")};
  --popover-foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --secondary: ${v("--secondary", dark ? "#1C1C23" : "#E9E7EE")};
  --secondary-foreground: ${v("--secondary-foreground", dark ? "#E4E4E7" : "#393642")};
  --border: ${v("--border", dark ? "#22222A" : "#E8E6EE")};
  --ring: ${v("--focus", dark ? "#B49AEF" : "#6750A4")};
  --primary: ${v("--accent", dark ? "#B49AEF" : "#6750A4")};
  --primary-foreground: ${v("--accent-foreground", dark ? "#211831" : "#FFFFFF")};
  --accent: ${v("--accent", dark ? "#B49AEF" : "#6750A4")};
  --accent-foreground: ${v("--accent-foreground", dark ? "#211831" : "#FFFFFF")};
  --accent-surface: ${v("--accent-surface", dark ? "#3C3256" : "#E3DCF2")};
  --accent-surface-foreground: ${v("--accent-surface-foreground", dark ? "#E9DFFF" : "#302440")};
  --destructive: ${v("--error", dark ? "#F87171" : "#DC2626")};
  --destructive-foreground: ${dark ? "#2A0A0A" : "#FFFFFF"};
  --destructive-surface: ${dark ? "rgba(248,113,113,.16)" : "rgba(220,38,38,.12)"};
  --warning: ${v("--warning", dark ? "#FBBF24" : "#D97706")};
  --warning-foreground: ${dark ? "#2A1A00" : "#FFFFFF"};
  --warning-surface: ${dark ? "rgba(251,191,36,.16)" : "rgba(217,119,6,.12)"};
  --success: ${v("--success", dark ? "#4ADE80" : "#16A34A")};
  --info: ${dark ? "#60A5FA" : "#2563EB"};
  --code-background: ${v("--code-background", dark ? "#0A0A0D" : "#EDEBF1")};
  --code-foreground: ${v("--code-foreground", dark ? "#D4D4DA" : "#36343C")};
  --chart-1: ${v("--accent", dark ? "#B49AEF" : "#6750A4")};
  --chart-2: ${dark ? "#60A5FA" : "#2563EB"};
  --chart-3: ${v("--success", dark ? "#4ADE80" : "#16A34A")};
  --chart-4: ${v("--warning", dark ? "#FBBF24" : "#D97706")};
  --chart-5: ${dark ? "#F472B6" : "#DB2777"};
  --chart-6: ${dark ? "#34D399" : "#0D9488"};
  --radius: 12px;
  --font-sans: ${v("--font-sans", "system-ui, sans-serif")};
  --font-mono: ${v("--font-mono", "ui-monospace, monospace")};
  color-scheme: ${appearance};
}
html { padding: 8px; box-sizing: border-box; background: transparent; color: var(--foreground); font-family: var(--font-sans); }
body { margin: 0; background: transparent; color: var(--foreground); font-family: var(--font-sans); }
*, *::before, *::after { box-sizing: border-box; }
</style>
<script data-tavcode-resize>
(function(){
  var id=${JSON.stringify(frameId)};
  function report(){
    var b=document.body;
    var h=Math.ceil(b?b.getBoundingClientRect().height+16:document.documentElement.scrollHeight);
    if(h>0) parent.postMessage({type:"tavcode:html-height",id:id,height:h},"*");
  }
  window.addEventListener("load",function(){report();setTimeout(report,100);setTimeout(report,400);});
  if(typeof ResizeObserver!=="undefined"){
    var ro=new ResizeObserver(report);
    window.addEventListener("DOMContentLoaded",function(){if(document.body)ro.observe(document.body);ro.observe(document.documentElement);report();});
  }
})();
</script>`;
  if (/<head\b[^>]*>/i.test(rawHtml)) {
    return rawHtml.replace(/<head\b[^>]*>/i, (m) => `${m}\n${baseStyle}`);
  }
  if (/<html\b[^>]*>/i.test(rawHtml)) {
    return rawHtml.replace(/<html\b[^>]*>/i, (m) => `${m}\n<head>${baseStyle}</head>`);
  }
  return `<!doctype html><html><head><meta charset="utf-8">${baseStyle}</head><body>${rawHtml}</body></html>`;
}

const HtmlRenderFrame: React.FC<{ event: ThreadEvent }> = ({ event }) => {
  const { resolvedAppearance, activeThemeId } = useAppStore();
  const title = String(event.payload.title ?? "HTML 預覽");
  const rawHtml = String(event.payload.html ?? "");
  const initialHeight = Math.max(80, Math.min(2000, Number(event.payload.height) || 360));
  const [height, setHeight] = useState(initialHeight);
  const [reloadKey, setReloadKey] = useState(0);
  const [fullscreen, setFullscreen] = useState(false);

  const srcDoc = useMemo(
    () => buildLiveHtmlDoc(rawHtml, event.id, resolvedAppearance),
    [rawHtml, event.id, resolvedAppearance, activeThemeId, reloadKey],
  );

  useEffect(() => {
    const onMsg = (ev: MessageEvent) => {
      const d = ev.data as { type?: string; id?: string; height?: number } | null;
      if (d?.type === "tavcode:html-height" && d.id === event.id && typeof d.height === "number") {
        setHeight(Math.max(80, Math.min(20000, Math.ceil(d.height))));
      }
    };
    window.addEventListener("message", onMsg);
    return () => window.removeEventListener("message", onMsg);
  }, [event.id]);

  return (
    <>
      <div className="html-preview-wrap" data-timeline-row-kind="html_render">
        <div className="html-preview-bar">
          <span className="truncate">{title}</span>
          <button type="button" title="重新載入" onClick={() => setReloadKey((k) => k + 1)}>
            <RefreshCw />
          </button>
          <button type="button" title="全螢幕檢視" onClick={() => setFullscreen(true)}>
            <Maximize2 />
          </button>
        </div>
        <iframe
          key={reloadKey}
          title={title}
          srcDoc={srcDoc}
          sandbox="allow-scripts"
          className="html-preview-frame"
          style={{ height }}
        />
      </div>
      {fullscreen && (
        <div className="veil" onMouseDown={(e) => e.target === e.currentTarget && setFullscreen(false)}>
          <div className="dialog html-fullscreen" role="dialog" aria-label={title}>
            <header>
              <span className="truncate" style={{ color: "var(--text)" }}>
                {title}
              </span>
              <button type="button" title="關閉全螢幕" onClick={() => setFullscreen(false)}>
                <X />
              </button>
            </header>
            <iframe
              title={title}
              srcDoc={srcDoc}
              sandbox="allow-scripts"
              className="min-h-0 w-full flex-1 border-0"
            />
          </div>
        </div>
      )}
    </>
  );
};

const MarkdownMessage: React.FC<{
  text: string;
  createdAt: string;
  showActions?: boolean;
  onZoomImage?: (src: string, alt: string) => void;
}> = ({ text, createdAt, showActions = true, onZoomImage }) => {
  const [copied, setCopied] = useState(false);
  const html = useMemo(() => renderMarkdown(text), [text]);

  const handleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    const zoomImg = target.closest("[data-zoom-src]") as HTMLElement | null;
    if (zoomImg?.dataset.zoomSrc && onZoomImage) {
      onZoomImage(zoomImg.dataset.zoomSrc, zoomImg.dataset.zoomAlt || "");
      return;
    }
    const threadBtn = target.closest("[data-thread-ref]") as HTMLElement | null;
    if (threadBtn?.dataset.threadRef) {
      appActions.selectThread(threadBtn.dataset.threadRef);
      return;
    }
    const copyBtn = target.closest("[data-copy-code]") as HTMLButtonElement | null;
    if (copyBtn?.dataset.copyCode) {
      const decoded = decodeURIComponent(copyBtn.dataset.copyCode);
      void copyText(decoded).then((ok) => {
        if (ok) {
          const prev = copyBtn.textContent;
          copyBtn.textContent = "已複製";
          window.setTimeout(() => {
            copyBtn.textContent = prev || "複製";
          }, 1400);
        }
      });
    }
  };

  return (
    <div data-timeline-row-kind="assistant" className="group my-3">
      <div
        className="chat-markdown"
        data-streaming={!showActions ? "" : undefined}
        onClick={handleClick}
        dangerouslySetInnerHTML={{ __html: html }}
      />
      {showActions && (
        <div
          className="mt-1.5 flex items-center gap-2 text-[11px] opacity-80"
          style={{ color: "var(--text-muted)" }}
        >
          <button
            type="button"
            onClick={() => {
              void copyText(text).then((ok) => {
                if (ok) {
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1400);
                }
              });
            }}
            className="inline-flex items-center gap-1 rounded px-1 py-0.5 hover:bg-black/5 dark:hover:bg-white/5"
            title="複製回覆"
          >
            {copied ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
          </button>
          <span>{formatClockTime(createdAt)}</span>
        </div>
      )}
    </div>
  );
};

function Tool({ event: e }: { event: ThreadEvent }) {
  const [open, toggle] = useState(false);
  const p = e.payload;
  const output = p.rawOutput ?? p.content ?? p.result ?? p.output;
  return (
    <div className="tool">
      <button aria-expanded={open} onClick={() => toggle(!open)}>
        <Terminal />
        <span className="truncate">{String(p.title || p.name || p.toolName || "執行工具")}</span>
        {p.status === "failed" && <AlertCircle className="minus" />}
        {open ? <ChevronDown /> : <ChevronRight />}
      </button>
      {open && (
        <pre>
          {[p.rawInput, p.terminalOutput, output]
            .filter(Boolean)
            .map((x) => (typeof x === "string" ? x : JSON.stringify(x, null, 2)))
            .join("\n") || String(p.status ?? "等待結果")}
        </pre>
      )}
    </div>
  );
}
const Message = React.memo(function Message({
  event: e,
  onZoomImage,
  secretStatusById,
}: {
  event: ThreadEvent;
  onZoomImage: (src: string, alt: string) => void;
  secretStatusById: Map<string, string>;
}) {
  const p = e.payload,
    text = String(p.content ?? p.text ?? p.message ?? "");
  switch (e.kind) {
    case "assistant_delta":
    case "assistant_message":
      return (
        <MarkdownMessage
          text={text}
          createdAt={e.createdAt}
          showActions={e.kind === "assistant_message"}
          onZoomImage={onZoomImage}
        />
      );
    case "user_message":
      return (
        <div data-user-message-bubble="" id={e.id} className="bubble">
          {Array.isArray(p.attachments) &&
            p.attachments.map((a, i) =>
              a.mimeType?.startsWith("image/") ? (
                <img
                  key={i}
                  src={a.dataUrl}
                  alt={a.name}
                  className="cursor-zoom-in"
                  onClick={() => onZoomImage(a.dataUrl, a.name || "")}
                />
              ) : (
                <span key={i}>{a.name}</span>
              ),
            )}
          <div
            onClick={(ev) => {
              const id = (ev.target as HTMLElement).dataset.threadRef;
              if (id) appActions.selectThread(id);
            }}
            dangerouslySetInnerHTML={{ __html: renderTextWithThreadRefs(text) }}
          />
        </div>
      );
    case "html_render":
      return <HtmlRenderFrame event={e} />;
    case "approval_request":
      return <ApprovalCard threadId={e.threadId} event={e} />;
    case "secret_request":
      return (
        <SecretRequestCard
          threadId={e.threadId}
          event={e}
          resolvedStatus={secretStatusById.get(String(e.payload.requestId ?? e.id))}
        />
      );
    case "thinking_delta":
      return (
        <details>
          <summary>思考過程</summary>
          <p className="whitespace-pre-wrap">{text}</p>
        </details>
      );
    case "tool_call":
    case "tool_update":
      return <Tool event={e} />;
    case "context_compacted":
      return (
        <div className="waiting">
          <Minimize2 />
          已壓縮上下文 {String(p.beforeTokens ?? p.before ?? "")} → {String(p.afterTokens ?? p.after ?? "")}
        </div>
      );
    case "error":
      return <p className="minus break-words">{text}</p>;
    case "system_notice":
      return <p>{text}</p>;
    case "status_change":
      return p.status === "stopped" ? <small>已停止</small> : null;
    case "subagent_spawned":
    case "subagent_completed":
      return (
        <button className="waiting" onClick={() => appActions.openSurface("subagents")}>
          子代理 · {String(p.title)}{" "}
          {e.kind === "subagent_completed" ? (p.outcome === "error" ? "失敗" : "已完成") : ""}
        </button>
      );
    default:
      return null;
  }
});
export function TimelineView({ threadId, compact }: TimelineViewProps) {
  const { events, loading } = useThreadEvents(threadId);
  const scroll = useRef<HTMLDivElement>(null),
    follow = useRef(true);
  const turns = events.filter((e) => e.kind === "user_message");
  const [active, setActive] = useState("");
  const [zoomed, setZoomed] = useState<{ src: string; alt: string } | null>(null);
  const openZoom = React.useCallback((src: string, alt: string) => setZoomed({ src, alt }), []);
  useEffect(() => {
    if (!zoomed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setZoomed(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [zoomed]);
  React.useLayoutEffect(() => {
    const el = scroll.current!;
    const sync = () => {
      if (follow.current) el.scrollTop = el.scrollHeight;
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el.firstElementChild!);
    return () => ro.disconnect();
  }, [threadId]);
  const secretStatusById = useMemo(() => {
    const map = new Map<string, string>();
    for (const e of events) {
      if (e.kind === "secret_resolved" && e.payload.requestId) {
        map.set(String(e.payload.requestId), String(e.payload.status ?? "submitted"));
      }
    }
    return map;
  }, [events]);
  const groups = useMemo(() => {
    const result: ThreadEvent[][] = [];
    for (const e of events) {
      const last = result.at(-1);
      if (e.kind === "tool_call" && last?.[0].kind === "tool_call") last.push(e);
      else result.push([e]);
    }
    return result;
  }, [events]);
  return (
    <div className="history">
      <div
        className="scroll"
        ref={scroll}
        onScroll={(ev) => {
          const el = ev.currentTarget;
          follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 50;
          setActive(
            turns
              .slice()
              .reverse()
              .find(
                (e) =>
                  (document.getElementById(e.id)?.getBoundingClientRect().top ?? Infinity) <
                  innerHeight * 0.55,
              )?.id ?? "",
          );
        }}
      >
        <div className="stream">
          {loading && !events.length && <p className="empty">載入中…</p>}
          {groups.map((g) =>
            g.length === 1 ? (
              <Message event={g[0]} key={g[0].id} onZoomImage={openZoom} secretStatusById={secretStatusById} />
            ) : (
              <details className="tools" key={g[0].id}>
                <summary>執行 {g.length} 項工具</summary>
                {g.map((e) => (
                  <Message event={e} key={e.id} onZoomImage={openZoom} secretStatusById={secretStatusById} />
                ))}
              </details>
            ),
          )}
        </div>
      </div>
      {!compact && turns.length > 1 && (
        <nav className="turns">
          {turns.map((e) => (
            <button
              key={e.id}
              aria-current={(active || turns.at(-1)?.id) === e.id}
              title={String(e.payload.content)}
              onClick={() => {
                follow.current = false;
                document.getElementById(e.id)?.scrollIntoView({ behavior: "smooth", block: "start" });
              }}
            />
          ))}
        </nav>
      )}
      {zoomed && (
        <div className="veil lightbox-veil" onMouseDown={(e) => e.target === e.currentTarget && setZoomed(null)}>
          <div className="lightbox" role="dialog" aria-label={zoomed.alt || "圖片預覽"}>
            <button type="button" className="lightbox-close" title="關閉" onClick={() => setZoomed(null)}>
              <X />
            </button>
            <img src={zoomed.src} alt={zoomed.alt} />
            {zoomed.alt && <figcaption>{zoomed.alt}</figcaption>}
          </div>
        </div>
      )}
    </div>
  );
}
