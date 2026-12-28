import { useCallback, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { usePresence } from "../lib/usePresence";
import { appActions } from "../store/useAppStore";

export function useImagePreview() {
  const [zoomed, setZoomed] = useState<{ src: string; alt: string } | null>(null);
  const [shown, setShown] = useState(zoomed);
  const { mounted, exiting } = usePresence(Boolean(zoomed), 180);
  const ownedUrl = mounted && shown?.src.startsWith("blob:") ? shown.src : "";
  useEffect(() => () => { if (ownedUrl) URL.revokeObjectURL(ownedUrl); }, [ownedUrl]);
  const openZoom = useCallback((src: string, alt: string) => {
    setShown({ src, alt });
    setZoomed({ src, alt });
  }, []);
  useEffect(() => {
    if (!zoomed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setZoomed(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [zoomed]);
  const preview = mounted && shown && createPortal(
        <div className="veil lightbox-veil" data-state={exiting ? "exiting" : "open"} onMouseDown={(e) => e.target === e.currentTarget && setZoomed(null)}>
          <div className="lightbox" role="dialog" aria-label={shown.alt || "圖片預覽"}>
            <button type="button" className="lightbox-close" title="關閉" onClick={() => setZoomed(null)}>
              <X />
            </button>
            <img src={shown.src} alt={shown.alt} onError={() => {
              setZoomed(null);
              appActions.toast("無法載入圖片", "error");
            }} />
            <figcaption>{shown.alt} { /^(blob:|data:)/.test(shown.src) &&
              <a href={shown.src} download={shown.alt || "image"} className="underline">下載原圖</a>}</figcaption>
          </div>
        </div>,
    document.body,
  );
  return { openZoom, preview };
}
