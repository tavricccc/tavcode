import { useIsMobile } from "../lib/useIsMobile";
import { useImagePreview } from "./useImagePreview";
import { api } from "../lib/api";
import { readMedia } from "../lib/readFile";
import { entry } from "../lib/connections";
import {
  createUploadingChipElement,
  finalizeUploadingChip,
  getCaretTextOffset,
  hydrateComposerDom,
  insertElementsAtRange,
  insertFileChipsAtRange,
  removeUploadingChip,
  serializeComposerDom,
  setCaretAtEnd,
  setCaretTextOffset,
  updateUploadingChipProgress,
  uploadingImage,
} from "../lib/composerDom";
import type { RuntimeMode, ThinkingLevel } from "@tavcode/shared";
import { ArrowUp, Clock3, CornerUpRight, ListPlus, Mic, Paperclip, RotateCw, Square, X } from "lucide-react";
import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { matchCommands, slashCommands, type SlashCommand } from "../lib/slashCommands";
import { useQuotaStandby } from "../lib/useQuotaStandby";
import {
  VoiceRecorderController,
  VoiceTranscriptionQueue,
  appendTranscriptText,
  clampVoiceSegmentSeconds,
  formatVoiceDuration,
  normalizeVoiceRecordMode,
} from "../lib/voiceRecorder";
import { appActions, useAppStore } from "../store/useAppStore";
import { Md3eLoader } from "./Md3eLoader";
import { ModelPicker } from "./ModelPicker";
import { QuoteSelection } from "./QuoteSelection";
import { ProviderBadgeIcon } from "./ProviderIcons";

export interface ComposerAttachment {
  name: string;
  mimeType: string;
  dataUrl?: string;
  path?: string;
}

const MAX_ATTACHMENT_BYTES = 100 * 1024 * 1024;

function isLocalDaemonEntry(): boolean {
  if (typeof window !== "undefined" && (window as unknown as { tavcodeDesktop?: unknown }).tavcodeDesktop) {
    return true;
  }
  try {
    const host = new URL(entry()).hostname;
    return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

function extractClipboardFiles(data: DataTransfer | null): File[] {
  if (!data) return [];
  const files: File[] = [];
  const seen = new Set<string>();
  const add = (f: File | null) => {
    if (!f) return;
    const sig = `${f.name}:${f.size}:${f.type}:${f.lastModified}`;
    if (seen.has(sig)) return;
    seen.add(sig);
    files.push(f);
  };
  if (data.items) {
    for (const item of Array.from(data.items)) {
      if (item.kind === "file") add(item.getAsFile());
    }
  }
  if (data.files) {
    for (const file of Array.from(data.files)) add(file);
  }
  return files;
}

function normalizeFileName(file: File, existingNames: Set<string>): string {
  const raw = file.name?.trim();
  const isGenericImage = !raw || /^image\.(png|jpe?g|webp|gif|bmp)$/i.test(raw);
  if (!isGenericImage) {
    existingNames.add(raw);
    return raw;
  }
  const subtype = (file.type.split("/")[1] || "png").replace(/[^a-z0-9]/gi, "").toLowerCase() || "png";
  const ext = subtype === "jpeg" ? "jpg" : subtype;
  let idx = 1;
  let candidate = raw || `pasted-image.${ext}`;
  while (existingNames.has(candidate)) {
    idx += 1;
    candidate = `pasted-image-${idx}.${ext}`;
  }
  existingNames.add(candidate);
  return candidate;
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
  schedule?: "active" | "paused";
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
  schedule,
  onQueueAutoResume,
  providerInstanceId,
  model,
  thinkingLevel,
  runtimeMode,
  onModelChange,
  hideModelPicker = false,
  disabled = false,
}) => {
  const mobile = useIsMobile();
  const { threads, eventsByThread, newThreadCwd, draftEnvironment, localEnvironment, composerSeed, settings } =
    useAppStore();
  const targetEnvId = environmentId || draftEnvironment || localEnvironment?.id;
  const { resetAt: quotaResetAt, active: quotaStandbyActive, defaultEnabled: defaultAutoResume } =
    useQuotaStandby(draftId, schedule ? undefined : providerInstanceId, targetEnvId);
  const autoResumeActive = schedule === "active";
  const waitResetActive = Boolean(onQueueAutoResume) && (autoResumeActive || quotaStandbyActive);
  const draftKey = "draft:" + draftId;
  const [text, setText] = useState(() => localStorage.getItem(draftKey) || "");
  useEffect(() => {
    if (text) localStorage.setItem(draftKey, text);
    else localStorage.removeItem(draftKey);
  }, [text, draftKey]);
  const { openZoom, openGallery, preview } = useImagePreview();
  const [attachments, setAttachments] = useState<ComposerAttachment[]>(() => loadDraftAttachments(draftId));
  useEffect(() => {
    saveDraftAttachments(draftId, attachments);
  }, [attachments, draftId]);

  const lastSeedNonceRef = useRef(0);
  useEffect(() => {
    if (!composerSeed || composerSeed.threadId !== draftId) return;
    if (composerSeed.nonce <= lastSeedNonceRef.current) return;
    lastSeedNonceRef.current = composerSeed.nonce;
    appActions.consumeComposerSeed(composerSeed.nonce);
    setText((prev) => {
      const existing = prev.trim();
      if (!existing) return composerSeed.content;
      if (!composerSeed.content.trim()) return prev;
      return `${composerSeed.content}\n\n${prev}`;
    });
    if (composerSeed.attachments?.length) {
      setAttachments((prev) => [...composerSeed.attachments!, ...prev]);
    }
    window.requestAnimationFrame(() => {
      const el = editorRef.current;
      if (el) {
        el.focus();
        setCaretAtEnd(el);
      }
    });
  }, [composerSeed, draftId]);
  const [sendMode, setSendMode] = useState<"queue" | "steer">("steer");
  const [sending, setSending] = useState(false);
  const [uploadingCount, setUploadingCount] = useState(0);
  const uploading = uploadingCount > 0;
  const [dragOver, setDragOver] = useState(false);
  const dragDepthRef = useRef(0);
  const savedRangeRef = useRef<Range | null>(null);
  const lastDomTextRef = useRef<string | null>(null);

  // Voice input state (records audio and transcribes on target computer's daemon via Gemini REST)
  const voiceMode = normalizeVoiceRecordMode(settings.voiceRecordMode);
  const voiceSegmentSeconds = clampVoiceSegmentSeconds(settings.voiceSegmentSeconds);
  const [voiceState, setVoiceState] = useState<"idle" | "recording" | "transcribing" | "failed">("idle");
  const [voiceSeconds, setVoiceSeconds] = useState(0);
  const [voiceLimitSeconds, setVoiceLimitSeconds] = useState<number | null>(null);
  const [voiceQueueBusy, setVoiceQueueBusy] = useState(false);
  const recorderRef = useRef<VoiceRecorderController | null>(null);
  const queueRef = useRef<VoiceTranscriptionQueue<Blob> | null>(null);
  const voiceRecordingActiveRef = useRef(false);
  const voiceCancelledRef = useRef(false);
  const requestingMic = useRef(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      voiceCancelledRef.current = true;
      voiceRecordingActiveRef.current = false;
      recorderRef.current?.cancel();
      recorderRef.current = null;
      queueRef.current?.cancel();
      queueRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (voiceState !== "recording") {
      setVoiceSeconds(0);
      return;
    }
    const timer = window.setInterval(() => setVoiceSeconds((s) => s + 1), 1000);
    return () => window.clearInterval(timer);
  }, [voiceState]);

  const readBlobBase64 = (blob: Blob, signal: AbortSignal): Promise<string> =>
    new Promise((resolve, reject) => {
      if (signal.aborted) {
        reject(new DOMException("Aborted", "AbortError"));
        return;
      }
      const reader = new FileReader();
      const onAbort = () => {
        try {
          reader.abort();
        } catch {
          // ignore
        }
        reject(new DOMException("Aborted", "AbortError"));
      };
      signal.addEventListener("abort", onAbort, { once: true });
      reader.onload = () => {
        signal.removeEventListener("abort", onAbort);
        const raw = String(reader.result ?? "");
        resolve(raw.slice(raw.indexOf(",") + 1));
      };
      reader.onerror = () => {
        signal.removeEventListener("abort", onAbort);
        reject(new Error("讀取音訊失敗"));
      };
      reader.readAsDataURL(blob);
    });

  const cancelVoiceSession = () => {
    voiceCancelledRef.current = true;
    voiceRecordingActiveRef.current = false;
    recorderRef.current?.cancel();
    recorderRef.current = null;
    queueRef.current?.cancel();
    queueRef.current = null;
    if (mountedRef.current) {
      setVoiceQueueBusy(false);
      setVoiceLimitSeconds(null);
      setVoiceState("idle");
    }
  };

  const stopRecording = (cancel = false) => {
    if (cancel) {
      cancelVoiceSession();
      return;
    }
    const rec = recorderRef.current;
    if (rec) {
      rec.stop();
    } else {
      voiceRecordingActiveRef.current = false;
      setVoiceLimitSeconds(null);
      setVoiceState("idle");
    }
  };

  const retryVoiceQueue = () => {
    const queue = queueRef.current;
    if (!queue) return;
    setVoiceState("transcribing");
    queue.retry();
  };

  const startRecording = async () => {
    if (voiceState !== "idle" || disabled || requestingMic.current || recorderRef.current) return;
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      appActions.toast("目前環境不支援麥克風錄音", "error");
      return;
    }
    requestingMic.current = true;
    voiceCancelledRef.current = false;
    const sessionMode = voiceMode;
    const sessionSeconds = voiceSegmentSeconds;
    const sessionEnvId = targetEnvId;

    let stream: MediaStream | null = null;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (voiceCancelledRef.current || !mountedRef.current) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }

      const queue = new VoiceTranscriptionQueue<Blob>({
        allowEmpty: sessionMode === "chunked",
        transcribe: async (segment, signal) => {
          const base64 = await readBlobBase64(segment.audio, signal);
          if (signal.aborted) throw new DOMException("Aborted", "AbortError");
          return appActions.transcribeVoice(
            base64,
            segment.mimeType || segment.audio.type || "audio/webm",
            sessionEnvId,
            signal,
            sessionMode === "chunked",
          );
        },
        onTranscript: (transcript) => {
          if (!mountedRef.current || voiceCancelledRef.current) return;
          setText((prev) => appendTranscriptText(prev, transcript));
        },
        onStateChange: (snap) => {
          if (!mountedRef.current || voiceCancelledRef.current) return;
          setVoiceQueueBusy(snap.processing || snap.pendingCount > 0);
          if (!voiceRecordingActiveRef.current) {
            if (snap.failed) setVoiceState("failed");
            else if (snap.processing || snap.pendingCount > 0) setVoiceState("transcribing");
          }
        },
        onError: (err, segment) => {
          if (!mountedRef.current || voiceCancelledRef.current) return;
          const prefix = sessionMode === "chunked" ? `第 ${segment.index + 1} 段` : "";
          const suffix = voiceRecordingActiveRef.current ? "（停止錄音後可重試）" : "";
          appActions.toast(`${prefix}${err.message || "語音轉寫失敗"}${suffix}`, "error");
          if (!voiceRecordingActiveRef.current) {
            setVoiceState("failed");
          }
        },
        onComplete: ({ transcribedCount, emptyCount }) => {
          if (!mountedRef.current || voiceCancelledRef.current) return;
          queueRef.current = null;
          setVoiceQueueBusy(false);
          setVoiceLimitSeconds(null);
          setVoiceState("idle");
          if (transcribedCount === 0 && emptyCount > 0) {
            appActions.toast("未辨識到語音內容", "error");
            return;
          }
          if (transcribedCount > 0) {
            window.requestAnimationFrame(() => {
              const el = editorRef.current;
              if (el) {
                el.focus();
                setCaretAtEnd(el);
              }
            });
          }
        },
      });
      queueRef.current = queue;

      const controller = new VoiceRecorderController({
        mode: sessionMode,
        segmentSeconds: sessionSeconds,
        stream,
        onSegment: (segment) => {
          if (voiceCancelledRef.current) return;
          queue.enqueue(segment);
        },
        onLimitReached: () => {
          if (!mountedRef.current || voiceCancelledRef.current) return;
          appActions.toast(`已達 ${sessionSeconds} 秒錄音上限，自動停止並轉錄`, "info");
        },
        onStopped: ({ cancelled, emittedSegments }) => {
          recorderRef.current = null;
          voiceRecordingActiveRef.current = false;
          if (cancelled || !mountedRef.current) return;
          setVoiceLimitSeconds(null);
          if (emittedSegments === 0) {
            queue.cancel();
            queueRef.current = null;
            setVoiceQueueBusy(false);
            setVoiceState("idle");
            appActions.toast("未錄到音訊，請重新錄音", "error");
            return;
          }
          const snap = queue.getSnapshot();
          if (snap.failed) setVoiceState("failed");
          else if (snap.processing || snap.pendingCount > 0) setVoiceState("transcribing");
          queue.markRecordingFinished();
        },
        onError: (err) => {
          recorderRef.current = null;
          voiceRecordingActiveRef.current = false;
          if (!mountedRef.current || voiceCancelledRef.current) return;
          appActions.toast(err.message || "麥克風錄音發生錯誤", "error");
          const snap = queue.getSnapshot();
          if (snap.failed) {
            setVoiceState("failed");
          } else if (snap.processing || snap.pendingCount > 0) {
            setVoiceState("transcribing");
            queue.markRecordingFinished();
          } else {
            queue.cancel();
            queueRef.current = null;
            setVoiceQueueBusy(false);
            setVoiceLimitSeconds(null);
            setVoiceState("idle");
          }
        },
      });

      recorderRef.current = controller;
      voiceRecordingActiveRef.current = true;
      setVoiceLimitSeconds(sessionMode === "limit" ? sessionSeconds : null);
      controller.start();
      setVoiceState("recording");
    } catch (err) {
      stream?.getTracks().forEach((t) => t.stop());
      recorderRef.current = null;
      queueRef.current?.cancel();
      queueRef.current = null;
      voiceRecordingActiveRef.current = false;
      setVoiceQueueBusy(false);
      setVoiceLimitSeconds(null);
      if (voiceCancelledRef.current || !mountedRef.current) return;
      appActions.toast(
        err instanceof Error && err.name === "NotAllowedError"
          ? "未授與麥克風權限"
          : err instanceof Error
            ? err.message
            : "無法啟動麥克風",
        "error",
      );
      setVoiceState("idle");
    } finally {
      requestingMic.current = false;
    }
  };

  // @ thread autocomplete state
  const [mentionRange, setMentionRange] = useState<{ start: number; end: number; query: string } | null>(
    null,
  );
  const [mentionIdx, setMentionIdx] = useState(0);

  const editorRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const isComposingRef = useRef(false);
  const targetBaseUrl = appActions.getPeerBaseUrl(targetEnvId);
  const loadMedia = (path: string) => readMedia(path, targetBaseUrl);
  const isTargetLocal = !targetEnvId || targetEnvId === localEnvironment?.id;

  const mentionMatches = useMemo(() => {
    if (!mentionRange) return [];
    const q = mentionRange.query.toLowerCase();
    const matches = [];
    for (const thread of threads) {
      if (q && ![thread.id, thread.title, thread.projectName, thread.branch].some(value => value?.toLowerCase().includes(q))) continue;
      matches.push(thread);
      if (matches.length === 8) break;
    }
    return matches;
  }, [mentionRange, threads]);

  useEffect(() => {
    setMentionIdx(0);
  }, [mentionRange?.query]);

  // Hydrate contenteditable DOM only when `text` changed externally (draft switch, submit clear, quote, voice, etc.)
  useLayoutEffect(() => {
    const el = editorRef.current;
    if (!el) return;
    if (isComposingRef.current) return;
    if (lastDomTextRef.current === text) return;
    hydrateComposerDom(el, text, loadMedia);
    lastDomTextRef.current = text;
  }, [text, draftId]);

  const saveSelectionRange = () => {
    const el = editorRef.current;
    const sel = window.getSelection();
    if (!el || !sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    if (el.contains(range.commonAncestorContainer)) {
      savedRangeRef.current = range.cloneRange();
    }
  };

  const syncFromDom = () => {
    const el = editorRef.current;
    if (!el) return;
    const next = serializeComposerDom(el);
    lastDomTextRef.current = next;
    setDismissed(false);
    setCommandIndex(0);
    setText(next);
    saveSelectionRange();
    if (next.includes("@")) detectMention(next, getCaretTextOffset(el));
    else setMentionRange(null);
  };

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
      const el = editorRef.current;
      if (el) {
        const pos = before.length + threadId.length + 2;
        el.focus();
        setCaretTextOffset(el, pos);
        saveSelectionRange();
      }
    });
  };

  const insertUploadedChips = (
    items: Array<{ path: string; name?: string }>,
    dropRange?: Range | null,
  ) => {
    const el = editorRef.current;
    if (!el || items.length === 0) return;
    el.focus();
    insertFileChipsAtRange(el, dropRange ?? savedRangeRef.current, items, loadMedia);
    rememberUploads(items.map((item) => item.path));
    syncFromDom();
  };

  // Uploaded files exist only on the device chosen at the time. Saved with the
  // draft, because the device can also change while the draft is closed.
  const uploadsKey = "draft-uploads:" + draftId;
  const currentDevice = useRef(targetEnvId);
  currentDevice.current = targetEnvId;
  const savedUploads = (): { device?: string; paths: string[] } => {
    try {
      return JSON.parse(localStorage.getItem(uploadsKey) || "") as { device?: string; paths: string[] };
    } catch {
      return { paths: [] };
    }
  };
  const rememberUploads = (paths: string[]) =>
    localStorage.setItem(uploadsKey, JSON.stringify({ device: targetEnvId, paths: [...savedUploads().paths, ...paths] }));
  useEffect(() => {
    const { device, paths } = savedUploads();
    if (!device || !targetEnvId || device === targetEnvId) return;
    localStorage.removeItem(uploadsKey);
    let removed = false;
    for (const chip of editorRef.current?.querySelectorAll<HTMLElement>("[data-file]") ?? []) {
      if (!paths.includes(chip.dataset.file!)) continue;
      chip.remove();
      removed = true;
    }
    if (!removed) return;
    syncFromDom();
    appActions.toast("已換執行裝置，請重新加入附件", "info");
  }, [targetEnvId]);

  const uploadAndInsertFiles = async (fileList: FileList | File[], dropRange?: Range | null) => {
    const el = editorRef.current;
    if (!el) return;
    const validFiles: Array<{
      id: string;
      file: File;
      name: string;
      mimeType: string;
    }> = [];
    const existingNames = new Set<string>();
    const oversized: string[] = [];
    for (const file of Array.from(fileList)) {
      if (file.size > MAX_ATTACHMENT_BYTES) {
        oversized.push(file.name || "未命名檔案");
        continue;
      }
      const name = normalizeFileName(file, existingNames);
      const mimeType = file.type || "application/octet-stream";
      const id = `up_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
      validFiles.push({ id, file, name, mimeType });
    }
    if (oversized.length > 0) {
      appActions.toast(`檔案超過 100 MB 上限：${oversized.join("、")}`, "error");
    }
    if (validFiles.length === 0) return;

    // Insert preview chips immediately at caret with live % progress
    el.focus();
    const chipEls = validFiles.map((item) =>
      createUploadingChipElement(item.id, item.name, item.mimeType, item.mimeType.startsWith("image/") ? item.file : undefined),
    );
    insertElementsAtRange(el, dropRange ?? savedRangeRef.current, chipEls);
    saveSelectionRange();
    setUploadingCount((c) => c + validFiles.length);

    await Promise.all(
      validFiles.map(async (item) => {
        try {
          const res = await api.uploadTempFile(
            item.file,
            item.name,
            item.mimeType,
            targetBaseUrl,
            (pct) => {
              const cur = editorRef.current;
              if (cur) updateUploadingChipProgress(cur, item.id, pct);
            },
          );
          const saved = res.files[0];
          const cur = editorRef.current;
          if (cur && currentDevice.current !== targetEnvId) {
            removeUploadingChip(cur, item.id);
            syncFromDom();
            appActions.toast("已換執行裝置，請重新加入附件", "info");
          } else if (cur && saved && finalizeUploadingChip(cur, item.id, saved.path)) {
            rememberUploads([saved.path]);
            syncFromDom();
          }
        } catch (err) {
          const cur = editorRef.current;
          if (cur) {
            removeUploadingChip(cur, item.id);
            syncFromDom();
          }
          appActions.toast(err instanceof Error ? err.message : "暫存檔案失敗", "error");
        } finally {
          setUploadingCount((c) => Math.max(0, c - 1));
        }
      }),
    );
  };

  const handlePaste = (e: React.ClipboardEvent<HTMLDivElement>) => {
    saveSelectionRange();
    const files = extractClipboardFiles(e.clipboardData);
    if (files.length > 0) {
      e.preventDefault();
      void uploadAndInsertFiles(files);
      return;
    }
    const plain = e.clipboardData?.getData("text/plain") ?? "";
    if (plain) {
      e.preventDefault();
      document.execCommand("insertText", false, plain);
      const editor = editorRef.current;
      if (editor && /\bthr_[a-z0-9]{4,16}\b/i.test(plain) && !editor.querySelector("[data-upload-id]")) {
        const offset = getCaretTextOffset(editor);
        hydrateComposerDom(editor, serializeComposerDom(editor), loadMedia);
        setCaretTextOffset(editor, offset);
      }
      syncFromDom();
      return;
    }
    const hasHtml = Boolean(e.clipboardData?.getData("text/html"));
    if (!hasHtml && isLocalDaemonEntry()) {
      e.preventDefault();
      void api
        .readClipboardFiles()
        .then(async ({ files: osFiles }) => {
          if (osFiles.length === 0) return;
          if (isTargetLocal) {
            insertUploadedChips(osFiles.map((f) => ({ path: f.path, name: f.name })));
            return;
          }
          const withData = osFiles.filter(
            (f): f is { name: string; mimeType: string; path: string; dataUrl: string } =>
              typeof f.dataUrl === "string" && f.dataUrl.length > 0,
          );
          if (withData.length > 0) {
            const { files: uploaded } = await api.uploadTempFiles(withData, targetBaseUrl);
            insertUploadedChips(uploaded);
          }
        })
        .catch(() => {
          // Ignore clipboard fallback errors.
        });
    }
  };

  const hasDraggedFiles = (e: React.DragEvent) =>
    Array.from(e.dataTransfer?.types ?? []).includes("Files");

  const handleDragEnter = (e: React.DragEvent<HTMLFormElement>) => {
    if (!hasDraggedFiles(e)) return;
    e.preventDefault();
    dragDepthRef.current += 1;
    setDragOver(true);
  };

  const handleDragOver = (e: React.DragEvent<HTMLFormElement>) => {
    if (!hasDraggedFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    if (!dragOver) setDragOver(true);
  };

  const handleDragLeave = (e: React.DragEvent<HTMLFormElement>) => {
    if (!hasDraggedFiles(e)) return;
    e.preventDefault();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) setDragOver(false);
  };

  const handleDrop = (e: React.DragEvent<HTMLFormElement>) => {
    dragDepthRef.current = 0;
    setDragOver(false);
    if (!e.dataTransfer?.files?.length) return;
    e.preventDefault();
    let dropRange: Range | null = null;
    const el = editorRef.current;
    if (el && typeof document.caretRangeFromPoint === "function") {
      const candidate = document.caretRangeFromPoint(e.clientX, e.clientY);
      if (candidate && el.contains(candidate.commonAncestorContainer)) {
        dropRange = candidate;
      }
    }
    void uploadAndInsertFiles(e.dataTransfer.files, dropRange);
  };

  const [commandIndex, setCommandIndex] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  const query = !dismissed && /^\/[^\s/]*$/.test(text) ? text.slice(1).toLowerCase() : null;
  const hasCommand = text.trimStart().startsWith("/");
  const commands = useMemo(() => {
    if (!hasCommand) return [];
    // A draft has no ACP session yet. Reuse only a matching project's announcements.
    const source = draftId === "new" ? threads.find(t =>
      t.cwd === newThreadCwd && t.environmentId === (draftEnvironment || localEnvironment?.id) &&
      t.providerInstanceId === providerInstanceId && !t.worktreePath &&
      eventsByThread[t.id]?.some(e => e.kind === "status_change" && e.payload.status === "commands")
    ) : threads.find(t => t.id === draftId);
    return slashCommands(eventsByThread[source?.id ?? draftId] ?? [], providerInstanceId, draftId !== "new",
      !!source?.acpSessionId && source.providerInstanceId === providerInstanceId);
  }, [hasCommand, draftId, threads, newThreadCwd, draftEnvironment,
    localEnvironment?.id, providerInstanceId, eventsByThread]);
  const matches = query === null ? [] : matchCommands(commands, query);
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
    window.requestAnimationFrame(() => {
      const el = editorRef.current;
      if (el) {
        el.focus();
        setCaretAtEnd(el);
      }
    });
  };

  const handleSubmit = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const content = text.trim();
    if ((!content && attachments.length === 0) || sending || disabled || uploading || voiceState !== "idle") return;
    const local = commands.find(c => c.action && content === "/" + c.name);
    if (local) return chooseCommand(local);
    setSending(true);
    try {
      const result = waitResetActive && onQueueAutoResume
        ? await onQueueAutoResume({
            content,
            attachments,
            resumeAt: quotaResetAt,
            reason: autoResumeActive ? undefined : (defaultAutoResume ? "quota_exhausted" : "manual"),
          })
        : await onSubmit({ content, attachments, mode: sendMode });
      if (result !== false) {
        localStorage.removeItem(draftKey);
        saveDraftAttachments(draftId, []);
        setText("");
        setAttachments([]);
        localStorage.removeItem(uploadsKey);
        setMentionRange(null);
      }
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
    // Let the phone keyboard insert a native newline, even with a suggestion menu open.
    if (mobile && e.key === "Enter") return;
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

    if (e.key === "Enter" && e.shiftKey) {
      e.preventDefault();
      document.execCommand("insertLineBreak");
      syncFromDom();
      return;
    }

    if (e.key === "Enter") {
      e.preventDefault();
      void handleSubmit();
    }
  };

  const busy = sending || uploading || voiceState !== "idle";
  const canSend = (text.trim().length > 0 || attachments.length > 0) && !disabled && !busy;
  useLayoutEffect(() => {
    const editor = editorRef.current;
    const entry = editor?.closest(".mobile-entry");
    if (!editor || !entry || draftId === "new") return;
    // Always test the inline width. A wrapped line may fit on one line again
    // once the buttons move down, which would otherwise oscillate on resize.
    const fit = () => {
      const lineHeight = parseFloat(getComputedStyle(editor).lineHeight);
      if (entry.hasAttribute("data-expanded") && editor.scrollHeight > lineHeight) return;
      entry.removeAttribute("data-expanded");
      if (editor.scrollHeight > lineHeight || editor.clientWidth < 36) entry.setAttribute("data-expanded", "");
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(editor);
    return () => observer.disconnect();
  }, [mobile, draftId, text, canSend, isRunning, voiceState]);
  const resolvedPlaceholder =
    mobile && !autoResumeActive && !waitResetActive && placeholder.startsWith("輸入訊息，")
      ? "輸入訊息"
      : autoResumeActive
        ? "輸入訊息，追加至重置後自動送出佇列…"
        : waitResetActive
          ? "輸入訊息，將於額度重置後自動送出（可持續追加）…"
          : placeholder;

  return (
    <div data-slot="composer-shell" className="w-full"
      data-defer-reload={busy || text.trim() || attachments.length ? "" : undefined}>
      <QuoteSelection editor={editorRef} insert={quote => {
        setText(draft => (draft ? draft + "\n\n" : "") + quote + "\n\n");
        setMentionRange(null);
        requestAnimationFrame(() => {
          const el = editorRef.current;
          if (!el) return;
          el.focus({ preventScroll: true });
          setCaretAtEnd(el);
          el.scrollTop = el.scrollHeight;
        });
      }} />
      <div data-slot="composer-host" className="w-full">
        <form
          data-chat-composer-form=""
          data-drag-over={dragOver ? "true" : undefined}
          onSubmit={handleSubmit}
          onDragEnter={handleDragEnter}
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={handleDrop}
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
                {mobile ? "引用對話" : "引用對話（Enter 插入）"}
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
                  {att.mimeType.startsWith("image/") && att.dataUrl ? (
                    <button type="button" className="cursor-zoom-in" aria-label={`預覽 ${att.name}`}
                      onClick={() => openZoom(att.dataUrl!, att.name, { environmentId: targetEnvId, localPath: att.path })}>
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
                    className="rounded-(--pill) p-1 hover:bg-black/10 dark:hover:bg-white/10"
                    aria-label="移除附件"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          )}

          {/* Inline rich-chip editor */}
          <div className={mobile ? "mobile-entry" : "contents"} data-reply={draftId !== "new" ? "" : undefined}>
            <div className={mobile ? "mobile-input" : "px-4 pt-3.5 pb-1.5"}>
              <div
                ref={editorRef}
                role="textbox"
                aria-multiline="true"
                aria-label={resolvedPlaceholder}
                enterKeyHint={mobile ? "enter" : undefined}
                contentEditable={!disabled && !sending}
                suppressContentEditableWarning
                data-empty={text || uploading ? undefined : "true"}
                data-placeholder={resolvedPlaceholder}
                onCompositionStart={() => {
                  isComposingRef.current = true;
                }}
                onCompositionEnd={() => {
                  isComposingRef.current = false;
                  syncFromDom();
                }}
                onInput={() => {
                  if (isComposingRef.current) return;
                  syncFromDom();
                }}
                onKeyUp={saveSelectionRange}
                onMouseUp={saveSelectionRange}
                onBlur={saveSelectionRange}
                onMouseDown={(e) => {
                  if ((e.target as HTMLElement).closest("[data-chip-remove]")) e.preventDefault();
                }}
                onClick={(e) => {
                  if ((e.target as HTMLElement).closest("[data-chip-remove]")) {
                    (e.target as HTMLElement).closest(".composer-file-chip")?.remove();
                    syncFromDom();
                    return;
                  }
                  const chip = (e.target as HTMLElement).closest<HTMLElement>("[data-file], [data-upload-id]");
                  if (chip?.dataset.kind === "image") {
                    const local = uploadingImage(chip);
                    const path = chip.dataset.file;
                    if (local || path) openGallery([{
                      alt: chip.dataset.name || "image",
                      src: signal => local ? Promise.resolve(local) : readMedia(path!, targetBaseUrl, signal),
                      environmentId: targetEnvId,
                      localPath: path,
                    }], 0);
                    return;
                  }
                  if (chip?.dataset.file) return;
                  saveSelectionRange();
                  const el = editorRef.current;
                  if (el && text.includes("@")) detectMention(text, getCaretTextOffset(el));
                }}
                onKeyDown={handleKeyDown}
                onPaste={handlePaste}
                className="composer-editor composer-tiptap w-full bg-transparent text-[13.5px] leading-[1.55] outline-none"
                style={{
                  color: "var(--text)",
                  minHeight: mobile ? "24px" : "42px",
                  maxHeight: mobile ? "140px" : "220px",
                }}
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
                    if (e.target.files) void uploadAndInsertFiles(e.target.files);
                    e.target.value = "";
                  }}
                />
                <button
                  type="button"
                  data-slot="button"
                  onClick={() => fileInputRef.current?.click()}
                  className="flex h-7 w-7 items-center justify-center rounded-(--pill) hover:bg-black/5 dark:hover:bg-white/10"
                  style={{ color: "var(--text-muted)" }}
                  title="附加檔案或圖片"
                  aria-label="附加檔案或圖片"
                >
                  <Paperclip className="h-4 w-4" />
                </button>

                {isRunning && (text.trim() || attachments.length > 0) && (
                  <div className="md-segmented send-mode" aria-label="送出方式" role="group">
                    <button
                      type="button"
                      aria-pressed={sendMode === "steer"}
                      aria-label="即時引導"
                      title="交給代理即時處理，不支援時優先排到下一回合"
                      onClick={() => setSendMode("steer")}
                    >
                      {mobile ? <CornerUpRight /> : "即時引導"}
                    </button>
                    <button
                      type="button"
                      aria-pressed={sendMode === "queue"}
                      aria-label="排隊"
                      title="排隊"
                      onClick={() => setSendMode("queue")}
                    >
                      {mobile ? <ListPlus /> : "排隊"}
                    </button>
                  </div>
                )}
              </div>

              <div data-chat-composer-actions="right" className="flex items-center gap-1.5">
                {!hideModelPicker && (
                  <ModelPicker
                    cwd={threads.find(t => t.id === draftId)?.cwd ?? newThreadCwd}
                    environmentId={environmentId}
                    providerInstanceId={providerInstanceId}
                    model={model}
                    thinkingLevel={thinkingLevel}
                    runtimeMode={runtimeMode}
                    onChange={onModelChange}
                  />
                )}

                {isRunning && voiceState !== "recording" && onStop && (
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

                {voiceState === "failed" ? (
                  <div className="voice-rec-group">
                    <button
                      type="button"
                      className="voice-cancel-btn"
                      title="捨棄錄音"
                      aria-label="捨棄錄音"
                      onClick={() => cancelVoiceSession()}
                    >
                      <X size={13} />
                    </button>
                    <button
                      type="button"
                      className="voice-btn is-retry"
                      disabled={disabled}
                      title="使用原錄音重試轉寫"
                      aria-label="重試語音轉寫"
                      onClick={() => retryVoiceQueue()}
                    >
                      <RotateCw size={14} />重試
                    </button>
                  </div>
                ) : voiceState === "recording" ? (
                  <div className="voice-rec-group">
                    <button
                      type="button"
                      className="voice-cancel-btn"
                      title="取消錄音"
                      aria-label="取消錄音"
                      onClick={() => stopRecording(true)}
                    >
                      <X size={13} />
                    </button>
                    <button
                      type="button"
                      className="voice-btn is-recording"
                      title="結束錄音並轉成文字"
                      aria-label="結束錄音並轉成文字"
                      onClick={() => stopRecording(false)}
                    >
                      <span className="voice-rec-dot" aria-hidden="true" />
                      <span className={mobile ? "sr-only" : "voice-rec-time"}>
                        {voiceLimitSeconds !== null
                          ? `${formatVoiceDuration(Math.min(voiceSeconds, voiceLimitSeconds))} / ${formatVoiceDuration(voiceLimitSeconds)}`
                          : formatVoiceDuration(voiceSeconds)}
                      </span>
                      {voiceQueueBusy && <Md3eLoader size={12} />}
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className={`voice-btn ${voiceState === "transcribing" ? "is-busy" : ""}`}
                    disabled={disabled || voiceState === "transcribing"}
                    title={voiceState === "transcribing" ? "語音轉寫中…" : "語音輸入（Gemini）"}
                    aria-label={voiceState === "transcribing" ? "語音轉寫中" : "語音輸入"}
                    onClick={() => void startRecording()}
                  >
                    {voiceState === "transcribing" ? <Md3eLoader size={14} /> : <Mic size={15} />}
                  </button>
                )}

                {(!isRunning || canSend) && (
                  <button
                    type="submit"
                    className={`send ${waitResetActive ? "send-autoresume" : ""}`}
                    disabled={!canSend}
                    aria-label={waitResetActive || autoResumeActive ? "排程送出" : "送出訊息"}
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
          </div>
        </form>
      </div>
    </div>
  );
};
