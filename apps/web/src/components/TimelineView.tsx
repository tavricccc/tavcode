import { eventImages } from "../lib/conversationFiles";
import { useImagePreview } from "./useImagePreview";
import { timelineBlocks } from "../lib/timelineBlocks";
import type { ThreadEvent } from "@tavcode/shared";
import {
  AlertCircle,
  ArrowDown,
  Archive,
  ArchiveRestore,
  Bot,
  Info,
  CircleDot,
  CircleStop,
  Gauge,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Copy,
  Eye,
  Hammer,
  KeyRound,
  ListChecks,
  Maximize2,
  Minimize2,
  RefreshCw,
  Search,
  ShieldAlert,
  ShieldQuestion,
  SquarePen,
  Terminal,
  Wrench,
  X,
} from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";
import { copyText, formatClockTime } from "../lib/format";
import { turnImages } from "../lib/conversationFiles";
import { FileGallery, useFileBlob, useFileMenu } from "./ConversationFiles";
import { renderTextWithThreadRefs } from "../lib/markdown";
import { usePresence } from "../lib/usePresence";
import { appActions, useAppStore, useThreadEvents } from "../store/useAppStore";
import { AutoScrollPre } from "./AutoScrollPre";
import { Disclosure } from "./Disclosure";
import { Md3eLoader } from "./Md3eLoader";
import { StreamMarkdown } from "./StreamMarkdown";
import { ProviderBadgeIcon } from "./ProviderIcons";

interface TimelineViewProps {
  threadId: string;
  compact?: boolean;
  findOpen?: boolean;
  initialFindQuery?: string;
  findFocusNonce?: number;
  onCloseFind?: () => void;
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
  const acpOptions = Array.isArray(p.options)
    ? (p.options as Array<{ optionId?: string; kind?: string; name?: string }>).filter(
        (o) => o && typeof o.optionId === "string",
      )
    : [];

  const decide = async (choice: "approve" | "approve_always" | "deny" | "deny_always", optionId?: string) => {
    setBusy(true);
    try {
      await appActions.approveTool(threadId, requestId, choice, optionId);
    } finally {
      setBusy(false);
    }
  };

  const optionAction = (kind?: string): "approve" | "approve_always" | "deny" | "deny_always" => {
    if (kind === "allow_always") return "approve_always";
    if (kind === "reject_always") return "deny_always";
    if (kind === "reject_once" || kind === "reject" || kind === "deny") return "deny";
    return "approve";
  };

  const optionLabel = (opt: { kind?: string; name?: string }): string => {
    if (opt.name?.trim()) return opt.name.trim();
    if (opt.kind === "allow_always") return "總是允許";
    if (opt.kind === "reject_always") return "總是拒絕";
    if (opt.kind === "reject_once") return "拒絕";
    return "允許一次";
  };

  const optionBtnClass = (kind?: string): string => {
    if (kind === "allow_once" || kind === "allow") return "md-btn md-btn-sm md-btn-filled";
    if (kind === "allow_always") return "md-btn md-btn-sm md-btn-tonal";
    return "md-btn md-btn-sm md-btn-danger";
  };

  return (
    <div
      data-timeline-row-kind="approval"
      data-pending={!resolved}
      className="md-timeline-card"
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
          <span
            className="thread-state"
            data-tone={decision === "deny" || decision === "deny_always" ? "error" : "success"}
          >
            {decision === "deny" || decision === "deny_always" ? <X /> : <Check />}
            {decision === "deny_always"
              ? "已永遠拒絕"
              : decision === "deny"
                ? "已拒絕"
                : decision === "approve_always"
                  ? "已永遠允許"
                  : "已允許"}
          </span>
        )}
      </div>

      {description && (
        <pre
          className="mt-2.5 max-h-40 overflow-auto rounded-2xl px-3 py-2.5 font-mono text-[11.5px] leading-[1.55] whitespace-pre-wrap break-all"
          style={{
            background: "var(--code-background)",
            color: "var(--code-foreground)",
          }}
        >
          {description}
        </pre>
      )}

      {!resolved && (
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {acpOptions.length > 0 ? (
            acpOptions.map((opt) => (
              <button
                key={opt.optionId}
                type="button"
                data-slot="button"
                disabled={busy}
                onClick={() => void decide(optionAction(opt.kind), opt.optionId)}
                className={optionBtnClass(opt.kind)}
              >
                {optionLabel(opt)}
              </button>
            ))
          ) : (
            <>
              <button
                type="button"
                data-slot="button"
                disabled={busy}
                onClick={() => void decide("approve")}
                className="md-btn md-btn-sm md-btn-filled"
              >
                允許一次
              </button>
              <button
                type="button"
                data-slot="button"
                disabled={busy}
                onClick={() => void decide("deny")}
                className="md-btn md-btn-sm md-btn-danger"
              >
                拒絕
              </button>
            </>
          )}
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
      data-pending={!resolved}
      className="md-timeline-card"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2 font-medium" style={{ color: "var(--text)" }}>
          <KeyRound
            className="h-4 w-4 shrink-0"
            style={{ color: resolved ? "var(--text-muted)" : "var(--accent)" }}
          />
          <span className="truncate">{label}</span>
        </div>
        <span
          className={resolved ? "thread-state" : "text-[11.5px]"}
          data-tone={resolved ? (resolvedStatus === "submitted" ? "success" : "muted") : undefined}
          style={!resolved ? { color: "var(--text-muted)" } : undefined}
        >
          {resolved && (resolvedStatus === "submitted" ? <Check /> : <CircleStop />)}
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
        <p className="mt-1.5 text-[12.5px] leading-[1.55]" style={{ color: "var(--text-muted)" }}>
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
            className="md-input min-w-[180px] flex-1"
          />
          <button
            type="submit"
            disabled={busy || !value}
            className="md-btn md-btn-filled"
          >
            送出
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void submit(true)}
            className="md-btn"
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
  --background: ${v("--canvas", dark ? "#212123" : "#FFFFFF")};
  --foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --muted: ${v("--muted", dark ? "#2A2A2D" : "#F5F4F8")};
  --muted-foreground: ${v("--text-muted", dark ? "#B0AFB6" : "#605C68")};
  --card: ${v("--surface", dark ? "#262629" : "#FFFFFF")};
  --card-foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --popover: ${v("--surface-overlay", dark ? "#2E2E32" : "#F5F4F8")};
  --popover-foreground: ${v("--text", dark ? "#ECECEF" : "#222126")};
  --secondary: ${v("--secondary", dark ? "#323236" : "#E9E7EE")};
  --secondary-foreground: ${v("--secondary-foreground", dark ? "#E4E4E7" : "#393642")};
  --border: ${v("--border", dark ? "#37373B" : "#E8E6EE")};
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
  --code-background: ${v("--code-background", dark ? "#18181A" : "#EDEBF1")};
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

/** A finished reply keeps the identity of the stream it came from. */
const streamIdOf = (event: ThreadEvent) => String(event.payload._streamId ?? event.id);

const MarkdownMessage: React.FC<{
  event: ThreadEvent;
  text: string;
  createdAt: string;
  final?: boolean;
  showActions?: boolean;
  streaming?: boolean;
  showDot?: boolean;
  skipReveal?: boolean;
  onZoomImage?: (src: string, alt: string) => void;
}> = ({ event, text, createdAt, final, showActions = true, streaming, showDot = false, skipReveal, onZoomImage }) => {
  const [copied, setCopied] = useState(false);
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
    <div data-event-file={showActions ? event.id : undefined} data-timeline-row-kind="assistant" className="group my-1.5">
      <StreamMarkdown
        text={text}
        conversation
        streaming={streaming}
        showDot={showDot}
        streamId={streamIdOf(event)}
        skipReveal={skipReveal}
        onClick={handleClick}
      />
      {final && (
        <div
          className="message-actions mt-1.5 flex items-center gap-2 text-[12.5px] tabular-nums"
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
          <time dateTime={createdAt}>{formatClockTime(createdAt)}</time>
        </div>
      )}
    </div>
  );
};

function formatElapsed(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  if (sec < 1) return "<1s";
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return s ? `${m}m ${s}s` : `${m}m`;
}

function shortenPath(raw: string): string {
  const norm = raw.replace(/\\/g, "/");
  const m = norm.match(/\/projects\/(.+)$/i) ?? norm.match(/\/([^/]+\/[^/]+\/[^/]+)$/);
  return m ? m[1] : norm;
}

import { editPaths } from "../lib/editPaths";

function unwrapConsoleFence(raw: string): string {
  const trimmed = raw.trim();
  const m = trimmed.match(/^(`{3,})(?:console|sh|bash|shell|text|output)?\r?\n([\s\S]*?)\r?\n\1$/);
  return m ? m[2] : raw;
}

function formatToolCallContent(content: unknown): string {
  if (!Array.isArray(content) || !content.length) return "";
  const parts: string[] = [];
  for (const item of content) {
    if (!item || typeof item !== "object") continue;
    const entry = item as Record<string, unknown>;
    if (entry.type === "content" && entry.content && typeof entry.content === "object") {
      const block = entry.content as Record<string, unknown>;
      if (typeof block.text === "string") parts.push(unwrapConsoleFence(block.text));
      else if (block.type === "resource_link" && typeof block.uri === "string") {
        parts.push(String(block.name || block.uri));
      } else if (block.type === "resource" && block.resource && typeof block.resource === "object") {
        const res = block.resource as { text?: unknown; uri?: unknown };
        if (typeof res.text === "string") parts.push(res.text);
        else if (typeof res.uri === "string") parts.push(res.uri);
      }
    } else if (entry.type === "text" && typeof entry.text === "string") {
      parts.push(unwrapConsoleFence(entry.text));
    } else if (entry.type === "diff" && typeof entry.path === "string") {
      const header = `--- ${entry.path}`;
      const newText = typeof entry.newText === "string" ? entry.newText : "";
      parts.push(newText ? `${header}\n${newText}` : header);
    } else if (entry.type === "terminal" && typeof entry.terminalId === "string") {
      parts.push(`[terminal ${entry.terminalId}]`);
    }
  }
  return parts.join("\n").trim();
}

function extractToolMeta(p: Record<string, unknown>, details = false) {
  const rawName = String(p.title || p.name || p.toolName || "執行工具");
  const acpKind = typeof p.kind === "string" ? p.kind.toLowerCase() : "";
  const fallbackKindStr = String(p.toolName ?? p.name ?? rawName).toLowerCase();
  const input = (p.rawInput && typeof p.rawInput === "object" ? p.rawInput : null) as Record<
    string,
    unknown
  > | null;
  const cmd =
    typeof input?.CommandLine === "string"
      ? input.CommandLine
      : typeof input?.command === "string"
        ? input.command
        : typeof p.command === "string"
          ? p.command
          : "";
  const firstLocation = Array.isArray(p.locations)
    ? (p.locations.find((l) => l && typeof l.path === "string") as { path: string } | undefined)?.path
    : undefined;
  const filePath =
    firstLocation ||
    (typeof input?.Path === "string"
      ? input.Path
      : typeof input?.path === "string"
        ? input.path
        : typeof input?.file_path === "string"
          ? input.file_path
          : "");

  // Prefer standard ACP ToolCallKind before any heuristic fallback.
  let category: "read" | "edit" | "command" | "search" | "other" = "other";
  const paths = editPaths(p);
  if (acpKind === "edit" || acpKind === "delete" || acpKind === "move") category = "edit";
  else if (acpKind === "execute") category = "command";
  else if (acpKind === "read") category = "read";
  else if (acpKind === "search") category = "search";
  else if (paths.length) category = "edit";
  else if (!acpKind || acpKind === "other") {
    if (cmd || /run_command|bash|shell|terminal|exec|command/.test(fallbackKindStr)) category = "command";
    else if (/edit|write|patch|create_file|replace|update_file/.test(fallbackKindStr)) category = "edit";
    else if (/read|view|open|cat/.test(fallbackKindStr)) category = "read";
    else if (/search|grep|find|glob|list/.test(fallbackKindStr)) category = "search";
  }

  let label = rawName;
  if (category === "command" && cmd) {
    label = cmd.replace(/\s+/g, " ").trim();
  } else if (category === "read" && filePath) {
    label = `讀取 ${shortenPath(filePath)}`;
  } else if (category === "edit" && filePath) {
    label = shortenPath(filePath);
  } else if (typeof input?.skill === "string" && input.skill.trim() && !rawName.toLowerCase().includes(input.skill.trim().toLowerCase())) {
    label = `${rawName}: ${input.skill.trim()}`;
  }

  const acpContent = Array.isArray(p.content) && p.content.length ? p.content : null;
  const rawOutput = p.terminalOutput || (acpContent ?? p.rawOutput ?? p.result ?? p.output);
  const hasInput = input && Object.keys(input).length > 0;
  const hasDetails = Boolean(cmd || rawOutput != null || hasInput);
  let outputText = "";
  if (details && rawOutput != null) {
    if (typeof rawOutput === "string") outputText = unwrapConsoleFence(rawOutput);
    else if (rawOutput === acpContent || Array.isArray(rawOutput)) {
      outputText = formatToolCallContent(rawOutput) || JSON.stringify(rawOutput, null, 2);
    } else outputText = JSON.stringify(rawOutput, null, 2);
  }
  const inputText = details && !cmd && hasInput ? JSON.stringify(input, null, 2) : "";

  return { category, paths, label, cmd, outputText, inputText, hasDetails, failed: p.status === "failed" };
}

function summarizeWorkGroup(events: ThreadEvent[]): string {
  const editedFiles = new Set<string>();
  let commandCount = 0;
  let otherCount = 0;
  let asked = false;
  for (const e of events) {
    if (e.kind === "thinking_delta" || e.kind === "plan") continue;
    if (e.kind === "form_request") { asked = true; continue; }
    const meta = extractToolMeta(e.payload);
    if (meta.category === "edit") for (const path of meta.paths.length ? meta.paths : [meta.label]) editedFiles.add(path);
    else if (meta.category === "command") commandCount += 1;
    else otherCount += 1;
  }
  const parts: string[] = [];
  if (asked) parts.push("已詢問問題");
  if (editedFiles.size > 0) parts.push(`變更 ${editedFiles.size} 個檔案`);
  if (commandCount > 0) parts.push(`執行 ${commandCount} 個指令`);
  if (otherCount > 0) parts.push(`${parts.length ? "並完成" : "完成"} ${otherCount} 項操作`);
  if (!parts.length) return events.some(e => e.kind === "plan") ? "工作計畫" : "思考與分析";
  return parts.join("、");
}

function WorkStepRow({ event: e, live }: { event: ThreadEvent; live?: boolean }) {
  const [open, setOpen] = useState(false);

  if (e.kind === "form_request") return <div className="work-row"><Check className="work-icon" />已詢問問題</div>;
  if (e.kind === "plan") {
    const entries = Array.isArray(e.payload.entries) ? e.payload.entries.filter(item => typeof item?.content === "string") : [];
    return (
      <ol aria-label="工作計畫" className="work-plan">
        {entries.map(({ content, status }, index) => (
          <li key={index} data-status={status}>
            {status === "completed" ? <Check aria-label="已完成" /> :
              status === "in_progress" ? <CircleDot aria-label="進行中" /> : <span aria-label="待處理" />}
            {content}
          </li>
        ))}
      </ol>
    );
  }

  if (e.kind === "thinking_delta") {
    const fullText = String(e.payload.text ?? e.payload.content ?? "").trim();
    if (!fullText) return null;
    const firstLine = fullText.split(/\r?\n/).map(cleanSingleLine).find(Boolean) ?? "思考中";
    return (
      <div className="work-step">
        <button type="button" className="work-row" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          <Brain className="work-icon" />
          <span className="truncate">{firstLine}</span>
          <span className="work-row-right" data-open={open || undefined}>
            <ChevronRight className="work-chevron" data-open={open || undefined} />
          </span>
        </button>
        <Disclosure open={open}>
          <StreamMarkdown className="work-thought-box" text={fullText} streaming={live} autoScroll={live} streamId={e.id} skipReveal />
        </Disclosure>
      </div>
    );
  }

  const meta = extractToolMeta(e.payload, open);
  if (meta.paths.length) return (
    <div className="work-step">
      {meta.paths.map((path) => (
        <div key={path} className="work-row" title={path}>
          <SquarePen className="work-icon" />
          <span className="truncate">{path}</span>
          {meta.failed && <AlertCircle className="work-icon minus" />}
        </div>
      ))}
    </div>
  );
  const Icon =
    meta.category === "read"
      ? Eye
      : meta.category === "edit"
        ? SquarePen
        : meta.category === "command"
          ? Terminal
          : meta.category === "search"
            ? Search
            : Wrench;

  const { hasDetails } = meta;
  const toolActive = e.payload.status !== "completed" && e.payload.status !== "failed";

  return (
    <div className="work-step">
      <button
        type="button"
        className="work-row"
        aria-expanded={open}
        onClick={() => hasDetails && setOpen((v) => !v)}
      >
        <Icon className="work-icon" />
        <span className="truncate">{meta.label}</span>
        {meta.failed && <AlertCircle className="work-icon minus" />}
        {hasDetails && (
          <span className="work-row-right" data-open={open || undefined}>
            <ChevronRight className="work-chevron" data-open={open || undefined} />
          </span>
        )}
      </button>
      {hasDetails && (
        <Disclosure open={open}>
          <div className="work-output">
            {meta.cmd && (
              <div className="work-cmd-head">
                <span>$</span>
                <code>{meta.cmd}</code>
              </div>
            )}
            <AutoScrollPre
              active={toolActive}
              text={
                meta.outputText ||
                meta.inputText ||
                (e.payload.status === "completed" ? "（無輸出）" : String(e.payload.status ?? "執行中…"))
              }
            />
          </div>
        </Disclosure>
      )}
    </div>
  );
}

function WorkBatch({ events, liveId }: { events: ThreadEvent[]; liveId?: string }) {
  const [open, setOpen] = useState(false);
  const summary = useMemo(() => summarizeWorkGroup(events), [events]);
  const tool = events.find((event) => event.kind !== "thinking_delta");
  const Icon = tool?.kind === "plan" ? ListChecks : tool ? (extractToolMeta(tool.payload).category === "command" ? Terminal : Hammer) : Brain;
  return (
    <div>
      <button type="button" className="work-row work-summary" aria-expanded={open}
        onClick={() => setOpen((value) => !value)}>
        <Icon className="work-icon" />
        <span className="truncate">{summary}</span>
      </button>
      <Disclosure open={open}>
        <div className="work-steps">
          {events.map((event) => <WorkStepRow key={event.id} event={event} live={event.id === liveId} />)}
        </div>
      </Disclosure>
    </div>
  );
}

function WorkGroup({ active, children }: {
  active: boolean;
  children: React.ReactNode;
}) {
  const [expanded, setExpanded] = useState(active);
  useEffect(() => setExpanded(active), [active]);

  return (
    <div className="work-group" data-expanded={expanded || undefined}>
      <button
        type="button"
        className="work-toggle"
        aria-expanded={expanded}
        onClick={() => setExpanded((v) => !v)}
      >
        {active && <span style={{ color: "var(--accent)" }}><Md3eLoader size={13} /></span>}
        <span key={String(active)} className="work-label truncate">{active ? "處理中" : "已處理"}</span>
        <ChevronRight className="work-chevron" data-open={expanded || undefined} />
      </button>
      <Disclosure open={expanded}>
        <div className="work-body">{children}</div>
      </Disclosure>
    </div>
  );
}
function cleanSingleLine(raw: string): string {
  return raw
    .replace(/```[\s\S]*?```/g, " [程式碼] ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/!\[([^\]]*)\]\([^)]+\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/[*_~>]+/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function SubagentRow({
  event,
  latestOutcome,
  inWorkGroup = false,
}: {
  event: ThreadEvent;
  latestOutcome?: ThreadEvent;
  inWorkGroup?: boolean;
}) {
  const { threads } = useAppStore();
  const p = event.payload;
  const childId = String(p.childThreadId ?? "");
  const child = threads.find((t) => t.id === childId);
  const effective = event.kind === "subagent_spawned" && latestOutcome ? latestOutcome : event;
  const ep = effective.payload;

  const isSpawnLive = event.kind === "subagent_spawned" && !latestOutcome;
  const outcome =
    event.kind === "subagent_completed"
      ? String(p.outcome ?? "completed")
      : latestOutcome
        ? String(latestOutcome.payload.outcome ?? "completed")
        : child?.status === "error"
          ? "error"
          : child?.status === "stopped"
            ? "stopped"
            : child?.status === "needs_approval"
              ? "needs_approval"
              : child?.status === "running" || child?.status === "waiting_subagent"
                ? "running"
                : isSpawnLive
                  ? "running"
                  : "completed";

  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (outcome !== "running") return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [outcome]);

  const driver = (child?.providerDriver ?? ep.providerDriver ?? p.providerDriver) as
    | "claude"
    | "codex"
    | "antigravity"
    | undefined;
  const badge = String(child?.providerBadge ?? ep.providerBadge ?? p.providerBadge ?? "");
  const title = String(child?.title ?? ep.title ?? p.title ?? "子代理");

  const rawSummary = cleanSingleLine(String(ep.summary ?? ""));
  const summary =
    outcome === "running"
      ? "執行中…"
      : outcome === "needs_approval"
        ? `等待核准${rawSummary ? ` · ${rawSummary}` : ""}`
        : outcome === "error"
          ? `執行失敗${rawSummary ? ` · ${rawSummary}` : ""}`
          : outcome === "stopped"
            ? `已異常停止${rawSummary ? ` · ${rawSummary}` : ""}`
            : rawSummary || "已完成";

  const durationMs =
    typeof ep.durationMs === "number"
      ? ep.durationMs
      : outcome === "running"
        ? Math.max(0, now - Date.parse(event.createdAt))
        : latestOutcome
          ? Math.max(0, Date.parse(latestOutcome.createdAt) - Date.parse(event.createdAt))
          : undefined;

  const tone =
    outcome === "error"
      ? "error"
      : outcome === "needs_approval" || outcome === "stopped"
        ? "warning"
        : outcome === "running"
          ? "accent"
          : "default";

  return (
    <button
      type="button"
      className={`subagent-row ${inWorkGroup ? "" : "subagent-row-standalone"}`}
      data-tone={tone}
      onClick={() => (child ? appActions.openSubagentTab(child) : appActions.openSurface("subagents"))}
    >
      {driver ? <ProviderBadgeIcon driver={driver} badge={badge} size={15} /> : <Bot size={15} />}
      <strong className="subagent-row-title">{title}</strong>
      <span className="subagent-row-summary truncate">{summary}</span>
      <span className="subagent-row-meta">
        {durationMs != null && <time>{formatElapsed(durationMs)}</time>}
        {outcome === "running" ? (
          <Md3eLoader size={12} />
        ) : outcome === "error" ? (
          <AlertCircle size={13} />
        ) : outcome === "needs_approval" ? (
          <ShieldQuestion size={13} />
        ) : outcome === "stopped" ? (
          <CircleStop size={13} />
        ) : (
          <CircleDot size={13} />
        )}
      </span>
    </button>
  );
}

function TurnAlert({ title, detail, limit }: { title: string; detail: string; limit: boolean }) {
  const [open, setOpen] = useState(false);
  const Icon = limit ? Gauge : AlertCircle;
  return (
    <div className="turn-alert" data-tone={limit ? "limit" : "error"}>
      <button type="button" aria-expanded={open} onClick={() => setOpen(value => !value)}>
        <span><Icon size={18} /></span>
        {title}
        <ChevronDown size={17} />
      </button>
      <Disclosure open={open}>
        <p>{detail}</p>
      </Disclosure>
    </div>
  );
}

const UserImageAttachment: React.FC<{
  threadId: string;
  eventId: string;
  path: string;
  name: string;
  onZoomImage: (src: string, alt: string) => void;
}> = ({ threadId, eventId, path, name, onZoomImage }) => {
  const file = useMemo(() => ({ threadId, eventId, path }), [threadId, eventId, path]);
  const { url, error } = useFileBlob(file, 64 * 1024 * 1024, true);
  if (url) {
    return (
      <img
        loading="lazy"
        decoding="async"
        src={url}
        alt={name}
        className="cursor-zoom-in"
        onClick={() => onZoomImage(url, name || path)}
      />
    );
  }
  if (error) {
    return (
      <button type="button" className="message-file" data-file={path}>
        {name}
      </button>
    );
  }
  return (
    <button type="button" className="message-file" data-file={path}>
      {name}
    </button>
  );
};

const Message = React.memo(function Message({
  event: e,
  final,
  onZoomImage,
  secretStatus,
  latestSubagentOutcome,
  inWorkGroup,
  streaming,
  skipReveal,
}: {
  event: ThreadEvent;
  final?: boolean;
  streaming?: boolean;
  skipReveal?: boolean;
  onZoomImage: (src: string, alt: string) => void;
  secretStatus?: string;
  latestSubagentOutcome?: ThreadEvent;
  inWorkGroup?: boolean;
}) {
  const p = e.payload,
    text = String(p.content ?? p.text ?? p.message ?? "");
  switch (e.kind) {
    case "assistant_delta":
    case "assistant_message":
      return (
        <MarkdownMessage
          event={e}
          text={text}
          createdAt={e.createdAt}
          final={final}
          showActions={e.kind === "assistant_message"}
          streaming={streaming}
          showDot={!inWorkGroup}
          skipReveal={skipReveal}
          onZoomImage={onZoomImage}
        />
      );
    case "user_message":
      if (p.source === "subagent") return null;
      return (
        <div data-event-file={e.id} data-user-message-bubble="" id={e.id} className="bubble"
          data-waiting={p.pending || p.cancelled ? "" : undefined}
          title={p.pending ? "等待 Agent 處理" : p.cancelled ? "已取消" : undefined}>
          {Array.isArray(p.attachments) &&
            p.attachments.map((a, i) =>
              a.mimeType?.startsWith("image/") && a.dataUrl ? (
                <img
                  key={i}
                  loading="lazy"
                  decoding="async"
                  src={a.dataUrl}
                  alt={a.name}
                  className="cursor-zoom-in"
                  onClick={() => onZoomImage(a.dataUrl, a.name || "")}
                />
              ) : a.mimeType?.startsWith("image/") && a.path ? (
                <UserImageAttachment
                  key={i}
                  threadId={e.threadId}
                  eventId={e.id}
                  path={a.path}
                  name={a.name || "image.png"}
                  onZoomImage={onZoomImage}
                />
              ) : (
                a.path ? <button type="button" className="message-file" data-file={a.path} key={i}>{a.name}</button>
                  : <span key={i}>{a.name}</span>
              ),
            )}
          <div
            onClick={(ev) => {
              const target = ev.target as HTMLElement;
              const id = target.closest<HTMLElement>("[data-thread-ref]")?.dataset.threadRef;
              if (id) appActions.selectThread(id);
            }}
            dangerouslySetInnerHTML={{ __html: renderTextWithThreadRefs(text) }}
          />
          {Boolean(p.cancelled) && <div className="bubble-pending-bar">已取消，未送出</div>}
          {Boolean(p.pending) && (
            <div className="bubble-pending-bar">
              <span>排隊中</span>
              <button
                type="button"
                className="bubble-withdraw-btn"
                onClick={() => void appActions.withdrawQueuedMessage(e.threadId, e.id)}
              >
                撤回編輯
              </button>
            </div>
          )}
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
          resolvedStatus={secretStatus ?? (p.interrupted ? "cancelled" : undefined)}
        />
      );
    case "context_compacted": {
      const before = p.beforeTokens ?? p.before;
      const after = p.afterTokens ?? p.after;
      return (
        <div className="turn-notice">
          <Minimize2 size={14} />
          已壓縮上下文 {before != null && after != null && String(before) + " → " + String(after)}
        </div>
      );
    }
    case "error":
    case "system_notice": {
      if (p.resumeAt && e.kind === "system_notice") {
        return <div className="turn-notice"><RefreshCw size={14} />{text}</div>;
      }
      const turnLimit = p.reason === "max_tokens" || p.reason === "max_turn_requests";
      const refusal = p.reason === "refusal";
      const rateLimit = p.reason === "rate_limit" || p.reason === "limit_reached";
      const limit = turnLimit || rateLimit;
      if (limit || refusal || e.kind === "error") {
        const title = turnLimit
          ? "本回合已達上限"
          : rateLimit
            ? "已達使用上限"
            : refusal
              ? "模型拒絕回應"
              : "執行失敗";
        const detail = turnLimit
          ? (p.reason === "max_tokens" ? "輸出長度已達上限" : "本回合請求次數已達上限")
          : text;
        return <TurnAlert title={title} detail={detail} limit={limit} />;
      }
      const Icon = text.includes("已結案") ? Archive : text.includes("重新開啟") ? ArchiveRestore : Info;
      return <div className="turn-notice"><Icon size={14} />{text}</div>;
    }
    case "status_change":
      return p.status === "stopped" ? <div className="turn-notice"><CircleStop size={14} />{String(p.reason || "已停止")}</div> : null;
    case "subagent_spawned":
      return (
        <SubagentRow
          event={e}
          latestOutcome={latestSubagentOutcome}
          inWorkGroup={inWorkGroup}
        />
      );
    case "subagent_completed":
      return <SubagentRow event={e} inWorkGroup={inWorkGroup} />;
    default:
      return null;
  }
});
/** Keeps the newest text in view, gliding over small growth instead of jumping a line at a time. */
function useFollowBottom(
  scroll: React.RefObject<HTMLDivElement | null>,
  follow: React.RefObject<boolean>,
  lastTop: React.RefObject<number>,
  threadId: string,
) {
  const frame = useRef(0);
  const instantUntil = useRef(0);
  React.useLayoutEffect(() => {
    instantUntil.current = performance.now() + 600;
    return () => {
      cancelAnimationFrame(frame.current);
      frame.current = 0;
    };
  }, [threadId]);
  const followBottom = React.useCallback(() => {
    const el = scroll.current;
    if (!el || !follow.current || frame.current) return;
    const gap = () => el.scrollHeight - el.clientHeight - el.scrollTop;
    const moveTo = (top: number) => {
      el.scrollTop = top;
      lastTop.current = el.scrollTop;
    };
    if (performance.now() < instantUntil.current || gap() > el.clientHeight ||
      matchMedia("(prefers-reduced-motion: reduce)").matches) {
      moveTo(el.scrollHeight);
      return;
    }
    let last = performance.now();
    const glide = (now: number) => {
      frame.current = 0;
      const left = gap();
      if (!follow.current || left < 1) return;
      const share = 1 - Math.exp(-Math.min(64, Math.max(0, now - last)) / 90);
      last = now;
      moveTo(el.scrollTop + Math.min(left, Math.max(1, left * share)));
      frame.current = requestAnimationFrame(glide);
    };
    if (gap() >= 1) frame.current = requestAnimationFrame(glide);
  }, []);
  const jumpToBottom = React.useCallback(() => {
    const el = scroll.current;
    if (!el) return;
    // Skip most of a long distance, then glide through the last stretch.
    el.scrollTop = Math.max(el.scrollTop, el.scrollHeight - el.clientHeight * 1.8);
    lastTop.current = el.scrollTop;
    followBottom();
  }, [followBottom]);
  return { followBottom, jumpToBottom };
}

export function TimelineView({
  threadId,
  compact,
  findOpen = false,
  initialFindQuery = "",
  findFocusNonce = 0,
  onCloseFind,
}: TimelineViewProps) {
  const { threads } = useAppStore();
  const thread = threads.find((x) => x.id === threadId);
  const isThreadRunning =
    thread?.status === "running" ||
    thread?.status === "waiting_subagent" ||
    thread?.status === "needs_approval";
  const { events: liveEvents, previewEvents, historyWindow, loading } = useThreadEvents(threadId);
  const events = liveEvents.length ? liveEvents : previewEvents ?? liveEvents;
  const anchor = useRef<{ threadId: string; id: string; top: number } | null>(null);
  const [fetching, setFetching] = useState(false);
  const scroll = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const lastTop = useRef(0);
  const loadedTurns = useMemo(() => compact ? [] : events.filter(e =>
    e.kind === "user_message" && e.payload.source !== "subagent"), [events, compact]);
  const turns = useMemo(() => historyWindow?.turns.length && !compact
    ? historyWindow.turns.concat(loadedTurns) : loadedTurns, [historyWindow, loadedTurns, compact]);
  const [active, setActive] = useState("");
  const [away, setAway] = useState(false);
  const { openZoom, openGallery, preview } = useImagePreview();
  const { followBottom: syncBottom, jumpToBottom } = useFollowBottom(scroll, follow, lastTop, threadId);
  const jumpButton = usePresence(away, 160);
  React.useLayoutEffect(() => {
    const el = scroll.current!;
    follow.current = true;
    setAway(false);
    const ro = new ResizeObserver(syncBottom);
    if (streamRef.current) ro.observe(streamRef.current);
    ro.observe(el);
    return () => ro.disconnect();
  }, [threadId, syncBottom]);
  React.useLayoutEffect(syncBottom, [threadId, events, syncBottom]);
  const newest = isThreadRunning ? events.findLast(e => !(e.kind === "user_message" && e.payload.pending)) : undefined;
  const liveId = newest?.kind === "assistant_delta" || newest?.kind === "thinking_delta" ? newest.id : undefined;
  // Opening a thread mid-reply shows what is already written. Only later text is revealed.
  const openedWith = useRef<{ ready: boolean; id?: string }>({ ready: false });
  if (!openedWith.current.ready) openedWith.current = { ready: !loading && events.length > 0, id: liveId };
  const older = React.useCallback(async (target?: ThreadEvent | "all") => {
    if (!historyWindow?.before || fetching) return;
    setFetching(true);
    const dest = target && target !== "all" ? target : undefined;
    await appActions.loadOlder(threadId, target === "all" ? 0 : dest?.seq, () => {
      // Measure after the fetch, since momentum scrolling can continue while waiting.
      const first = loadedTurns[0];
      const node = first && document.getElementById(first.id);
      if (dest || node) anchor.current = {threadId, id: dest?.id ?? first.id,
        top: dest ? (scroll.current?.getBoundingClientRect().top ?? 0) + 12 : node!.getBoundingClientRect().top};
    });
    setFetching(false);
  }, [threadId, historyWindow, fetching, loadedTurns]);
  React.useLayoutEffect(() => {
    const a = anchor.current, el = scroll.current;
    if (!a || !el) return;
    anchor.current = null;
    if (a.threadId !== threadId || follow.current) return;
    const node = document.getElementById(a.id);
    if (node) el.scrollTop += node.getBoundingClientRect().top - a.top;
    lastTop.current = el.scrollTop;
  }, [historyWindow, fetching, threadId]);
  useEffect(() => {
    if (findOpen && historyWindow?.before) void older("all");
  }, [findOpen, historyWindow]);
  const secretStatusById = useMemo(() => {
    const map = new Map<string, string>();
    for (const e of events) {
      if (e.kind === "secret_resolved" && e.payload.requestId) {
        map.set(String(e.payload.requestId), String(e.payload.status ?? "submitted"));
      }
    }
    return map;
  }, [events]);
  const latestSubagentOutcomeById = useMemo(() => {
    const map = new Map<string, ThreadEvent>();
    for (const e of events) {
      if (e.kind === "subagent_completed" && e.payload.childThreadId) {
        map.set(String(e.payload.childThreadId), e);
      }
    }
    return map;
  }, [events]);
  const renderMessage = (event: ThreadEvent, final = false, inWorkGroup = false) => (
    <Message
      final={final}
      key={streamIdOf(event)}
      event={event}
      streaming={event.id === liveId}
      skipReveal={streamIdOf(event) === openedWith.current.id}
      onZoomImage={(src, alt) => {
        const images = eventImages(event);
        const index = images.findIndex(image => image.src === src);
        if (index >= 0) appActions.openPreview(images[index], images, index);
        else appActions.openPreview({ threadId, path: alt || "image.png", src });
      }}
      secretStatus={secretStatusById.get(String(event.payload.requestId ?? event.id))}
      latestSubagentOutcome={latestSubagentOutcomeById.get(String(event.payload.childThreadId ?? ""))}
      inWorkGroup={inWorkGroup}
    />
  );
  const gallery = useMemo(() => turnImages(events), [events]);
  const files = useFileMenu(threadId, openGallery);
  const renderGallery = (id: string) => {
    const images = gallery.get(id);
    return images && <FileGallery key={"gallery-" + id} images={images} />;
  };
  const blocks = useMemo(() => timelineBlocks(events, isThreadRunning), [events, isThreadRunning]);

  const streamRef = useRef<HTMLDivElement>(null);
  const findInputRef = useRef<HTMLInputElement>(null);
  const [findQuery, setFindQuery] = useState(initialFindQuery);
  const [matchRanges, setMatchRanges] = useState<Range[]>([]);
  const [activeMatchIdx, setActiveMatchIdx] = useState(0);

  useEffect(() => {
    if (initialFindQuery) setFindQuery(initialFindQuery);
  }, [initialFindQuery, findFocusNonce]);

  useEffect(() => {
    if (!findOpen) return;
    requestAnimationFrame(() => {
      findInputRef.current?.focus();
      findInputRef.current?.select();
    });
  }, [findOpen, findFocusNonce]);

  useEffect(() => {
    if (!findOpen || !findQuery.trim() || !streamRef.current) {
      setMatchRanges([]);
      setActiveMatchIdx(0);
      return;
    }
    const needle = findQuery.trim().toLowerCase();
    const walker = document.createTreeWalker(streamRef.current, NodeFilter.SHOW_TEXT);
    const found: Range[] = [];
    let node: Node | null;
    while ((node = walker.nextNode())) {
      const text = node.nodeValue;
      if (!text) continue;
      const lower = text.toLowerCase();
      let pos = 0;
      while (pos < lower.length) {
        const idx = lower.indexOf(needle, pos);
        if (idx === -1) break;
        const r = document.createRange();
        r.setStart(node, idx);
        r.setEnd(node, idx + needle.length);
        found.push(r);
        pos = idx + needle.length;
      }
    }
    setMatchRanges(found);
    setActiveMatchIdx((prev) => (found.length === 0 ? 0 : Math.min(prev, found.length - 1)));
  }, [findOpen, findQuery, events.length]);

  useEffect(() => {
    if (!findOpen || !matchRanges.length || !globalThis.CSS?.highlights) return;
    // CSS highlights belong to the document. Only remove this timeline's ranges.
    const registry = CSS.highlights;
    const matches = registry.get("chat-find") ?? new Highlight();
    const active = registry.get("chat-find-active") ?? new Highlight();
    const range = matchRanges[activeMatchIdx] ?? matchRanges[0];
    for (const r of matchRanges) matches.add(r);
    active.add(range);
    registry.set("chat-find", matches);
    registry.set("chat-find-active", active);
    return () => {
      for (const r of matchRanges) matches.delete(r);
      active.delete(range);
    };
  }, [findOpen, matchRanges, activeMatchIdx]);

  useEffect(() => {
    if (!findOpen || !matchRanges.length) return;
    const activeRange = matchRanges[activeMatchIdx] ?? matchRanges[0];
    const scrollEl = scroll.current;
    if (scrollEl && activeRange) {
      const rect = activeRange.getBoundingClientRect();
      const sRect = scrollEl.getBoundingClientRect();
      if (rect.height > 0 || rect.width > 0) {
        follow.current = false;
        setAway(true);
        const targetTop = scrollEl.scrollTop + (rect.top - sRect.top) - sRect.height * 0.35;
        scrollEl.scrollTo({ top: Math.max(0, targetTop), behavior: "smooth" });
      }
    }
  }, [findOpen, matchRanges, activeMatchIdx]);

  const stepMatch = (delta: number) => {
    if (!matchRanges.length) return;
    setActiveMatchIdx((prev) => (prev + delta + matchRanges.length) % matchRanges.length);
  };

  return (
    <div className="history">
      {findOpen && (
        <div className="chat-find-bar" role="search" aria-label="在對話中搜尋">
          <Search className="h-3.5 w-3.5 shrink-0 opacity-65" />
          <input
            ref={findInputRef}
            type="text"
            value={findQuery}
            placeholder="在對話中搜尋…"
            onChange={(e) => {
              setFindQuery(e.target.value);
              setActiveMatchIdx(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                stepMatch(e.shiftKey ? -1 : 1);
              } else if (e.key === "Escape") {
                e.preventDefault();
                onCloseFind?.();
              }
            }}
          />
          <span className="chat-find-count">
            {matchRanges.length ? `${activeMatchIdx + 1} / ${matchRanges.length}` : "0 / 0"}
          </span>
          <button
            type="button"
            title="上一筆 (Shift+Enter)"
            disabled={!matchRanges.length}
            onClick={() => stepMatch(-1)}
          >
            <ChevronUp className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            title="下一筆 (Enter)"
            disabled={!matchRanges.length}
            onClick={() => stepMatch(1)}
          >
            <ChevronDown className="h-3.5 w-3.5" />
          </button>
          <button type="button" title="關閉 (Esc)" onClick={onCloseFind}>
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}
      <div
        className="scroll"
        ref={scroll}
        onScroll={(ev) => {
          const el = ev.currentTarget;
          // A queued scroll event can arrive after the next chunk has grown the
          // stream. Only an upward move should detach a pinned viewport.
          if (el.scrollHeight - el.scrollTop - el.clientHeight <= 2) follow.current = true;
          else if (el.scrollTop < lastTop.current) follow.current = false;
          if (el.scrollTop < 240 && el.scrollTop < lastTop.current && !follow.current) void older();
          lastTop.current = el.scrollTop;
          setAway(!follow.current);
          if (loadedTurns.length < 2) return;
          // User bubbles are rendered in chronological order. Find the last
          // one above the marker without measuring every turn on each scroll.
          let lo = 0, hi = loadedTurns.length;
          const marker = innerHeight * 0.55;
          while (lo < hi) {
            const mid = (lo + hi) >>> 1;
            const top = document.getElementById(loadedTurns[mid].id)?.getBoundingClientRect().top ?? Infinity;
            if (top < marker) lo = mid + 1;
            else hi = mid;
          }
          setActive(loadedTurns[Math.max(0, lo - 1)].id);
        }}
      >
        {files.menu}
        <div className="stream" ref={streamRef} {...files.handlers}>
          {!!historyWindow?.before && (
            <button className="block mx-auto py-2 text-xs opacity-70" disabled={fetching}
              onClick={() => { follow.current = false; void older(); }}>
              {fetching ? "載入中…" : "載入更早的對話"}
            </button>
          )}
          {loading && !events.length && (
            <div className="py-12 text-center">
              <Md3eLoader size={22} contained label="載入對話中…" />
            </div>
          )}
          {blocks.map((block) => {
            if (block.type === "event") return <React.Fragment key={streamIdOf(block.event)}>
              {renderGallery(block.event.id)}
              {renderMessage(block.event, block.final, false)}
            </React.Fragment>;
            const items = block.items
              .filter(
                (item) =>
                  block.timing ||
                  item.type !== "event" ||
                  item.event.kind !== "subagent_spawned" ||
                  !latestSubagentOutcomeById.has(String(item.event.payload.childThreadId ?? "")),
              )
              .map((item) => item.type === "batch"
                ? <WorkBatch key={item.events[0].id} events={item.events} liveId={liveId} />
                : renderMessage(item.event, false, true));
            return block.timing
              ? <WorkGroup key={block.id} active={Boolean(block.active)}>{items}</WorkGroup>
              : <React.Fragment key={block.id}>{items}</React.Fragment>;
          })}
          {renderGallery("")}
          {thread?.status === "running" && newest?.kind === "user_message" && (
            <div className="stream-waiting" role="status" aria-label="等待回覆"><span className="stream-dot" /></div>
          )}
        </div>
      </div>
      {jumpButton.mounted && <button type="button" className="jump-latest" data-state={jumpButton.exiting ? "exiting" : "open"} title="回到最新訊息" aria-label="回到最新訊息"
        onClick={() => {
          follow.current = true;
          setAway(false);
          jumpToBottom();
        }}><ArrowDown size={17} /></button>}
      {!compact && turns.length > 1 && (
        <TurnsScrubber
          turns={turns}
          activeId={active || turns.at(-1)?.id || ""}
          scrollRef={scroll}
          onDetachFollow={() => {
            follow.current = false;
            setAway(true);
          }}
          onLoadTurn={turn => void older(turn)}
          onSelectActive={setActive}
        />
      )}
      {preview}
    </div>
  );
}

function TurnsScrubber({
  turns,
  activeId,
  scrollRef,
  onDetachFollow,
  onSelectActive,
  onLoadTurn,
}: {
  turns: ThreadEvent[];
  activeId: string;
  scrollRef: React.RefObject<HTMLDivElement | null>;
  onDetachFollow: () => void;
  onSelectActive: (id: string) => void;
  onLoadTurn: (turn: ThreadEvent) => void;
}) {
  const navRef = useRef<HTMLElement>(null);
  const [scrub, setScrub] = useState<{ idx: number; floatIdx: number; y: number } | null>(null);
  const dragRef = useRef<{
    pointerId: number;
    startY: number;
    moved: boolean;
    stops: number[];
    targetTop: number;
    rafId: number | null;
  } | null>(null);

  const stopRaf = React.useCallback(() => {
    const d = dragRef.current;
    if (d?.rafId != null) {
      cancelAnimationFrame(d.rafId);
      d.rafId = null;
    }
  }, []);

  React.useEffect(() => stopRaf, [stopRaf]);

  const computeStops = () => {
    const sc = scrollRef.current;
    if (!sc) return turns.map(() => 0);
    const scRect = sc.getBoundingClientRect();
    const maxTop = Math.max(0, sc.scrollHeight - sc.clientHeight);
    return turns.map((t) => {
      const el = document.getElementById(t.id);
      if (!el) return 0;
      const top = el.getBoundingClientRect().top - scRect.top + sc.scrollTop - 12;
      return Math.max(0, Math.min(maxTop, top));
    });
  };

  const pumpSmoothScroll = () => {
    const d = dragRef.current;
    const sc = scrollRef.current;
    if (!d || !sc) return;
    const diff = d.targetTop - sc.scrollTop;
    if (Math.abs(diff) <= 0.6) {
      sc.scrollTop = d.targetTop;
      d.rafId = null;
      return;
    }
    sc.scrollTop += diff * 0.3;
    d.rafId = requestAnimationFrame(pumpSmoothScroll);
  };

  const positionToTurn = (clientY: number) => {
    const nav = navRef.current;
    if (!nav || turns.length < 2) return { floatIdx: 0, clampedY: 0 };
    const rect = nav.getBoundingClientRect();
    const pad = 4;
    const span = Math.max(1, rect.height - pad * 2);
    const ratio = Math.max(0, Math.min(1, (clientY - (rect.top + pad)) / span));
    return {
      floatIdx: ratio * (turns.length - 1),
      clampedY: Math.max(0, Math.min(rect.height, clientY - rect.top)),
    };
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLElement>) => {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const stops = computeStops();
    dragRef.current = {
      pointerId: e.pointerId,
      startY: e.clientY,
      moved: false,
      stops,
      targetTop: scrollRef.current?.scrollTop ?? 0,
      rafId: null,
    };
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    if (!d.moved && Math.abs(e.clientY - d.startY) < 3) return;
    d.moved = true;
    onDetachFollow();
    const { floatIdx, clampedY } = positionToTurn(e.clientY);
    const lo = Math.floor(floatIdx);
    const hi = Math.min(d.stops.length - 1, Math.ceil(floatIdx));
    const frac = floatIdx - lo;
    d.targetTop = d.stops[lo] + (d.stops[hi] - d.stops[lo]) * frac;
    const nearestIdx = Math.round(floatIdx);
    setScrub({ idx: nearestIdx, floatIdx, y: clampedY });
    const nearest = turns[nearestIdx];
    if (nearest) onSelectActive(nearest.id);
    if (nearest && !document.getElementById(nearest.id)) { stopRaf(); return; }
    if (d.rafId == null) {
      d.rafId = requestAnimationFrame(pumpSmoothScroll);
    }
  };

  const finishDrag = (e: React.PointerEvent<HTMLElement>) => {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    stopRaf();

    const stops = d.stops;
    dragRef.current = null;
    setScrub(null);
    if (e.type === "pointerup") {
      const { floatIdx } = positionToTurn(e.clientY);
      const idx = Math.round(floatIdx);
      const target = turns[idx];
      const sc = scrollRef.current;
      if (target && sc) {
        onDetachFollow();
        onSelectActive(target.id);
        if (!document.getElementById(target.id)) onLoadTurn(target);
        else sc.scrollTo({ top: stops[idx] ?? 0, behavior: "smooth" });
      }
    }
  };

  const activeTurn = scrub ? turns[scrub.idx] : null;
  const previewText = activeTurn
    ? String(activeTurn.payload.content ?? "").replace(/\s+/g, " ").trim().slice(0, 44)
    : "";
  const itemHeight = turns.length > 36 ? Math.max(4, Math.floor(288 / turns.length)) : turns.length <= 12 ? 11 : 8;
  const sigma = turns.length <= 8 ? 1.45 : turns.length <= 20 ? 2.0 : 2.5;
  const cutoff = sigma * 3.2;

  return (
    <nav
      ref={navRef}
      className="turns"
      style={{ "--turn-count": turns.length, "--turn-height": itemHeight + "px" } as React.CSSProperties}
      data-scrubbing={scrub ? "true" : undefined}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finishDrag}
      onPointerCancel={finishDrag}
      onLostPointerCapture={finishDrag}
    >
      {turns.map((e, idx) => {
        const dist = scrub ? Math.abs(idx - scrub.floatIdx) : Infinity;
        const weight = dist < cutoff ? Math.exp(-(dist * dist) / (2 * sigma * sigma)) : 0;
        const isCurrent = scrub ? idx === scrub.idx : activeId === e.id;
        return (
          <button
            key={e.id}
            type="button"
            aria-current={isCurrent}
            style={weight > 0.005 ? ({ "--w": weight.toFixed(4) } as React.CSSProperties) : undefined}
            title={String(e.payload.content)}
            tabIndex={-1}
          />
        );
      })}
      {scrub && activeTurn && (
        <div className="turns-preview" style={{ top: `${scrub.y}px` }}>
          <span className="turns-preview-idx">
            {scrub.idx + 1}/{turns.length}
          </span>
          {previewText && <span className="turns-preview-text">{previewText}</span>}
        </div>
      )}
    </nav>
  );
}
