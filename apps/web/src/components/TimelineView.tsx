import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Minimize2,
  ShieldAlert,
  Sparkles,
  Terminal,
  X,
} from "lucide-react";
import type { ThreadEvent } from "@tavcode/shared";
import { appActions } from "../store/useAppStore";
import { copyText, formatClockTime, formatCompactCount } from "../lib/format";
import { renderMarkdown, renderTextWithThreadRefs } from "../lib/markdown";

interface TimelineViewProps {
  threadId: string;
  events: ThreadEvent[];
  loading: boolean;
  compact?: boolean;
}

const ToolCallCard: React.FC<{ event: ThreadEvent }> = ({ event }) => {
  const [expanded, setExpanded] = useState(false);
  const p = event.payload;
  const title = String(p.title ?? p.name ?? p.toolName ?? "Tool call");
  const status = String(p.status ?? "completed").toLowerCase();
  const isRunning = status === "running" || status === "pending" || status === "in_progress";
  const isError = status === "error" || status === "failed";
  const rawInput = p.input ?? p.arguments ?? p.args ?? p.rawInput;
  const rawOutput = p.output ?? p.result ?? p.rawOutput ?? p.content;

  return (
    <div
      data-timeline-row-kind="tool"
      className="my-1.5 overflow-hidden rounded-xl border text-[12px]"
      style={{
        background: "var(--surface)",
        borderColor: "var(--border)",
      }}
    >
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
        className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left hover:bg-black/[0.025] dark:hover:bg-white/[0.03]"
      >
        <div className="flex min-w-0 items-center gap-2">
          {expanded ? (
            <ChevronDown className="h-3.5 w-3.5 shrink-0 opacity-60" />
          ) : (
            <ChevronRight className="h-3.5 w-3.5 shrink-0 opacity-60" />
          )}
          <Terminal className="h-3.5 w-3.5 shrink-0 opacity-60" />
          <span className="truncate font-medium" style={{ color: "var(--text)" }}>
            {title}
          </span>
        </div>

        <span
          className="flex shrink-0 items-center gap-1.5 text-[11px]"
          style={{
            color: isError ? "var(--error)" : isRunning ? "var(--accent)" : "var(--text-muted)",
          }}
        >
          <span
            className={`h-1.5 w-1.5 rounded-full ${isRunning ? "animate-pulse" : ""}`}
            style={{
              background: isError
                ? "var(--error)"
                : isRunning
                  ? "var(--accent)"
                  : "var(--success)",
            }}
          />
          {isRunning ? "執行中" : isError ? "失敗" : "完成"}
        </span>
      </button>

      {expanded && (
        <div
          className="space-y-2 border-t px-3 py-2 font-mono text-[11.5px]"
          style={{
            borderColor: "var(--border)",
            background: "var(--code-background)",
            color: "var(--code-foreground)",
          }}
        >
          {rawInput !== undefined && (
            <div>
              <div className="mb-1 text-[10.5px] opacity-60">Input</div>
              <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-all">
                {typeof rawInput === "string" ? rawInput : JSON.stringify(rawInput, null, 2)}
              </pre>
            </div>
          )}
          {rawOutput !== undefined && (
            <div>
              <div className="mb-1 text-[10.5px] opacity-60">Output</div>
              <pre className="max-h-56 overflow-auto whitespace-pre-wrap break-all">
                {typeof rawOutput === "string" ? rawOutput : JSON.stringify(rawOutput, null, 2)}
              </pre>
            </div>
          )}
          {rawInput === undefined && rawOutput === undefined && (
            <div className="opacity-60">無詳細參數或輸出</div>
          )}
        </div>
      )}
    </div>
  );
};

const ThinkingBlock: React.FC<{ text: string }> = ({ text }) => {
  const [open, setOpen] = useState(false);
  return (
    <div data-timeline-row-kind="thinking" className="my-1.5">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="inline-flex items-center gap-1.5 rounded-full px-2 py-1 text-[11.5px] hover:bg-black/5 dark:hover:bg-white/5"
        style={{ color: "var(--text-muted)" }}
      >
        <Sparkles className="h-3 w-3 opacity-70" />
        <span>思考過程</span>
        {open ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}
      </button>
      {open && (
        <div
          className="mt-1 whitespace-pre-wrap rounded-xl border px-3 py-2 text-[12px] leading-relaxed"
          style={{
            background: "var(--muted)",
            borderColor: "var(--border)",
            color: "var(--text-muted)",
          }}
        >
          {text}
        </div>
      )}
    </div>
  );
};

const ApprovalCard: React.FC<{ threadId: string; event: ThreadEvent }> = ({ threadId, event }) => {
  const [busy, setBusy] = useState(false);
  const p = event.payload;
  const requestId = String(p.requestId ?? event.id);
  const title = String(p.title ?? p.toolName ?? "請求權限核准");
  const description = String(p.description ?? p.command ?? "");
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
          <button
            type="button"
            data-slot="button"
            disabled={busy}
            onClick={() => void decide("approve_always")}
            className="rounded-full border px-3 py-1 text-[12px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)", color: "var(--text)" }}
          >
            總是允許
          </button>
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
      <div
        className="chat-markdown"
        onClick={handleClick}
        dangerouslySetInnerHTML={{ __html: html }}
      />
      {showActions && (
        <div
          className="mt-1.5 flex items-center gap-2 text-[11px] opacity-0 transition-opacity group-hover:opacity-100"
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

export const TimelineView: React.FC<TimelineViewProps> = ({
  threadId,
  events,
  loading,
  compact = false,
}) => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickBottomRef = useRef(true);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    stickBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 96;
  };

  // Auto-scroll on new events or streaming deltas when user is near the bottom
  const lastEvent = events[events.length - 1];
  const lastSig = lastEvent
    ? `${events.length}:${lastEvent.seq}:${String(lastEvent.payload.text ?? "").length}`
    : "0";

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !stickBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [threadId, lastSig]);

  useEffect(() => {
    stickBottomRef.current = true;
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [threadId]);

  if (loading && events.length === 0) {
    return (
      <div className="flex flex-1 items-center justify-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
        載入對話紀錄中…
      </div>
    );
  }

  return (
    <div
      ref={scrollRef}
      onScroll={handleScroll}
      className={`messages-timeline-scroll min-h-0 flex-1 overflow-y-auto ${
        compact ? "px-3.5 pb-6 pt-3" : "px-4 pb-20 pt-5 sm:px-8"
      }`}
    >
      <div className={compact ? "mx-auto w-full" : "mx-auto w-full max-w-[760px]"}>
        {events.length === 0 ? (
          <div className="py-12 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
            尚無訊息
          </div>
        ) : (
          events.map((ev) => {
            const p = ev.payload;
            switch (ev.kind) {
              case "user_message": {
                const content = String(p.content ?? p.text ?? "");
                const attachments = Array.isArray(p.attachments)
                  ? (p.attachments as Array<{ name: string; mimeType?: string; dataUrl?: string }>)
                  : [];
                return (
                  <div
                    key={ev.id}
                    data-timeline-row-kind="user"
                    className="my-3.5 flex flex-col items-end gap-1.5"
                  >
                    {attachments.length > 0 && (
                      <div className="flex flex-wrap justify-end gap-2">
                        {attachments.map((att, idx) =>
                          att.dataUrl && att.mimeType?.startsWith("image/") ? (
                            <img
                              key={idx}
                              src={att.dataUrl}
                              alt={att.name}
                              className="max-h-52 max-w-xs rounded-2xl border object-contain"
                              style={{ borderColor: "var(--border)" }}
                            />
                          ) : (
                            <span
                              key={idx}
                              className="rounded-xl border px-2.5 py-1 text-[11.5px]"
                              style={{ background: "var(--surface)", borderColor: "var(--border)" }}
                            >
                              {att.name}
                            </span>
                          )
                        )}
                      </div>
                    )}
                    <div
                      data-user-message-bubble=""
                      className="max-w-[88%] whitespace-pre-wrap break-words rounded-[20px] border px-4 py-2.5 text-[13.5px] leading-[1.55]"
                      style={{
                        background: "var(--message-surface)",
                        color: "var(--message-foreground)",
                        borderColor: "var(--border)",
                      }}
                      onClick={(e) => {
                        const target = e.target as HTMLElement;
                        const btn = target.closest("[data-thread-ref]") as HTMLElement | null;
                        if (btn?.dataset.threadRef) {
                          appActions.selectThread(btn.dataset.threadRef);
                        }
                      }}
                      dangerouslySetInnerHTML={{ __html: renderTextWithThreadRefs(content) }}
                    />
                  </div>
                );
              }

              case "assistant_message":
              case "assistant_delta": {
                const text = String(p.content ?? p.text ?? p.delta ?? "");
                if (!text) return null;
                return (
                  <MarkdownMessage
                    key={ev.id}
                    text={text}
                    createdAt={ev.createdAt}
                    showActions={ev.kind === "assistant_message"}
                  />
                );
              }

              case "thinking_delta": {
                const text = String(p.text ?? p.delta ?? "");
                if (!text) return null;
                return <ThinkingBlock key={ev.id} text={text} />;
              }

              case "tool_call":
              case "tool_update":
                return <ToolCallCard key={ev.id} event={ev} />;

              case "approval_request":
                return <ApprovalCard key={ev.id} threadId={threadId} event={ev} />;

              case "approval_resolved":
              case "status_change":
                return null;

              case "context_compacted": {
                const from = Number(p.fromTokens ?? p.before ?? 0);
                const to = Number(p.toTokens ?? p.after ?? 0);
                return (
                  <div
                    key={ev.id}
                    data-timeline-row-kind="compacted"
                    className="my-3 flex items-center gap-2 text-[11.5px] tabular-nums"
                    style={{ color: "var(--text-muted)" }}
                  >
                    <Minimize2 className="h-3.5 w-3.5 opacity-70" />
                    <span>
                      Context compacted
                      {from > 0 || to > 0
                        ? ` (${formatCompactCount(from)} → ${formatCompactCount(to)} tokens)`
                        : ""}
                    </span>
                  </div>
                );
              }

              case "subagent_spawned":
              case "subagent_completed": {
                const childId = String(p.childThreadId ?? p.threadId ?? "");
                const label = String(p.title ?? p.label ?? childId);
                return (
                  <div
                    key={ev.id}
                    data-timeline-row-kind="subagent"
                    className="my-2 flex items-center gap-2 text-[11.5px]"
                    style={{ color: "var(--text-muted)" }}
                  >
                    <span
                      className="h-1.5 w-1.5 rounded-full"
                      style={{
                        background:
                          ev.kind === "subagent_completed" ? "var(--success)" : "var(--warning)",
                      }}
                    />
                    <span>
                      {ev.kind === "subagent_completed" ? "Subagent 完成：" : "已派發 Subagent："}
                    </span>
                    {childId ? (
                      <button
                        type="button"
                        onClick={() => appActions.selectThread(childId)}
                        className="thread-ref-chip"
                      >
                        {label}
                      </button>
                    ) : (
                      <span>{label}</span>
                    )}
                  </div>
                );
              }

              case "error":
                return (
                  <div
                    key={ev.id}
                    data-timeline-row-kind="error"
                    className="my-2 flex items-start gap-2 rounded-xl border px-3 py-2 text-[12.5px]"
                    style={{
                      background: "color-mix(in srgb, var(--error) 8%, transparent)",
                      borderColor: "color-mix(in srgb, var(--error) 28%, transparent)",
                      color: "var(--error)",
                    }}
                  >
                    <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
                    <span className="whitespace-pre-wrap break-words">
                      {String(p.message ?? p.error ?? "發生未知錯誤")}
                    </span>
                  </div>
                );

              case "system_notice":
              default:
                return (
                  <div
                    key={ev.id}
                    data-timeline-row-kind="notice"
                    className="my-2 flex items-center gap-1.5 text-[11.5px]"
                    style={{ color: "var(--text-muted)" }}
                  >
                    {p.dismissible ? <X className="h-3 w-3" /> : null}
                    <span>{String(p.message ?? p.text ?? "")}</span>
                  </div>
                );
            }
          })
        )}
      </div>
    </div>
  );
};
