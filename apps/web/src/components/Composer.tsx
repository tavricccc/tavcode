import { useImagePreview } from "./useImagePreview";
import type { RuntimeMode, ThinkingLevel } from "@tavcode/shared";
import { ArrowUp, Clock3, Paperclip, Square, X } from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";
import { slashCommands, type SlashCommand } from "../lib/slashCommands";
import { appActions, useAppStore } from "../store/useAppStore";
import { ModelPicker } from "./ModelPicker";
import { QuoteSelection } from "./QuoteSelection";
import { ProviderBadgeIcon } from "./ProviderIcons";

export interface ComposerAttachment {
  name: string;
  mimeType: string;
  dataUrl: string;
}

const draftAttachmentsCache = new Map<string, ComposerAttachment[]>();
const draftAttachmentsKey = (draftId: string) => "draft:attachments:" + draftId;

function loadDraftAttachments(draftId: string): ComposerAttachment[] {
  const cached = draftAttachmentsCache.get(draftId);
  if (cached) return cached;
  try {
    const raw = sessionStorage.getItem(draftAttachmentsKey(draftId));
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      draftAttachmentsCache.set(draftId, parsed);
      return parsed;
    }
  } catch {
    // ignore storage errors
  }
  return [];
}

function saveDraftAttachments(draftId: string, list: ComposerAttachment[]) {
  if (list.length > 0) {
    draftAttachmentsCache.set(draftId, list);
    try {
      sessionStorage.setItem(draftAttachmentsKey(draftId), JSON.stringify(list));
    } catch {
      // Large images may exceed sessionStorage quota; in-memory cache still preserves them across thread switches.
    }
  } else {
    draftAttachmentsCache.delete(draftId);
    try {
      sessionStorage.removeItem(draftAttachmentsKey(draftId));
    } catch {
      // ignore
    }
  }
}

interface ComposerProps {
  draftId?: string;
  environmentId?: string;
  placeholder?: string;
  isRunning?: boolean;
  onStop?: () => void;
  onSubmit: (payload: {
    content: string;
    attachments: ComposerAttachment[];
    mode: "queue" | "steer";
  }) => Promise<boolean | void> | void;
  autoResumeActive?: boolean;
  onQueueAutoResume?: (payload: {
    content: string;
    attachments: ComposerAttachment[];
    resumeAt?: string;
    reason?: "limit_reached" | "quota_exhausted" | "manual";
  }) => Promise<boolean | void> | void;
  providerInstanceId: string;
  model: string;
  thinkingLevel: ThinkingLevel;
  runtimeMode: RuntimeMode;
  onModelChange: (patch: {
    providerInstanceId?: string;
    model?: string;
    thinkingLevel?: ThinkingLevel;
    runtimeMode?: RuntimeMode;
  }) => void;
  compact?: boolean;
  hideModelPicker?: boolean;
  disabled?: boolean;
}

export const Composer: React.FC<ComposerProps> = ({
  draftId = "new",
  environmentId,
  placeholder = "輸入訊息，/ 開啟指令，@ 引用對話",
  isRunning = false,
  onStop,
  onSubmit,
  autoResumeActive = false,
  onQueueAutoResume,
  providerInstanceId,
  model,
  thinkingLevel,
  runtimeMode,
  onModelChange,
  compact = false,
  hideModelPicker = false,
  disabled = false,
}) => {
  const { threads, eventsByThread, newThreadCwd, draftEnvironment, localEnvironment, usage } = useAppStore();
  const targetEnvId = environmentId || draftEnvironment || localEnvironment?.id;
  const quotaState = useMemo(() => {
    const snap = usage.find(
      (u) =>
        u.providerInstanceId === providerInstanceId &&
        (!targetEnvId || u.environmentId === targetEnvId),
    );
    if (!snap || !snap.windows.length) return { exhausted: false, resetAt: undefined as string | undefined };
    const nowMs = Date.now();
    const exhaustedWin = snap.windows
      .filter((w) => w.usedPercent >= 99.5 && w.resetsAt && Date.parse(w.resetsAt) > nowMs)
      .sort((a, b) => Date.parse(b.resetsAt!) - Date.parse(a.resetsAt!))[0];
    if (exhaustedWin) {
      return { exhausted: true, resetAt: exhaustedWin.resetsAt ?? undefined };
    }
    const soonestWin = snap.windows
      .filter((w) => w.resetsAt && Date.parse(w.resetsAt) > nowMs)
      .sort((a, b) => Date.parse(a.resetsAt!) - Date.parse(b.resetsAt!))[0];
    return { exhausted: false, resetAt: soonestWin?.resetsAt ?? undefined };
  }, [usage, providerInstanceId, targetEnvId]);

  const [manualWaitReset, setManualWaitReset] = useState(false);
  const [overrideExhausted, setOverrideExhausted] = useState(false);
  useEffect(() => {
    setOverrideExhausted(false);
  }, [providerInstanceId, targetEnvId, draftId]);

  const waitResetActive =
    Boolean(onQueueAutoResume) &&
    (autoResumeActive || manualWaitReset || (quotaState.exhausted && !overrideExhausted));
  const draftKey = "draft:" + draftId;
  const [text, setText] = useState(() => localStorage.getItem(draftKey) || "");
  useEffect(() => {
    if (text) localStorage.setItem(draftKey, text);
    else localStorage.removeItem(draftKey);
  }, [text, draftKey]);
  const { openZoom, preview } = useImagePreview();
  const [attachments, setAttachments] = useState<ComposerAttachment[]>(() => loadDraftAttachments(draftId));
  useEffect(() => {
    saveDraftAttachments(draftId, attachments);
  }, [attachments, draftId]);
  const [sendMode, setSendMode] = useState<"queue" | "steer">("steer");
  const [sending, setSending] = useState(false);

  // @ thread autocomplete state
  const [mentionRange, setMentionRange] = useState<{ start: number; end: number; query: string } | null>(
    null,
  );
  const [mentionIdx, setMentionIdx] = useState(0);

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const mentionMatches = useMemo(() => {
    if (!mentionRange) return [];
    const q = mentionRange.query.toLowerCase();
    return threads
      .filter((t) => {
        if (!q) return true;
        return `${t.id} ${t.title} ${t.projectName ?? ""} ${t.branch ?? ""}`.toLowerCase().includes(q);
      })
      .slice(0, 8);
  }, [mentionRange, threads]);

  useEffect(() => {
    setMentionIdx(0);
  }, [mentionRange?.query]);

  // Auto-grow textarea height
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, compact ? 140 : 220)}px`;
  }, [text, compact]);

  const detectMention = (value: string, cursor: number) => {
    const before = value.slice(0, cursor);
    const match = before.match(/(?:^|\s)@([a-zA-Z0-9_-]*)$/);
    if (match) {
      const q = match[1];
      const start = cursor - q.length - 1;
      setMentionRange({ start, end: cursor, query: q });
    } else {
      setMentionRange(null);
    }
  };

  const insertMention = (threadId: string) => {
    if (!mentionRange) return;
    const before = text.slice(0, mentionRange.start);
    const after = text.slice(mentionRange.end);
    const inserted = `${before}@${threadId} ${after}`;
    setText(inserted);
    setMentionRange(null);
    window.requestAnimationFrame(() => {
      const el = textareaRef.current;
      if (el) {
        const pos = before.length + threadId.length + 2;
        el.focus();
        el.setSelectionRange(pos, pos);
      }
    });
  };

  const readFiles = async (fileList: FileList | File[]) => {
    const next: ComposerAttachment[] = [];
    for (const file of Array.from(fileList)) {
      const dataUrl = await new Promise<string>((resolve) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result ?? ""));
        reader.onerror = () => resolve("");
        reader.readAsDataURL(file);
      });
      if (dataUrl) {
        next.push({ name: file.name, mimeType: file.type || "application/octet-stream", dataUrl });
      }
    }
    if (next.length > 0) setAttachments((prev) => [...prev, ...next]);
  };

  const [commandIndex, setCommandIndex] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  // A draft has no ACP session yet. Reuse only a matching project's announcements.
  const source = draftId === "new" ? threads.find(t =>
    t.cwd === newThreadCwd && t.environmentId === (draftEnvironment || localEnvironment?.id) &&
    t.providerInstanceId === providerInstanceId && !t.worktreePath &&
    eventsByThread[t.id]?.some(e => e.kind === "status_change" && e.payload.status === "commands")
  )?.id : draftId;
  const history = source ? eventsByThread[source] : undefined;
  const commands = useMemo(() => slashCommands(history ?? [], providerInstanceId, draftId !== "new"),
    [history, providerInstanceId, draftId]);
  const query = !dismissed && /^\/[^\s/]*$/.test(text) ? text.slice(1).toLowerCase() : null;
  const matches = query === null ? [] : commands.filter(c =>
    c.name.toLowerCase().startsWith(query) || c.description.toLowerCase().includes(query));
  const selected = Math.min(commandIndex, matches.length - 1);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    menu.current?.children[selected]?.scrollIntoView({ block: "nearest" });
  }, [selected, query]);

  const chooseCommand = (command: SlashCommand) => {
    if (command.action) {
      setText("");
      localStorage.removeItem(draftKey);
      if (command.action === "attach") fileInputRef.current?.click();
      else if (command.action === "new") appActions.startNewThread();
      else appActions.openSurface(command.action);
    } else {
      setText("/" + command.name + " ");
    }
    textareaRef.current?.focus();
  };

  const handleSubmit = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const content = text.trim();
    if ((!content && attachments.length === 0) || sending || disabled) return;
    const local = commands.find(c => c.action && content === "/" + c.name);
    if (local) return chooseCommand(local);
    setSending(true);
    try {
      const result = waitResetActive && onQueueAutoResume
        ? await onQueueAutoResume({
            content,
            attachments,
            resumeAt: quotaState.resetAt,
            reason: autoResumeActive
              ? undefined
              : quotaState.exhausted
                ? "quota_exhausted"
                : "manual",
          })
        : await onSubmit({ content, attachments, mode: sendMode });
      if (result !== false) {
        localStorage.removeItem(draftKey);
        saveDraftAttachments(draftId, []);
        setText("");
        setAttachments([]);
        setMentionRange(null);
      }
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing) return;
    if (matches.length && !e.shiftKey) {
      if (e.key === "Escape") {
        e.preventDefault();
        setDismissed(true);
        return;
      }
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        setCommandIndex((selected + (e.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length);
        return;
      }
      if (e.key === "Tab" || e.key === "Enter") {
        e.preventDefault();
        chooseCommand(matches[selected]);
        return;
      }
    }
    if (mentionRange && mentionMatches.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setMentionIdx((i) => (i + 1) % mentionMatches.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setMentionIdx((i) => (i - 1 + mentionMatches.length) % mentionMatches.length);
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        insertMention(mentionMatches[mentionIdx].id);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setMentionRange(null);
        return;
      }
    }

    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void handleSubmit();
    }
  };

  const canSend = (text.trim().length > 0 || attachments.length > 0) && !disabled && !sending;

  return (
    <div data-slot="composer-shell" className="w-full">
      <QuoteSelection editor={textareaRef} insert={quote => {
        setText(draft => (draft ? draft + "\n\n" : "") + quote + "\n\n");
        setMentionRange(null);
        requestAnimationFrame(() => {
          const el = textareaRef.current;
          if (!el) return;
          el.focus({ preventScroll: true });
          el.setSelectionRange(el.value.length, el.value.length);
          el.scrollTop = el.scrollHeight;
        });
      }} />
      <div data-slot="composer-host" className="w-full">
        <form
          {...(!compact ? { "data-chat-composer-form": "" } : {})}
          onSubmit={handleSubmit}
          className="compose relative flex flex-col"
        >
          {matches.length > 0 && (
            <div ref={menu} role="listbox" aria-label="指令"
              className="absolute bottom-full left-2 right-2 z-40 mb-2 max-h-60 overflow-y-auto rounded-2xl border p-1.5 shadow-xl"
              style={{ background: "var(--surface-overlay)", borderColor: "var(--border)" }}>
              {matches.map((c, i) => (
                <button type="button" role="option" aria-selected={selected === i} key={c.name}
                  className="flex w-full items-center gap-3 rounded-xl px-3 py-2 text-left text-sm"
                  style={{ background: selected === i ? "var(--accent-surface)" : undefined }}
                  onMouseDown={e => e.preventDefault()} onClick={() => chooseCommand(c)}>
                  <strong>/{c.name}</strong>
                  <span className="truncate opacity-70">{c.description} {c.input?.hint}</span>
                </button>
              ))}
            </div>
          )}
          {/* @thread autocomplete popover */}
          {mentionRange && mentionMatches.length > 0 && (
            <div
              data-slot="popover-popup"
              className="popup absolute bottom-full left-2 right-2 z-40 mb-2 max-h-60 overflow-y-auto"
            >
              <div className="px-2.5 py-1 text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                引用對話（Enter 插入）
              </div>
              {mentionMatches.map((t, idx) => (
                <div
                  key={t.id}
                  role="option"
                  aria-selected={idx === mentionIdx}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    insertMention(t.id);
                  }}
                  className="flex cursor-pointer items-center justify-between gap-2 rounded-xl px-2.5 py-2 text-[12.5px] transition-colors"
                  style={{
                    background: idx === mentionIdx ? "var(--accent-surface)" : "transparent",
                    color: idx === mentionIdx ? "var(--accent-surface-foreground)" : "var(--text)",
                  }}
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <ProviderBadgeIcon driver={t.providerDriver} badge={t.providerBadge} size={13} />
                    <span className="truncate font-medium">{t.title || t.id}</span>
                  </div>
                  <span className="shrink-0 text-[11px] opacity-70">{t.id}</span>
                </div>
              ))}
            </div>
          )}

          {preview}
          {/* Attachments preview strip */}
          {attachments.length > 0 && (
            <div className="flex flex-wrap gap-2 px-3.5 pt-3">
              {attachments.map((att, idx) => (
                <div
                  key={`${att.name}-${idx}`}
                  className="relative flex items-center gap-2 overflow-hidden rounded-2xl p-1.5 pr-2.5"
                  style={{ background: "var(--muted)" }}
                >
                  {att.mimeType.startsWith("image/") ? (
                    <button type="button" className="cursor-zoom-in" aria-label={`預覽 ${att.name}`}
                      onClick={() => openZoom(att.dataUrl, att.name)}>
                      <img src={att.dataUrl} alt={att.name} className="h-9 w-9 rounded-xl object-cover" />
                    </button>
                  ) : (
                    <div
                      className="flex h-9 w-9 items-center justify-center rounded-xl text-[10px] font-bold uppercase"
                      style={{ background: "var(--canvas)", color: "var(--text-muted)" }}
                    >
                      {att.name.split(".").pop()?.slice(0, 4) || "FILE"}
                    </div>
                  )}
                  <span className="max-w-[120px] truncate text-[12px]">{att.name}</span>
                  <button
                    type="button"
                    onClick={() => setAttachments((prev) => prev.filter((_, i) => i !== idx))}
                    className="rounded-full p-1 hover:bg-black/10 dark:hover:bg-white/10"
                    aria-label="移除附件"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          )}

          {/* Quota exhausted / wait-for-reset hint strip */}
          {!autoResumeActive && waitResetActive && (
            <div className="ar-quota-hint">
              <Clock3 size={12} />
              <span>
                {quotaState.exhausted
                  ? quotaState.resetAt
                    ? `此供應商額度已耗盡 · 將排程於 ${new Date(quotaState.resetAt).toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit", hour12: false })} 重置後送出`
                    : "此供應商額度已耗盡 · 將排程於重置後自動送出"
                  : quotaState.resetAt
                    ? `已開啟重置後送出 · 預計 ${new Date(quotaState.resetAt).toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit", hour12: false })} 送出`
                    : "已開啟重置後送出 · 尚無用量資料時將先排程並在抓到重置時間後自動校準"}
              </span>
              <button
                type="button"
                onClick={() => {
                  setManualWaitReset(false);
                  if (quotaState.exhausted) setOverrideExhausted(true);
                }}
              >
                改立即送出
              </button>
            </div>
          )}

          {/* Textarea */}
          <div className={compact ? "px-3 pt-2.5 pb-1" : "px-4 pt-3.5 pb-1.5"}>
            <textarea
              ref={textareaRef}
              rows={compact ? 1 : 2}
              value={text}
              onChange={(e) => {
                const v = e.target.value;
                setDismissed(false);
                setCommandIndex(0);
                setText(v);
                detectMention(v, e.target.selectionStart ?? v.length);
              }}
              onClick={(e) => detectMention(text, e.currentTarget.selectionStart ?? text.length)}
              onKeyDown={handleKeyDown}
              onPaste={(e) => {
                if (e.clipboardData.files && e.clipboardData.files.length > 0) {
                  e.preventDefault();
                  void readFiles(e.clipboardData.files);
                }
              }}
              placeholder={
                autoResumeActive
                  ? "輸入訊息，追加至重置後自動送出佇列…"
                  : waitResetActive
                    ? "輸入訊息，將於額度重置後自動送出（可持續追加）…"
                    : placeholder
              }
              disabled={disabled || sending}
              className="composer-tiptap w-full resize-none bg-transparent text-[13.5px] leading-[1.55] outline-none placeholder:opacity-60"
              style={{ color: "var(--text)", minHeight: compact ? "24px" : "42px" }}
            />
          </div>

          {/* Bottom actions bar */}
          <div className="controls">
            <div className="flex items-center gap-1">
              <input
                ref={fileInputRef}
                type="file"
                multiple
                className="hidden"
                onChange={(e) => {
                  if (e.target.files) void readFiles(e.target.files);
                  e.target.value = "";
                }}
              />
              <button
                type="button"
                data-slot="button"
                onClick={() => fileInputRef.current?.click()}
                className="flex h-7 w-7 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
                style={{ color: "var(--text-muted)" }}
                title="附加檔案或圖片"
                aria-label="附加檔案或圖片"
              >
                <Paperclip className="h-4 w-4" />
              </button>

              {onQueueAutoResume && !autoResumeActive && !compact && (
                <button
                  type="button"
                  data-slot="button"
                  aria-pressed={waitResetActive}
                  onClick={() => {
                    if (waitResetActive) {
                      setManualWaitReset(false);
                      if (quotaState.exhausted) setOverrideExhausted(true);
                    } else {
                      setOverrideExhausted(false);
                      setManualWaitReset(true);
                    }
                  }}
                  className={`ar-toggle-btn ${waitResetActive ? "is-active" : ""}`}
                  title={waitResetActive ? "取消重置後送出" : "額度重置後自動送出（無用量資料亦可排程）"}
                >
                  <Clock3 className="h-3.5 w-3.5" />
                  <span>{waitResetActive ? "重置後送出" : "等重置"}</span>
                </button>
              )}

              {isRunning && text && (
                <div className="md-segmented ml-1">
                  <button
                    type="button"
                    aria-pressed={sendMode === "steer"}
                    onClick={() => setSendMode("steer")}
                  >
                    即時引導
                  </button>
                  <button
                    type="button"
                    aria-pressed={sendMode === "queue"}
                    onClick={() => setSendMode("queue")}
                  >
                    排隊
                  </button>
                </div>
              )}
            </div>

            <div data-chat-composer-actions="right" className="flex items-center gap-1.5">
              {!hideModelPicker && (
                <ModelPicker
                  environmentId={environmentId}
                  providerInstanceId={providerInstanceId}
                  model={model}
                  thinkingLevel={thinkingLevel}
                  runtimeMode={runtimeMode}
                  onChange={onModelChange}
                  compact={compact}
                />
              )}

              {isRunning && onStop && (
                <button
                  type="button"
                  className="send"
                  data-stop-button=""
                  aria-label="停止執行"
                  onClick={onStop}
                  title="停止執行"
                >
                  <Square size={11} fill="currentColor" />
                </button>
              )}
              {(!isRunning || canSend) && (
                <button
                  type="submit"
                  className={`send ${waitResetActive ? "send-autoresume" : ""}`}
                  disabled={!canSend}
                  title={
                    autoResumeActive
                      ? "追加到重置後自動送出佇列"
                      : waitResetActive
                        ? "排程於額度重置後送出"
                        : "送出訊息"
                  }
                >
                  {waitResetActive ? <Clock3 size={15} /> : <ArrowUp size={16} />}
                </button>
              )}
            </div>
          </div>
        </form>
      </div>
    </div>
  );
};
