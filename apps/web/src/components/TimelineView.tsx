import type { ThreadEvent } from "@tavcode/shared";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Minimize2,
  ShieldAlert,
  Terminal,
} from "lucide-react";
import React, { useMemo, useRef, useState } from "react";
import { copyText, formatClockTime } from "../lib/format";
import { renderMarkdown, renderTextWithThreadRefs } from "../lib/markdown";
import { appActions, useThreadEvents } from "../store/useAppStore";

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

const MarkdownMessage: React.FC<{ text: string; createdAt: string; showActions?: boolean }> = ({
  text,
  createdAt,
  showActions = true,
}) => {
  const [copied, setCopied] = useState(false);
  const html = useMemo(() => renderMarkdown(text), [text]);

  const handleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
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
      <div className="chat-markdown" onClick={handleClick} dangerouslySetInnerHTML={{ __html: html }} />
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
const Message = React.memo(function Message({ event: e }: { event: ThreadEvent }) {
  const p = e.payload,
    text = String(p.content ?? p.text ?? p.message ?? "");
  switch (e.kind) {
    case "assistant_delta":
    case "assistant_message":
      return (
        <MarkdownMessage text={text} createdAt={e.createdAt} showActions={e.kind === "assistant_message"} />
      );
    case "user_message":
      return (
        <div data-user-message-bubble="" id={e.id} className="bubble">
          {Array.isArray(p.attachments) &&
            p.attachments.map((a, i) =>
              a.mimeType?.startsWith("image/") ? (
                <img key={i} src={a.dataUrl} alt={a.name} />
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
    case "approval_request":
      return <ApprovalCard threadId={e.threadId} event={e} />;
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
          Subagents · {String(p.title)}{" "}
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
              <Message event={g[0]} key={g[0].id} />
            ) : (
              <details className="tools" key={g[0].id}>
                <summary>執行 {g.length} 項工具</summary>
                {g.map((e) => (
                  <Message event={e} key={e.id} />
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
    </div>
  );
}
