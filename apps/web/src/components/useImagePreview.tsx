import { useCallback, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { appActions } from "../store/useAppStore";

export function useImagePreview() {
  const [zoomed, setZoomed] = useState<{ src: string; alt: string } | null>(null);
  const openZoom = useCallback((src: string, alt: string) => setZoomed({ src, alt }), []);
  useEffect(() => {
    if (!zoomed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setZoomed(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [zoomed]);
  const preview = zoomed && createPortal(
        <div className="veil lightbox-veil" onMouseDown={(e) => e.target === e.currentTarget && setZoomed(null)}>
          <div className="lightbox" role="dialog" aria-label={zoomed.alt || "圖片預覽"}>
            <button type="button" className="lightbox-close" title="關閉" onClick={() => setZoomed(null)}>
              <X />
            </button>
            <img src={zoomed.src} alt={zoomed.alt} onError={() => {
              setZoomed(null);
              appActions.toast("無法載入圖片", "error");
            }} />
            {zoomed.alt && <figcaption>{zoomed.alt}</figcaption>}
          </div>
        </div>,
    document.body,
  );
  return { openZoom, preview };
}
