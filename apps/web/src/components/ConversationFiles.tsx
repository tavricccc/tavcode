import React, { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Copy, Download, FolderOpen, PanelRight } from "lucide-react";
import { appActions, useAppStore } from "../store/useAppStore";
import { readFile } from "../lib/readFile";
import { fileName, previewEnabled, type ConversationFile } from "../lib/conversationFiles";
import { copyText, isImagePath } from "../lib/format";
import { parseFileRef } from "@tavcode/shared";
import type { OpenGallery } from "./useImagePreview";
import "./conversationFiles.css";

const galleryFiles = new WeakMap<Element, ConversationFile>();
const galleryGroups = new WeakMap<ConversationFile, ConversationFile[]>();
const loadedImages = new WeakMap<ConversationFile, Blob>();
const previewLimit = 64 * 1024 * 1024;
const report = (err: unknown) => appActions.toast(err instanceof Error ? err.message : "檔案讀取失敗", "error");

function device(file: ConversationFile) {
  const state = appActions.getState();
  const thread = state.threads.find(t => t.id === file.threadId);
  const local = thread && thread.environmentId === state.localEnvironment?.id && window.tavcodeDesktop;
  return { base: thread ? appActions.getPeerBaseUrl(thread.environmentId) : "offline://device",
    reveal: local && !file.src ? () => local.revealFile(file.path, thread.worktreePath || thread.cwd).catch(report) : null };
}

export async function download(file: ConversationFile, cached?: Blob) {
  try {
    const blob = cached ?? loadedImages.get(file) ?? await readFile(file, device(file).base);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = fileName(file);
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
  } catch (err) { report(err); }
}

export function useFileBlob(file: ConversationFile, limit: number, load = true) {
  useAppStore();
  const base = device(file).base;
  const [result, setResult] = useState<{ blob?: Blob; url?: string; error?: string }>({});
  const { threadId, eventId, path, src } = file;
  useEffect(() => {
    if (!load) return;
    const request = new AbortController();
    let url = "";
    setResult({});
    readFile({ threadId, eventId, path, src }, base, request.signal, limit).then(blob => {
      if (request.signal.aborted) return;
      url = URL.createObjectURL(blob);
      setResult({ blob, url });
    }).catch(err => {
      if (!request.signal.aborted) setResult({ error: String(err.message) });
    });
    return () => { request.abort(); if (url) URL.revokeObjectURL(url); };
  }, [base, threadId, eventId, path, src, limit, load]);
  return result;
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

function targetFile(target: EventTarget, threadId: string, tree: boolean) {
  if (!(target instanceof Element)) return;
  const node = target.closest<HTMLElement>("[data-file]");
  if (!node?.dataset.file) return;
  const image = galleryFiles.get(node);
  if (image) return image;
  const eventId = node.closest<HTMLElement>("[data-event-file]")?.dataset.eventFile;
  if (tree || eventId) return { threadId, eventId, path: node.dataset.file,
    line: Number(node.dataset.line) || undefined, endLine: Number(node.dataset.endLine) || undefined };
}

export function useFileMenu(threadId: string, zoom: OpenGallery, tree = false) {
  const [at, setAt] = useState<{file: ConversationFile; x: number; y: number}>();
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  const suppress = useRef(0);
  const cancel = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };
  useEffect(() => {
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
  const image = (file: ConversationFile) => file.src || parseFileRef(file.path)?.image || isImagePath(file.path);
  const open = async (file: ConversationFile) => {
    if (image(file)) {
      const group = galleryGroups.get(file) ?? [file];
      const idx = group.indexOf(file);
      appActions.openPreview(file, group, idx >= 0 ? idx : 0);
    } else if (previewEnabled()) appActions.openPreview(file);
    else {
      const { reveal } = device(file);
      if (reveal) await reveal();
      else await download(file);
    }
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
  const reveal = file && device(file).reveal;
  const menu = at && file && createPortal(
    <div className="file-backdrop" onClick={e => { if (e.target !== e.currentTarget || Date.now() >= suppress.current) setAt(undefined); }} onContextMenu={e => e.preventDefault()}>
      <div className="file-menu" role="menu" style={{ left: Math.max(8, Math.min(at.x, innerWidth - 210)), top: Math.max(8, Math.min(at.y, innerHeight - 252)) }}>
        {image(file) ? (
          <button role="menuitem" onClick={() => void open(file).catch(report)}><PanelRight/>預覽圖片</button>
        ) : (
          previewEnabled() && <button role="menuitem" onClick={() => appActions.openPreview(file)}><PanelRight/>預覽檔案</button>
        )}
        <button role="menuitem" onClick={() => void download(file)}><Download/>下載原檔</button>
        <button role="menuitem" onClick={() => void copyText(file.path).then(ok => appActions.toast(ok ? "已複製" : "複製失敗", ok ? "info" : "error"))}><Copy/>{file.src ? "複製檔名" : "複製路徑"}</button>
        {reveal && <button role="menuitem" onClick={reveal}><FolderOpen/>在檔案總管顯示</button>}
      </div>
    </div>, document.body);
  return { handlers, menu };
}
