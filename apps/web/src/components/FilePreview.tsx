import { useImagePreview } from "./useImagePreview";
import { readFile } from "../lib/readFile";
import { Source } from "./Source";
import { ZoomImage, type ImageControls } from "./ZoomImage";
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  FileCode2,
  Folder,
  FolderOpen,
  Image as ImageIcon,
  X,
  Maximize2,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import type { ThreadEntryItem, ThreadEntryResponse } from "@tavcode/shared";
import { fileName, type ConversationFile } from "../lib/conversationFiles";
import { unsupportedPreviewHint } from "../lib/previewPolicy";
import { renderMarkdown } from "../lib/markdown";
import { copyText, isMarkdownPath } from "../lib/format";
import { appActions } from "../store/useAppStore";
import { download, resolveFileDevice, useEntryInspect, useFileBlob } from "./ConversationFiles";

function formatFileSize(bytes?: number): string {
  if (bytes === undefined || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}

function Pdf({ blob, hint }: { blob: Blob; hint: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [doc, setDoc] = useState<PDFDocumentProxy>();
  const [page, setPage] = useState(1);
  const [error, setError] = useState("");
  useEffect(() => {
    let disposed = false;
    let destroy: (() => void) | undefined;
    void (async () => {
      const pdf = await import("pdfjs-dist/legacy/build/pdf.mjs");
      pdf.GlobalWorkerOptions.workerSrc = (await import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url")).default;
      const data = await blob.arrayBuffer();
      if (disposed) return;
      const task = pdf.getDocument({ data, maxImageSize: 24000000 });
      destroy = () => void task.destroy();
      task.onPassword = () => setError(`加密 PDF 無法直接預覽，${hint}`);
      const result = await task.promise;
      if (!disposed) setDoc(result);
    })().catch(err => { if (!disposed) setError(String(err)); });
    return () => { disposed = true; destroy?.(); };
  }, [blob, hint]);
  useEffect(() => {
    if (!doc) return;
    let disposed = false;
    let cancel: (() => void) | undefined;
    void doc.getPage(page).then(p => {
      const target = canvas.current;
      if (!target || disposed) return;
      const { width, height } = p.getViewport({ scale: 1 });
      const viewport = p.getViewport({ scale: Math.min(1600 / width, 3200 / height) });
      target.width = viewport.width;
      target.height = viewport.height;
      const task = p.render({ canvas: target, viewport });
      cancel = () => task.cancel();
      return task.promise;
    }).catch(err => { if (!disposed) setError(String(err)); });
    return () => { disposed = true; cancel?.(); };
  }, [doc, page]);
  if (error) return <p>{error}</p>;
  if (!doc) return <p>載入 PDF…</p>;
  return <><nav>
    <button title="上一頁" disabled={page <= 1} onClick={() => setPage(page - 1)}><ChevronLeft /></button>
    {page} / {doc.numPages}
    <button title="下一頁" disabled={page >= doc.numPages} onClick={() => setPage(page + 1)}><ChevronRight /></button>
  </nav><canvas ref={canvas} /></>;
}

function staticHtml(text: string) {
  const template = document.createElement("template");
  template.innerHTML = text;
  template.content.querySelectorAll("script, iframe, object, embed, meta, base, link, form").forEach(node => node.remove());
  template.content.querySelectorAll("*").forEach(node => {
    for (const attr of Array.from(node.attributes)) {
      const name = attr.name.toLowerCase();
      const val = attr.value.trim().toLowerCase();
      if (name.startsWith("on") || name === "srcdoc" || /^(javascript|vbscript|data:text\/html):/.test(val)) {
        node.removeAttribute(attr.name);
      }
    }
  });
  template.content.querySelectorAll("a,area").forEach(node => {
    node.removeAttribute("href");
    node.removeAttribute("xlink:href");
  });
  const policy = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
  return `<!doctype html><meta http-equiv="Content-Security-Policy" content="${policy}">${template.innerHTML}`;
}

async function documentContent(
  blob: Blob,
  displayPath: string,
  ext: string,
  source: boolean,
  hint: string,
  line?: number,
  endLine?: number,
) {
  const { archivePreview, delimited } = await import("../lib/documentPreview");
  if (/^(docx|xlsx|pptx|odt|ods|odp|zip|docm|xlsm|pptm)$/.test(ext)) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    return archivePreview(bytes, ext).map((part, i) => <section key={i}><h4>{part.title}</h4>
      {part.rows ? table(part.rows) : <pre>{part.text}</pre>}</section>);
  }
  const bytes = new Uint8Array(await blob.slice(0, 1024 * 1024).arrayBuffer());
  const utf16 = bytes[0] === 255 && bytes[1] === 254 ? "utf-16le" : bytes[0] === 254 && bytes[1] === 255 ? "utf-16be" : "";
  if (!utf16 && bytes.subarray(0, 8192).includes(0)) {
    throw Error(`無法預覽此二進位格式，${hint}`);
  }
  const text = new TextDecoder(utf16 || "utf-8").decode(bytes);
  const raw = <Source text={text} line={line} endLine={endLine} />;
  return <>{blob.size > bytes.length && <p>只顯示前 1 MB</p>}
    {source ? raw : ext === "csv" || ext === "tsv" ? <><p>最多 500 列、100 欄</p>{table(delimited(text, ext === "csv" ? "," : "\t"))}</> :
      isMarkdownPath(displayPath) ? <div className="chat-markdown" dangerouslySetInnerHTML={{ __html: renderMarkdown(text) }} /> :
        /^(html?|xhtml)$/.test(ext) ? <iframe title="靜態 HTML 預覽" sandbox="" referrerPolicy="no-referrer" srcDoc={staticHtml(text)} /> : raw}</>;
}

function table(rows: string[][]) {
  return <table><tbody>{rows.map((row, i) => <tr key={i}>{row.map((cell, j) => <td key={j}>{cell}</td>)}</tr>)}</tbody></table>;
}

function FolderView({
  entry,
  onNavigate,
}: {
  entry: ThreadEntryResponse;
  onNavigate: (subpath: string) => void;
}) {
  const segments = entry.subpath ? entry.subpath.split("/").filter(Boolean) : [];
  const rootName = entry.rootPath.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || entry.rootPath;
  const entries = entry.entries ?? [];

  return (
    <div className="file-preview-folder" data-folder-preview="">
      <div className="file-preview-breadcrumbs" aria-label="資料夾路徑">
        <button
          type="button"
          className="file-preview-crumb"
          disabled={!entry.subpath}
          onClick={() => onNavigate("")}
          title={entry.rootPath}
        >
          {rootName}
        </button>
        {segments.map((seg, i) => {
          const targetSubpath = segments.slice(0, i + 1).join("/");
          const isCurrent = i === segments.length - 1;
          return (
            <React.Fragment key={targetSubpath}>
              <ChevronRight className="file-preview-crumb-sep" />
              <button
                type="button"
                className="file-preview-crumb"
                disabled={isCurrent}
                onClick={() => onNavigate(targetSubpath)}
              >
                {seg}
              </button>
            </React.Fragment>
          );
        })}
      </div>

      {entries.length === 0 ? (
        <div className="file-preview-empty">此資料夾為空</div>
      ) : (
        <div className="file-preview-list" role="list">
          {entries.map((item: ThreadEntryItem) => (
            <button
              key={item.subpath}
              type="button"
              role="listitem"
              className="file-preview-entry"
              data-entry-kind={item.isDirectory ? "directory" : "file"}
              data-entry-subpath={item.subpath}
              title={item.path}
              onClick={() => onNavigate(item.subpath)}
            >
              {item.isDirectory ? (
                <Folder className="file-preview-entry-icon is-folder" />
              ) : item.isImage ? (
                <ImageIcon className="file-preview-entry-icon is-image" />
              ) : (
                <FileCode2 className="file-preview-entry-icon" />
              )}
              <span className="file-preview-entry-name truncate">{item.name}</span>
              {!item.isDirectory && item.size !== undefined && (
                <span className="file-preview-entry-meta">{formatFileSize(item.size)}</span>
              )}
              {item.isDirectory && <ChevronRight className="file-preview-entry-chevron" />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function FilePreview({
  file,
  gallery,
  index,
  onBack,
  onClose,
}: {
  file: ConversationFile;
  gallery?: ConversationFile[];
  index?: number;
  onBack?: () => void;
  onClose?: () => void;
}) {
  const [activeSubpath, setActiveSubpath] = useState(file.subpath ?? "");
  const activeFile = useMemo<ConversationFile>(
    () => (activeSubpath === (file.subpath ?? "")
      ? file
      : { ...file, subpath: activeSubpath, kind: undefined, line: undefined, endLine: undefined }),
    [file, activeSubpath],
  );

  useEffect(() => {
    setActiveSubpath(file.subpath ?? "");
  }, [file.threadId, file.eventId, file.path, file.subpath, file.src]);

  const { entry, error: inspectError, loading: inspectLoading } = useEntryInspect(activeFile, !file.src);
  const ready = Boolean(file.src || (!inspectLoading && entry));
  const isDirectory = Boolean(ready && entry?.kind === "directory");
  const resolvedFile = useMemo<ConversationFile>(
    () => (entry
      ? { ...activeFile, kind: entry.kind === "directory" ? "folder" : entry.isImage ? "image" : "file" }
      : activeFile),
    [activeFile, entry],
  );
  const shouldLoadBlob = Boolean(file.src || (!inspectLoading && entry?.kind === "file"));
  const { url, blob, error: blobError } = useFileBlob(resolvedFile, 64 * 1024 * 1024, shouldLoadBlob);

  const dev = resolveFileDevice(resolvedFile, isDirectory);
  const unsupportedHint = unsupportedPreviewHint(dev.caps);
  const displayPath = entry?.path || activeFile.path;
  const name = entry?.name || fileName(activeFile);
  const dotIdx = name.lastIndexOf(".");
  const ext = dotIdx > 0 ? name.slice(dotIdx + 1).toLowerCase() : "";
  const activeLine = activeSubpath === (file.subpath ?? "") ? file.line : undefined;
  const activeEndLine = activeSubpath === (file.subpath ?? "") ? file.endLine : undefined;

  const [source, setSource] = useState(Boolean(activeLine));
  const [zoomed, setZoomed] = useState(false);
  const toggle = !isDirectory && (isMarkdownPath(displayPath) || /^(html?|xhtml|csv|tsv)$/.test(ext));
  const [body, setBody] = useState<React.ReactNode>();
  const controls = useRef<ImageControls>(null);
  const touch = useRef<{ x: number; y: number } | null>(null);
  const isImage = !isDirectory && Boolean(
    blob?.type.startsWith("image/") || entry?.isImage || file.src?.startsWith("data:image/"),
  );
  const hasGallery = !isDirectory && activeSubpath === (file.subpath ?? "") && Boolean(gallery && gallery.length > 1 && index !== undefined);

  const { openGallery, preview } = useImagePreview(selected => {
    if (hasGallery && selected !== index) appActions.setPreviewIndex(selected);
  });

  const move = useCallback((step: number) => {
    if (!gallery || gallery.length < 2 || index === undefined) return;
    setZoomed(false);
    appActions.setPreviewIndex(index + step);
  }, [gallery, index]);

  useEffect(() => {
    setZoomed(false);
    setSource(Boolean(activeLine));
  }, [file.path, file.eventId, file.src, activeSubpath, activeLine]);

  useEffect(() => {
    if (!hasGallery) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLElement && (e.target.isContentEditable || /^(INPUT|TEXTAREA)$/.test(e.target.tagName))) return;
      if (e.key === "ArrowLeft") move(-1);
      else if (e.key === "ArrowRight") move(1);
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [hasGallery, move]);

  useEffect(() => {
    if (isDirectory || !blob || !url) {
      setBody(undefined);
      return;
    }
    let active = true;
    const fail = () => { if (active) setBody(`無法播放或解碼，${unsupportedHint}`); };
    if (blob.type.startsWith("image/")) {
      setBody(<ZoomImage key={url} src={url} alt={name} controls={controls} onZoom={setZoomed} onError={fail} />);
    } else if (ext === "pdf") setBody(<Pdf key={url} blob={blob} hint={unsupportedHint} />);
    else if (/^(mp4|webm|mov|m4v|ogv)$/.test(ext)) setBody(<video src={url} controls playsInline onError={fail} />);
    else if (/^(mp3|wav|m4a|ogg|opus|aac|flac)$/.test(ext)) setBody(<audio src={url} controls onError={fail} />);
    else void documentContent(blob, displayPath, ext, source, unsupportedHint, activeLine, activeEndLine)
      .then(view => { if (active) setBody(view); })
      .catch(err => { if (active) setBody(String(err.message)); });
    return () => { active = false; };
  }, [isDirectory, url, blob, displayPath, ext, name, source, activeLine, activeEndLine, unsupportedHint]);

  const canGoUp = entry?.parentSubpath !== null && entry?.parentSubpath !== undefined;
  const headerBack = canGoUp
    ? () => setActiveSubpath(entry!.parentSubpath!)
    : onBack;
  const headerBackTitle = canGoUp ? (isDirectory ? "返回上一層" : "返回資料夾") : "返回工作面板";
  const error = inspectError || blobError;

  return (
    <div className="file-preview" data-preview-kind={isDirectory ? "directory" : isImage ? "image" : "file"}>
      {preview}
      <header>
        {headerBack && (
          <button
            type="button"
            className="file-preview-btn"
            title={headerBackTitle}
            aria-label={headerBackTitle}
            onClick={headerBack}
          >
            <ArrowLeft />
          </button>
        )}
        <span className="file-preview-title truncate" title={displayPath}>
          {name}{!isDirectory && activeLine ? ` · L${activeLine}${activeEndLine && activeEndLine > activeLine ? `–${activeEndLine}` : ""}` : ""}
        </span>
        <div className="file-preview-actions">
          {hasGallery && gallery && index !== undefined && (
            <>
              <button type="button" className="file-preview-btn" title="上一張" aria-label="上一張" onClick={() => move(-1)}>
                <ChevronLeft />
              </button>
              <span className="file-preview-counter" aria-live="polite">{index + 1} / {gallery.length}</span>
              <button type="button" className="file-preview-btn" title="下一張" aria-label="下一張" onClick={() => move(1)}>
                <ChevronRight />
              </button>
            </>
          )}
          {isImage && (
            <button
              type="button"
              className="file-preview-btn"
              title={zoomed ? "符合視窗" : "放大"}
              aria-label={zoomed ? "符合視窗" : "放大"}
              onClick={() => controls.current?.centerView(zoomed ? 1 : 2.5)}
            >
              {zoomed ? <ZoomOut /> : <ZoomIn />}
            </button>
          )}
          {isImage && blob && !error && (
            <button type="button" className="file-preview-btn" title="全螢幕檢視" aria-label="全螢幕檢視"
              onClick={() => {
                const images = hasGallery && gallery ? gallery : [resolvedFile];
                const current = hasGallery ? index! : 0;
                openGallery(images.map((item, i) => {
                  const device = resolveFileDevice(item, false);
                  return {
                    alt: fileName(item),
                    src: (signal: AbortSignal) => i === current ? Promise.resolve(blob)
                      : readFile(item, device.base || undefined, signal, 64 * 1024 * 1024),
                    environmentId: appActions.getState().threads.find(t => t.id === item.threadId)?.environmentId,
                    localPath: device.openInOs ? item.path : undefined,
                    cwd: device.cwd,
                  };
                }), current);
              }}>
              <Maximize2 />
            </button>
          )}
          {toggle && (
            <button type="button" className="file-preview-btn" onClick={() => setSource(!source)}>
              {source ? "預覽" : "原始碼"}
            </button>
          )}
          {ready && !error && dev.openInOs && (
            <button
              type="button"
              className="file-preview-btn"
              title="開啟"
              aria-label="開啟"
              onClick={() => dev.openInOs?.(entry?.path)}
            >
              <ExternalLink />
            </button>
          )}
          {ready && !error && dev.revealInExplorer && (
            <button
              type="button"
              className="file-preview-btn"
              title="在檔案總管中顯示"
              aria-label="在檔案總管中顯示"
              onClick={() => dev.revealInExplorer?.(entry?.path)}
            >
              <FolderOpen />
            </button>
          )}
          {ready && !error && dev.openFolderInExplorer && (
            <button
              type="button"
              className="file-preview-btn"
              title="在檔案總管中開啟"
              aria-label="在檔案總管中開啟"
              onClick={() => dev.openFolderInExplorer?.(entry?.path)}
            >
              <FolderOpen />
            </button>
          )}
          {ready && !error && !isDirectory && dev.caps.canDownload && (
            <button
              type="button"
              className="file-preview-btn"
              title="下載原檔"
              aria-label="下載原檔"
              onClick={() => void download(resolvedFile, blob, false)}
            >
              <Download />
            </button>
          )}
          {ready && !file.src && (
            <button
              type="button"
              className="file-preview-btn"
              title="複製路徑"
              aria-label="複製路徑"
              onClick={() => void copyText(displayPath).then(ok => appActions.toast(ok ? "已複製路徑" : "複製失敗", ok ? "info" : "error"))}
            >
              <Copy />
            </button>
          )}
          {onClose && (
            <button type="button" className="file-preview-btn" title="關閉" aria-label="關閉" onClick={onClose}>
              <X />
            </button>
          )}
        </div>
      </header>
      <article
        key={url || displayPath}
        className={isImage ? "is-image" : isDirectory ? "is-folder" : undefined}
        onTouchStart={e => {
          const point = e.touches[0];
          touch.current = isImage && !zoomed && hasGallery && e.touches.length === 1 ? { x: point.clientX, y: point.clientY } : null;
        }}
        onTouchCancel={() => { touch.current = null; }}
        onTouchEnd={e => {
          const start = touch.current;
          touch.current = null;
          if (!start || !hasGallery) return;
          const end = e.changedTouches[0];
          const dx = end.clientX - start.x;
          if (Math.abs(dx) > Math.max(48, Math.abs(end.clientY - start.y) * 1.5)) move(dx > 0 ? -1 : 1);
        }}
      >
        {error ? (
          <div className="file-preview-error" role="alert">{error}</div>
        ) : inspectLoading ? (
          "讀取中…"
        ) : isDirectory && entry ? (
          <FolderView entry={entry} onNavigate={setActiveSubpath} />
        ) : (
          (url && body) || "讀取中…"
        )}
      </article>
    </div>
  );
}
