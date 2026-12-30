import React, { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Copy, Download, ExternalLink, FolderOpen, PanelRight } from "lucide-react";
import type { FileRefKind, ThreadEntryResponse } from "@tavcode/shared";
import { appActions, useAppStore } from "../store/useAppStore";
import { inspectEntry, readFile } from "../lib/readFile";
import { fileName, previewEnabled, type ConversationFile } from "../lib/conversationFiles";
import { getPreviewCapabilities, isUnpreviewableName, type PreviewCapabilities } from "../lib/previewPolicy";
import { copyText, isImagePath } from "../lib/format";
import { parseFileRef } from "@tavcode/shared";
import type { OpenGallery } from "./useImagePreview";
import "./conversationFiles.css";

const galleryFiles = new WeakMap<Element, ConversationFile>();
const galleryGroups = new WeakMap<ConversationFile, ConversationFile[]>();
const loadedImages = new WeakMap<ConversationFile, Blob>();
const previewLimit = 64 * 1024 * 1024;
const report = (err: unknown) => appActions.toast(err instanceof Error ? err.message : "檔案讀取失敗", "error");

export interface ResolvedFileDevice {
  base: string;
  cwd: string;
  caps: PreviewCapabilities;
  openInOs: ((resolvedPath?: string) => void) | null;
  revealInExplorer: ((resolvedPath?: string) => void) | null;
  openFolderInExplorer: ((resolvedPath?: string) => void) | null;
}

export function resolveFileDevice(file: ConversationFile, isFolder: boolean): ResolvedFileDevice {
  const state = appActions.getState();
  const thread = state.threads.find(t => t.id === file.threadId);
  const base = thread ? (appActions.getPeerBaseUrl(thread.environmentId) ?? undefined) : "offline://device";
  const isOffline = base === "offline://device";
  const desktop = typeof window !== "undefined" ? window.tavcodeDesktop : undefined;
  const cwd = thread ? (thread.worktreePath || thread.cwd) : "";
  const hasLocalDiskPath = Boolean(
    thread && (!file.src || (file.named && !/^(https?:|data:)/i.test(file.path))),
  );
  const caps = getPreviewCapabilities({
    threadEnvId: thread?.environmentId,
    localEnvId: state.localEnvironment?.id,
    hasDesktopBridge: Boolean(desktop),
    isFolder,
    hasLocalDiskPath,
    isOffline,
  });

  const openInOs = caps.canOpenInOs && desktop?.openFile
    ? (resolvedPath?: string) => {
        void desktop.openFile(resolvedPath || file.path, cwd).catch(report);
      }
    : null;
  const revealInExplorer = caps.canRevealInExplorer && desktop?.revealFile
    ? (resolvedPath?: string) => {
        void desktop.revealFile(resolvedPath || file.path, cwd).catch(report);
      }
    : null;
  const openFolderInExplorer = caps.canOpenFolderInExplorer && desktop?.openFolder
    ? (resolvedPath?: string) => {
        void desktop.openFolder(resolvedPath || file.path, cwd || undefined).catch(report);
      }
    : null;

  return {
    base: base ?? "",
    cwd,
    caps,
    openInOs,
    revealInExplorer,
    openFolderInExplorer,
  };
}

export async function download(file: ConversationFile, cached?: Blob, isFolderOverride?: boolean) {
  const isFolder = isFolderOverride ?? (file.kind === "folder" && !file.subpath);
  const { base, caps } = resolveFileDevice(file, isFolder);
  if (!caps.canDownload) return;
  const name = fileName(file);
  const notice = appActions.runningToast(`正在下載 ${name}…`);
  try {
    const blob = cached ?? loadedImages.get(file) ?? await readFile(file, base || undefined, undefined, Infinity,
      percent => notice.update(`正在下載 ${name}… ${percent}%`));
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = name;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    notice.finish(`已下載 ${name}`, "success");
  } catch (err) {
    notice.finish(`下載失敗：${err instanceof Error ? err.message : String(err)}`, "error");
  }
}

export function useEntryInspect(file: ConversationFile, load = true) {
  useAppStore();
  const base = resolveFileDevice(file, file.kind === "folder" && !file.subpath).base;
  const { threadId, eventId, path, subpath, src } = file;
  const requestKey = JSON.stringify([base, threadId, eventId ?? "", path, subpath ?? ""]);
  const [result, setResult] = useState<{ key: string; entry?: ThreadEntryResponse; error?: string; loading: boolean }>({
    key: requestKey,
    loading: load && !src,
  });
  useEffect(() => {
    if (!load || src) {
      setResult({ key: requestKey, loading: false });
      return;
    }
    const request = new AbortController();
    setResult({ key: requestKey, loading: true });
    inspectEntry({ threadId, eventId, path, subpath }, base || undefined, request.signal)
      .then(entry => {
        if (!request.signal.aborted) setResult({ key: requestKey, entry, loading: false });
      })
      .catch(err => {
        if (!request.signal.aborted) setResult({ key: requestKey, error: err instanceof Error ? err.message : String(err), loading: false });
      });
    return () => { request.abort(); };
  }, [requestKey, base, threadId, eventId, path, subpath, src, load]);
  if (!load || src) return { entry: undefined, error: undefined, loading: false };
  if (result.key !== requestKey) return { entry: undefined, error: undefined, loading: true };
  return { entry: result.entry, error: result.error, loading: result.loading };
}

export function useFileBlob(file: ConversationFile, limit: number, load = true) {
  useAppStore();
  const base = resolveFileDevice(file, false).base;
  const { threadId, eventId, path, subpath, src } = file;
  const requestKey = JSON.stringify([base, threadId, eventId ?? "", path, subpath ?? "", src ?? "", limit]);
  const [result, setResult] = useState<{ key: string; blob?: Blob; url?: string; error?: string; percent?: number }>({ key: requestKey });
  useEffect(() => {
    if (!load) {
      setResult({ key: requestKey });
      return;
    }
    const request = new AbortController();
    let url = "";
    setResult({ key: requestKey });
    readFile({ threadId, eventId, path, subpath, src }, base || undefined, request.signal, limit, percent => {
      if (!request.signal.aborted) setResult({ key: requestKey, percent });
    }).then(blob => {
      if (request.signal.aborted) return;
      url = URL.createObjectURL(blob);
      setResult({ key: requestKey, blob, url });
    }).catch(err => {
      if (!request.signal.aborted) setResult({ key: requestKey, error: err instanceof Error ? err.message : String(err) });
    });
    return () => { request.abort(); if (url) URL.revokeObjectURL(url); };
  }, [requestKey, base, threadId, eventId, path, subpath, src, limit, load]);
  if (!load || result.key !== requestKey) return {};
  return { blob: result.blob, url: result.url, error: result.error, percent: result.percent };
}

function ImageTile({ file, group }: { file: ConversationFile; group: ConversationFile[] }) {
  const tile = useRef<HTMLButtonElement>(null);
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) {
        setVisible(true);
        observer.disconnect();
      }
    }, { rootMargin: "600px" });
    observer.observe(tile.current!);
    return () => observer.disconnect();
  }, []);
  const { url, blob, error } = useFileBlob(file, previewLimit, visible && !file.src);
  useEffect(() => {
    galleryGroups.set(file, group);
    if (blob) loadedImages.set(file, blob);
    return () => { galleryGroups.delete(file); loadedImages.delete(file); };
  }, [file, group, blob]);
  const src = file.src || url;
  const [broken, setBroken] = useState(false);
  const name = fileName(file);
  return <button type="button" data-file={file.path} ref={node => { tile.current = node; if (node) galleryFiles.set(node, file); }}
    title={file.path} className="image-tile">
    <span className="image-tile-thumb">
      {error || broken ? <span className="image-tile-status">{error || "無法解碼"}</span> :
        src ? <img src={src} alt={name} loading="lazy" decoding="async" onError={() => setBroken(true)} /> :
        <span className="image-tile-status">載入中…</span>}
    </span>
    <span className="image-tile-name">{name}</span>
  </button>;
}

export function FileGallery({ images }: { images: ConversationFile[] }) {
  return <div className="turn-gallery">{images.map((file, i) =>
    <ImageTile key={file.eventId + ":" + file.path + i} file={file} group={images} />)}</div>;
}

function targetFile(target: EventTarget, threadId: string, tree: boolean): ConversationFile | undefined {
  if (!(target instanceof Element)) return;
  const node = target.closest<HTMLElement>("[data-file]");
  if (!node?.dataset.file) return;
  const image = galleryFiles.get(node);
  if (image) return image;
  const eventId = node.closest<HTMLElement>("[data-event-file]")?.dataset.eventFile;
  const kind = node.dataset.refKind as FileRefKind | undefined;
  const inMessage = Boolean(eventId || node.closest("[data-timeline-row-kind]"));
  if (tree || inMessage) {
    return {
      threadId,
      eventId,
      path: node.dataset.file,
      kind,
      line: Number(node.dataset.line) || undefined,
      endLine: Number(node.dataset.endLine) || undefined,
    };
  }
}

export function useFileMenu(threadId: string, _zoom: OpenGallery, tree = false) {
  const [at, setAt] = useState<{ file: ConversationFile; x: number; y: number }>();
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  const suppress = useRef(0);
  const lastOpen = useRef(0);
  const cancel = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };
  useEffect(() => {
    lastOpen.current++;
    setAt(undefined);
    return cancel;
  }, [threadId]);
  useEffect(() => {
    if (!at) return;
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      setAt(undefined);
    };
    window.addEventListener("keydown", escape, true);
    return () => window.removeEventListener("keydown", escape, true);
  }, [at]);

  const isImage = (file: ConversationFile) =>
    Boolean(file.src || file.kind === "image" || parseFileRef(file.path)?.image || isImagePath(file.path));
  const isFolderHint = (file: ConversationFile) =>
    file.kind === "folder" || (!file.src && !file.line && parseFileRef(file.path)?.kind === "folder");

  const open = async (file: ConversationFile) => {
    const request = ++lastOpen.current;
    if (isImage(file)) {
      const group = galleryGroups.get(file) ?? [file];
      const idx = group.indexOf(file);
      appActions.openPreview(file, group, idx >= 0 ? idx : 0);
      return;
    }
    // The path text alone cannot tell a folder from a file, so ask the owning device first.
    let entry: ThreadEntryResponse;
    try {
      entry = await inspectEntry(file, resolveFileDevice(file, false).base || undefined);
    } catch (err) {
      if (request !== lastOpen.current) return;
      if (isFolderHint(file) && !resolveFileDevice(file, true).openFolderInExplorer) return;
      throw err;
    }
    if (request !== lastOpen.current) return;
    if (entry.kind === "directory") {
      // Only the desktop app can open a folder, and only one of its own computer.
      resolveFileDevice(file, true).openFolderInExplorer?.(entry.path);
      return;
    }
    if (entry.isImage || (previewEnabled() && !isUnpreviewableName(entry.name))) {
      appActions.openPreview(file);
      return;
    }
    const dev = resolveFileDevice(file, false);
    if (dev.revealInExplorer) dev.revealInExplorer(entry.path);
    else await download(file, undefined, false);
  };

  const handlers: React.HTMLAttributes<HTMLDivElement> = {
    onClickCapture(e) {
      if (e.target instanceof Element && e.target.closest(".file-backdrop")) return;
      if (Date.now() < suppress.current) { e.stopPropagation(); e.preventDefault(); return; }
      const file = targetFile(e.target, threadId, tree);
      if (file) { e.stopPropagation(); void open(file).catch(report); }
    },
    onContextMenu(e) {
      const file = targetFile(e.target, threadId, tree);
      if (!file) return;
      e.preventDefault();
      if (press.current) suppress.current = Date.now() + 800;
      cancel();
      setAt({ file, x: e.clientX, y: e.clientY });
    },
    onPointerDown(e) {
      cancel();
      const file = targetFile(e.target, threadId, tree);
      if (!file || e.pointerType !== "touch") return;
      const { clientX: x, clientY: y } = e;
      press.current = { x, y, timer: window.setTimeout(() => {
        suppress.current = Date.now() + 800;
        setAt({ file, x, y });
      }, 500) };
    },
    onPointerMove(e) {
      const p = press.current;
      if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > 10) cancel();
    },
    onPointerUp: cancel, onPointerCancel: cancel,
  };

  const file = at?.file;
  const folderHint = file ? isFolderHint(file) : false;
  const dev = file ? resolveFileDevice(file, folderHint) : null;

  const menu = at && file && dev && createPortal(
    <div className="file-backdrop" onClick={e => { if (e.target !== e.currentTarget || Date.now() >= suppress.current) setAt(undefined); }} onContextMenu={e => e.preventDefault()}>
      <div className="file-menu" role="menu" style={{ left: Math.max(8, Math.min(at.x, innerWidth - 220)), top: Math.max(8, Math.min(at.y, innerHeight - 280)) }}>
        {isImage(file) ? (
          <button role="menuitem" onClick={() => void open(file).catch(report)}><PanelRight />預覽圖片</button>
        ) : folderHint ? (
          <button role="menuitem" onClick={() => appActions.openPreview(file)}><PanelRight />預覽資料夾</button>
        ) : (
          previewEnabled() && !isUnpreviewableName(fileName(file)) && <button role="menuitem" onClick={() => appActions.openPreview(file)}><PanelRight />預覽檔案</button>
        )}
        {dev.openInOs && (
          <button role="menuitem" onClick={() => dev.openInOs?.()}><ExternalLink />開啟</button>
        )}
        {dev.revealInExplorer && (
          <button role="menuitem" onClick={() => dev.revealInExplorer?.()}><FolderOpen />在檔案總管中顯示</button>
        )}
        {dev.openFolderInExplorer && (
          <button role="menuitem" onClick={() => dev.openFolderInExplorer?.()}><FolderOpen />在檔案總管中開啟</button>
        )}
        {dev.caps.canDownload && (
          <button role="menuitem" onClick={() => void download(file)}><Download />下載原檔</button>
        )}
        <button role="menuitem" onClick={() => void copyText(file.path).then(ok => appActions.toast(ok ? "已複製" : "複製失敗", ok ? "info" : "error"))}>
          <Copy />{file.src ? "複製檔名" : "複製路徑"}
        </button>
      </div>
    </div>, document.body);
  return { handlers, menu };
}
