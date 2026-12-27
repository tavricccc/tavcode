import { Quote } from "lucide-react";
import { useEffect, useState, type RefObject } from "react";
import { createPortal } from "react-dom";

function nearby(node: Node, offset: number, before: boolean) {
  if (node.nodeType !== Node.TEXT_NODE) return "";
  const text = node.textContent ?? "";
  // Keep context local to the selected text, never include adjacent controls.
  return before
    ? Array.from(text.slice(Math.max(0, offset - 18), offset)).slice(-8).join("").trimStart()
    : Array.from(text.slice(offset, offset + 18)).slice(0, 8).join("").trimEnd();
}

export function QuoteSelection({ editor, insert }: {
  editor: RefObject<HTMLTextAreaElement | null>;
  insert: (quote: string) => void;
}) {
  const [anchor, setAnchor] = useState<{ left: number; top: number; quote: string } | null>(null);
  useEffect(() => {
    const stream = editor.current?.closest(".reading")?.querySelector(".stream");
    if (!stream) return;
    const hide = () => setAnchor(null);
    const update = () => {
      const selection = window.getSelection();
      if (!selection?.rangeCount || selection.isCollapsed) return hide();
      const range = selection.getRangeAt(0);
      if (!stream.contains(range.commonAncestorContainer)) return hide();
      const selected = selection.toString().trim();
      if (!selected) return hide();
      const start = nearby(range.startContainer, range.startOffset, true);
      const end = nearby(range.endContainer, range.endOffset, false);
      const rect = range.getClientRects()[0];
      if (!rect) return hide();
      setAnchor({
        left: Math.max(6, Math.min(innerWidth - 88, rect.left + rect.width / 2 - 38)),
        top: rect.top > 46 ? rect.top - 42 : rect.bottom + 6,
        quote: (start + "「" + selected + "」" + end).replace(/^/gm, "> "),
      });
    };
    document.addEventListener("selectionchange", update);
    document.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    return () => {
      document.removeEventListener("selectionchange", update);
      document.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
    };
  }, [editor]);

  return anchor && createPortal(
    <button type="button" className="quote-selection" style={{ top: anchor.top, left: anchor.left }}
      onMouseDown={e => e.preventDefault()}
      onClick={() => {
        insert(anchor.quote);
        setAnchor(null);
        window.getSelection()?.removeAllRanges();
      }}>
      <Quote size={14} />引用
    </button>, document.body,
  );
}
