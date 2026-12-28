import { bareFilePattern, parseFileRef } from "@tavcode/shared";

const MARKDOWN_FILE_LINK_RE = /\[([^\]\n]+)\]\((file:\/\/\/[^)\s]+)\)/gi;

export function formatInlineFileToken(filePath: string, name?: string): string {
  const trimmed = filePath.trim();
  if (!trimmed) return "";
  if (!/\s/.test(trimmed)) return trimmed;
  const normalized = trimmed.replace(/\\/g, "/").replace(/^\/+/, "");
  const encoded = normalized
    .split("/")
    .map((seg, i) => (i === 0 && /^[a-zA-Z]:$/.test(seg) ? seg : encodeURIComponent(seg)))
    .join("/");
  const label = (name?.trim() || trimmed.split(/[\\/]/).pop() || "file").replace(/[\[\]]/g, "");
  return `[${label}](file:///${encoded})`;
}

const CARET_ANCHOR = "\u200B";

function truncateFileName(name: string, maxChars = 14): string {
  const chars = Array.from(name);
  if (chars.length <= maxChars) return name;
  const dotIdx = name.lastIndexOf(".");
  if (dotIdx > 0 && name.length - dotIdx <= 6) {
    const ext = name.slice(dotIdx);
    const stemChars = Array.from(name.slice(0, dotIdx));
    const keep = Math.max(4, maxChars - Array.from(ext).length - 1);
    return stemChars.slice(0, keep).join("") + "…" + ext;
  }
  return chars.slice(0, maxChars - 1).join("") + "…";
}

function ensureAnchorAfterChip(chip: HTMLElement): Text {
  const next = chip.nextSibling;
  if (next && next.nodeType === Node.TEXT_NODE && (next.textContent?.length ?? 0) > 0) {
    return next as Text;
  }
  const anchor = document.createTextNode(CARET_ANCHOR);
  chip.after(anchor);
  return anchor;
}

export function createFileChipElement(filePath: string, label?: string): HTMLSpanElement {
  const parsed = parseFileRef(filePath, label);
  const displayName = label?.trim() || parsed?.name || filePath.split(/[\\/]/).pop() || "file";
  const ext = parsed?.ext || displayName.split(".").pop()?.toLowerCase() || "";
  const isImage = parsed?.image ?? /^(png|jpe?g|gif|bmp|webp|svg|ico|avif)$/i.test(ext);
  const tag = isImage ? "IMG" : ext.slice(0, 4).toUpperCase() || "FILE";
  const kind = isImage ? "image" : /^(tsx?|jsx?)$/i.test(ext) ? "script" : "file";

  const chip = document.createElement("span");
  chip.className = "message-file composer-file-chip";
  chip.contentEditable = "false";
  chip.dataset.file = filePath;
  chip.dataset.name = displayName;
  chip.dataset.kind = kind;
  chip.title = filePath;

  const badge = document.createElement("b");
  badge.textContent = tag;
  chip.appendChild(badge);

  const labelEl = document.createElement("span");
  labelEl.className = "chip-name";
  labelEl.textContent = truncateFileName(displayName);
  chip.appendChild(labelEl);
  return chip;
}

export function createUploadingChipElement(
  uploadId: string,
  name: string,
  mimeType: string,
  previewUrl?: string,
): HTMLSpanElement {
  const displayName = name.trim() || "file";
  const ext = displayName.split(".").pop()?.toLowerCase() || "";
  const isImage =
    mimeType.startsWith("image/") || /^(png|jpe?g|gif|bmp|webp|svg|ico|avif)$/i.test(ext);
  const tag = isImage ? "IMG" : ext.slice(0, 4).toUpperCase() || "FILE";
  const kind = isImage ? "image" : /^(tsx?|jsx?)$/i.test(ext) ? "script" : "file";

  const chip = document.createElement("span");
  chip.className = "message-file composer-file-chip";
  chip.contentEditable = "false";
  chip.dataset.uploadId = uploadId;
  chip.dataset.uploading = "true";
  chip.dataset.name = displayName;
  chip.dataset.kind = kind;
  if (previewUrl) chip.dataset.previewUrl = previewUrl;
  chip.title = `上傳中：${displayName}`;
  chip.style.setProperty("--upload-progress", "0%");

  if (isImage && previewUrl) {
    const thumb = document.createElement("img");
    thumb.className = "chip-thumb";
    thumb.src = previewUrl;
    thumb.alt = displayName;
    chip.appendChild(thumb);
  } else {
    const badge = document.createElement("b");
    badge.textContent = tag;
    chip.appendChild(badge);
  }

  const labelEl = document.createElement("span");
  labelEl.className = "chip-name";
  labelEl.textContent = truncateFileName(displayName);
  chip.appendChild(labelEl);

  const prog = document.createElement("span");
  prog.className = "chip-progress";
  prog.textContent = "0%";
  chip.appendChild(prog);
  return chip;
}

export function updateUploadingChipProgress(
  root: HTMLElement,
  uploadId: string,
  percent: number,
): void {
  const chip = root.querySelector<HTMLElement>(`[data-upload-id="${CSS.escape(uploadId)}"]`);
  if (!chip) return;
  const clamped = Math.max(0, Math.min(100, Math.round(percent)));
  chip.style.setProperty("--upload-progress", `${clamped}%`);
  const prog = chip.querySelector<HTMLElement>(".chip-progress");
  if (prog) prog.textContent = `${clamped}%`;
}

export function finalizeUploadingChip(
  root: HTMLElement,
  uploadId: string,
  filePath: string,
  label?: string,
): boolean {
  const chip = root.querySelector<HTMLElement>(`[data-upload-id="${CSS.escape(uploadId)}"]`);
  if (!chip) return false;
  const replacement = createFileChipElement(filePath, label || chip.dataset.name);
  chip.replaceWith(replacement);
  const anchor = ensureAnchorAfterChip(replacement);
  if (document.activeElement === root) {
    const sel = window.getSelection();
    if (sel && sel.rangeCount > 0) {
      const r = sel.getRangeAt(0);
      if (!root.contains(r.commonAncestorContainer) || r.startContainer === root) {
        const nextRange = document.createRange();
        nextRange.setStart(anchor, anchor.length);
        nextRange.collapse(true);
        sel.removeAllRanges();
        sel.addRange(nextRange);
      }
    }
  }
  return true;
}

export function removeUploadingChip(root: HTMLElement, uploadId: string): void {
  const chip = root.querySelector<HTMLElement>(`[data-upload-id="${CSS.escape(uploadId)}"]`);
  chip?.remove();
}

function serializeNode(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? "").replace(/\u200B/g, "").replace(/\u00A0/g, " ");
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as HTMLElement;
  if (el.dataset.file) {
    return formatInlineFileToken(el.dataset.file, el.dataset.name);
  }
  if (el.dataset.uploadId) return "";
  if (el.tagName === "BR") return "\n";

  let out = "";
  const children = Array.from(el.childNodes);
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    const isBlock =
      child.nodeType === Node.ELEMENT_NODE &&
      (child.nodeName === "DIV" || child.nodeName === "P");
    if (isBlock && i > 0 && !out.endsWith("\n")) {
      out += "\n";
    }
    const piece = serializeNode(child);
    // Chrome represents an empty block line as <div><br></div>
    if (isBlock && piece === "\n") {
      out += "\n";
    } else {
      out += piece;
    }
  }
  return out;
}

export function serializeComposerDom(root: HTMLElement): string {
  let out = serializeNode(root);
  // Strip a single trailing sentinel <br> that browsers keep in empty contenteditable
  if (out === "\n" && root.childNodes.length === 1 && root.firstChild?.nodeName === "BR") {
    return "";
  }
  if (out.endsWith("\n") && root.lastChild?.nodeName === "BR") {
    out = out.slice(0, -1);
  }
  return out;
}

function appendPlainTextWithBreaks(container: DocumentFragment, text: string) {
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    if (i > 0) container.appendChild(document.createElement("br"));
    if (lines[i]) container.appendChild(document.createTextNode(lines[i]));
  }
}

interface InlineMatch {
  start: number;
  end: number;
  filePath: string;
  label?: string;
}

function findInlineFileRefs(value: string): InlineMatch[] {
  const matches: InlineMatch[] = [];
  const mdRe = new RegExp(MARKDOWN_FILE_LINK_RE.source, "gi");
  for (const m of value.matchAll(mdRe)) {
    const start = m.index ?? 0;
    const parsed = parseFileRef(m[2], m[1]);
    if (parsed) {
      matches.push({ start, end: start + m[0].length, filePath: parsed.path, label: m[1] });
    }
  }
  const bareRe = new RegExp(bareFilePattern.source, "gi");
  for (const m of value.matchAll(bareRe)) {
    const start = m.index ?? 0;
    const end = start + m[0].length;
    if (matches.some((prev) => start < prev.end && end > prev.start)) continue;
    const parsed = parseFileRef(m[0]);
    if (parsed) {
      matches.push({ start, end, filePath: m[0], label: parsed.name });
    }
  }
  matches.sort((a, b) => a.start - b.start);
  return matches;
}

export function hydrateComposerDom(root: HTMLElement, value: string): void {
  const frag = document.createDocumentFragment();
  if (value) {
    const matches = findInlineFileRefs(value);
    let cursor = 0;
    for (const m of matches) {
      if (m.start > cursor) {
        appendPlainTextWithBreaks(frag, value.slice(cursor, m.start));
      }
      frag.appendChild(createFileChipElement(m.filePath, m.label));
      cursor = m.end;
    }
    if (cursor < value.length) {
      appendPlainTextWithBreaks(frag, value.slice(cursor));
    } else if (matches.length > 0) {
      frag.appendChild(document.createTextNode(CARET_ANCHOR));
    }
  }
  root.replaceChildren(frag);
}

export function getCaretTextOffset(root: HTMLElement): number {
  const sel = window.getSelection();
  if (!sel || sel.rangeCount === 0) return serializeComposerDom(root).length;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.endContainer)) return serializeComposerDom(root).length;

  const pre = document.createRange();
  pre.setStart(root, 0);
  pre.setEnd(range.endContainer, range.endOffset);
  const temp = document.createElement("div");
  temp.appendChild(pre.cloneContents());
  return serializeNode(temp).length;
}

export function setCaretAtEnd(root: HTMLElement): void {
  const last = root.lastChild;
  if (last && last.nodeType === Node.ELEMENT_NODE) {
    const el = last as HTMLElement;
    if (el.dataset.file || el.dataset.uploadId) {
      const anchor = ensureAnchorAfterChip(el);
      const range = document.createRange();
      range.setStart(anchor, anchor.length);
      range.collapse(true);
      const sel = window.getSelection();
      if (sel) {
        sel.removeAllRanges();
        sel.addRange(range);
      }
      return;
    }
  }
  const range = document.createRange();
  range.selectNodeContents(root);
  range.collapse(false);
  const sel = window.getSelection();
  if (sel) {
    sel.removeAllRanges();
    sel.addRange(range);
  }
}

export function setCaretTextOffset(root: HTMLElement, targetOffset: number): void {
  let remaining = targetOffset;
  const walk = (node: Node): { container: Node; offset: number } | null => {
    if (node.nodeType === Node.TEXT_NODE) {
      const len = (node.textContent ?? "").replace(/\u200B/g, "").length;
      if (remaining <= len) return { container: node, offset: remaining };
      remaining -= len;
      return null;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return null;
    const el = node as HTMLElement;
    if (el.dataset.file) {
      const len = formatInlineFileToken(el.dataset.file, el.dataset.name).length;
      if (remaining <= len) {
        const parent = el.parentNode;
        if (!parent) return null;
        const idx = Array.from(parent.childNodes).indexOf(el);
        return { container: parent, offset: remaining === 0 ? idx : idx + 1 };
      }
      remaining -= len;
      return null;
    }
    if (el.tagName === "BR") {
      if (remaining <= 1) {
        const parent = el.parentNode;
        if (!parent) return null;
        const idx = Array.from(parent.childNodes).indexOf(el);
        return { container: parent, offset: remaining === 0 ? idx : idx + 1 };
      }
      remaining -= 1;
      return null;
    }
    for (const child of Array.from(el.childNodes)) {
      const found = walk(child);
      if (found) return found;
    }
    return null;
  };

  const pos = walk(root);
  const sel = window.getSelection();
  if (!sel) return;
  const range = document.createRange();
  if (pos) {
    range.setStart(pos.container, pos.offset);
    range.collapse(true);
  } else {
    range.selectNodeContents(root);
    range.collapse(false);
  }
  sel.removeAllRanges();
  sel.addRange(range);
}

export function insertElementsAtRange(
  root: HTMLElement,
  savedRange: Range | null,
  elements: HTMLElement[],
): void {
  if (elements.length === 0) return;

  let range: Range;
  if (savedRange && root.contains(savedRange.commonAncestorContainer)) {
    range = savedRange.cloneRange();
  } else {
    range = document.createRange();
    range.selectNodeContents(root);
    range.collapse(false);
  }

  range.deleteContents();

  const preRange = document.createRange();
  preRange.setStart(root, 0);
  preRange.setEnd(range.startContainer, range.startOffset);
  const preDiv = document.createElement("div");
  preDiv.appendChild(preRange.cloneContents());
  const beforeText = serializeNode(preDiv);
  const needsLeadingSpace = beforeText.length > 0 && !/[\s\n]$/.test(beforeText);

  const frag = document.createDocumentFragment();
  if (needsLeadingSpace) frag.appendChild(document.createTextNode(" "));

  let lastAnchor: Text | null = null;
  for (const el of elements) {
    frag.appendChild(el);
    lastAnchor = document.createTextNode("\u00A0" + CARET_ANCHOR);
    frag.appendChild(lastAnchor);
  }

  range.insertNode(frag);

  if (lastAnchor) {
    const nextRange = document.createRange();
    nextRange.setStart(lastAnchor, lastAnchor.length);
    nextRange.collapse(true);
    const sel = window.getSelection();
    if (sel) {
      sel.removeAllRanges();
      sel.addRange(nextRange);
    }
  }
}

export function insertFileChipsAtRange(
  root: HTMLElement,
  savedRange: Range | null,
  items: Array<{ path: string; name?: string }>,
): void {
  insertElementsAtRange(
    root,
    savedRange,
    items.map((item) => createFileChipElement(item.path, item.name)),
  );
}
