import { ZoomImage, type ImageControls } from "./ZoomImage";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronLeft, ChevronRight, Download, ExternalLink, FolderOpen, X, ZoomIn, ZoomOut } from "lucide-react";
import { getPreviewCapabilities } from "../lib/previewPolicy";
import { usePresence } from "../lib/usePresence";
import { appActions, useAppStore } from "../store/useAppStore";

export type Slide = {
  alt: string;
  src: string | ((signal: AbortSignal) => Promise<Blob>);
  environmentId?: string;
  localPath?: string;
  cwd?: string;
};
type Gallery = { slides: Slide[]; index: number };
export type OpenGallery = (slides: Slide[], index: number) => void;

function useSlideSrc(slide?: Slide) {
  const [loaded, setLoaded] = useState<{ slide: Slide; url: string }>();
  const [attempt, retry] = useState(0);
  const [error, setError] = useState("");
  useEffect(() => {
    setLoaded(undefined);
    setError("");
    if (!slide || typeof slide.src === "string") return;
    const controller = new AbortController();
    let owned = "";
    slide.src(controller.signal).then(blob => {
      if (!controller.signal.aborted) setLoaded({ slide, url: owned = URL.createObjectURL(blob) });
    }).catch(err => {
      if (!controller.signal.aborted) setError(err.message || "載入圖片失敗");
    });
    return () => {
      controller.abort();
      if (owned) URL.revokeObjectURL(owned);
    };
  }, [slide, attempt]);
  const src = slide ? (typeof slide.src === "string" ? slide.src : loaded?.slide === slide ? loaded.url : "") : "";
  return { src, error, setError, retry };
}

export function useImagePreview(onCloseAt?: (index: number) => void) {
  const { localEnvironment } = useAppStore();
  const [open, setOpen] = useState(false);
  const [gallery, setGallery] = useState<Gallery>();
  const [expanded, setExpanded] = useState(false);
  const { mounted, exiting } = usePresence(open, 180);
  const closeButton = useRef<HTMLButtonElement>(null);
  const controls = useRef<ImageControls>(null);
  const touch = useRef<{ x: number; y: number } | null>(null);
  const openGallery: OpenGallery = useCallback((slides, index) => {
    if (!slides.length) return;
    setGallery({ slides, index: Math.min(slides.length - 1, Math.max(0, index)) });
    setExpanded(false);
    setOpen(true);
  }, []);
  const openZoom = useCallback((src: string, alt: string, meta?: Pick<Slide, "environmentId" | "localPath" | "cwd">) =>
    openGallery([{ src, alt, ...meta }], 0), [openGallery]);
  const move = useCallback((step: number) => {
    setExpanded(false);
    setGallery(g => g && ({ ...g, index: (g.index + step + g.slides.length) % g.slides.length }));
  }, []);
  useEffect(() => {
    if (!open && !mounted && gallery) {
      setGallery(undefined);
      onCloseAt?.(gallery.index);
    }
  }, [open, mounted, gallery, onCloseAt]);
  useEffect(() => {
    if (!open || !mounted) return;
    const previous = document.activeElement;
    closeButton.current?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === "Tab") {
        const items = closeButton.current?.closest(".lightbox")?.querySelectorAll<HTMLElement>("button:not(:disabled),a[href]");
        if (items?.length) {
          const i = Array.from(items).indexOf(document.activeElement as HTMLElement);
          items[(i + (e.shiftKey ? -1 : 1) + items.length) % items.length].focus();
        }
      } else if (e.key === "+" || e.key === "=") controls.current?.zoomIn();
      else if (e.key === "-") controls.current?.zoomOut();
      else if (e.key === "0") controls.current?.resetTransform();
      else if (e.key === "Escape") setOpen(false);
      else if (e.key === "ArrowLeft" && (gallery?.slides.length ?? 0) > 1) move(-1);
      else if (e.key === "ArrowRight" && (gallery?.slides.length ?? 0) > 1) move(1);
      else return;
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      if (previous instanceof HTMLElement) previous.focus({ preventScroll: true });
    };
  }, [open, mounted, move, gallery?.slides.length]);
  const slide = gallery?.slides[gallery.index];
  const { src, error, setError, retry } = useSlideSrc(slide);

  const desktop = typeof window !== "undefined" ? window.tavcodeDesktop : undefined;
  const caps = getPreviewCapabilities({
    threadEnvId: slide?.environmentId ?? localEnvironment?.id,
    localEnvId: localEnvironment?.id,
    hasDesktopBridge: Boolean(desktop),
    isFolder: false,
    hasLocalDiskPath: Boolean(slide?.localPath),
    isOffline: false,
  });
  const canDownload = Boolean(caps.canDownload && src && /^(blob:|data:)/.test(src));
  const report = (err: unknown) => appActions.toast(err instanceof Error ? err.message : "操作失敗", "error");

  const preview = mounted && gallery && slide && createPortal(
    <div className="veil lightbox-veil" data-state={exiting ? "exiting" : "open"}
      onMouseDown={e => { if (e.target === e.currentTarget) setOpen(false); }}>
      <div className="lightbox" role="dialog" aria-modal="true" aria-label={slide.alt || "圖片預覽"}
        onTouchStart={e => {
          const point = e.touches[0];
          touch.current = !expanded && e.touches.length === 1 ? { x: point.clientX, y: point.clientY } : null;
        }}
        onTouchCancel={() => { touch.current = null; }}
        onTouchEnd={e => {
          const start = touch.current;
          touch.current = null;
          if (!start || gallery.slides.length < 2) return;
          const end = e.changedTouches[0];
          const dx = end.clientX - start.x;
          if (Math.abs(dx) > Math.max(48, Math.abs(end.clientY - start.y) * 1.5)) move(dx > 0 ? -1 : 1);
        }}>
        <nav aria-label="圖片操作">
          {gallery.slides.length > 1 && <>
            <button type="button" title="上一張" onClick={() => move(-1)}><ChevronLeft /></button>
            <span aria-live="polite">{gallery.index + 1} / {gallery.slides.length}</span>
            <button type="button" title="下一張" onClick={() => move(1)}><ChevronRight /></button>
          </>}
          <button type="button" title={expanded ? "符合視窗" : "放大"} onClick={() => controls.current?.centerView(expanded ? 1 : 2.5)}>
            {expanded ? <ZoomOut /> : <ZoomIn />}
          </button>
          {caps.canOpenInOs && slide.localPath && desktop?.openFile && (
            <button
              type="button"
              title="開啟"
              aria-label="開啟"
              onClick={() => void desktop.openFile(slide.localPath!, slide.cwd || slide.localPath!).catch(report)}
            >
              <ExternalLink />
            </button>
          )}
          {caps.canRevealInExplorer && slide.localPath && desktop?.revealFile && (
            <button
              type="button"
              title="在檔案總管中顯示"
              aria-label="在檔案總管中顯示"
              onClick={() => void desktop.revealFile(slide.localPath!, slide.cwd || slide.localPath!).catch(report)}
            >
              <FolderOpen />
            </button>
          )}
          {canDownload && (
            <a className="lightbox-nav-btn" href={src} download={slide.alt || "image"} title="下載原圖" aria-label="下載原圖">
              <Download />
            </a>
          )}
          <button ref={closeButton} type="button" title="關閉" aria-label="關閉" onClick={() => setOpen(false)}><X /></button>
        </nav>
        <div className="lightbox-image">
          {error ? <div role="alert">{error} <button type="button" onClick={() => retry(n => n + 1)}>重試</button></div>
            : (!src ? <span role="status">載入圖片…</span> :
            <ZoomImage key={gallery.index + ":" + src} src={src} alt={slide.alt} controls={controls} onZoom={setExpanded} onError={() => setError("無法載入圖片")} />)}
        </div>
        {slide.alt && (
          <figcaption>
            <span className="truncate" title={slide.alt}>{slide.alt}</span>
          </figcaption>
        )}
      </div>
    </div>, document.body);
  return { openZoom, openGallery, preview };
}
