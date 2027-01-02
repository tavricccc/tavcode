import { THREAD_ID_REGEX } from "./format.ts";
import { bareFiles, parseFileRef } from "@tavcode/shared";
import { fileIconName } from "./fileIcons.ts";

const MARKDOWN_FILE_LINK_RE = /\[([^\]\n]+)\]\((file:\/\/\/[^)\s]+)\)/gi;

export function formatInlineFileToken(filePath: string, name?: string): string {
  const trimmed = filePath.trim();
  if (!trimmed) return "";
  if (!/[\s%()，。；（）'`]/.test(trimmed) && /\.\w{1,12}$/.test(trimmed)) return trimmed;
  const normalized = trimmed.replace(/\\/g, "/").replace(/^\/+/, "");
  const encoded = normalized
    .split("/")
    .map((seg, i) => (i === 0 && /^[a-zA-Z]:$/.test(seg) ? seg : encodeURIComponent(seg)))
    .join("/").replaceAll("(", "%28").replaceAll(")", "%29");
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

/** Resolve saved images without putting credentials in the DOM. */
export type MediaLoader = (path: string) => Promise<Blob>;

const isImage = (name: string, mimeType = "") =>
  mimeType.startsWith("image/") || /\.(png|jpe?g|gif|bmp|webp|svg|ico|avif)$/i.test(name);

/**
 * Swaps the type icon for the picture once it has decoded. A background image is used
 * because caret measurement clones the editor, and cloned <img> nodes would reload.
 */
const uploadingImages = new WeakMap<HTMLElement, Blob>();
export function uploadingImage(chip: HTMLElement) {
  return uploadingImages.get(chip);
}

async function showThumbnail(chip: HTMLElement, source: Promise<Blob> | Blob) {
  let url = "";
  try {
    const image = new Image();
    url = URL.createObjectURL(await source);
    image.src = url;
    await image.decode();
    const mark = chip.querySelector<HTMLElement>(".chip-mark");
    if (!mark) return;
    const canvas = document.createElement("canvas");
    const scale = 64 / Math.max(image.naturalWidth, image.naturalHeight, 1);
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    const context = canvas.getContext("2d");
    if (!context) return;
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    mark.style.backgroundImage = 'url("' + canvas.toDataURL() + '")';
    mark.dataset.loaded = "";
  } catch (error) {
    // Keep the file icon when the device is offline or decoding fails.
    chip.title = chip.dataset.file || chip.dataset.name || "無法預覽圖片";
    console.warn("無法讀取縮圖", error);
  } finally {
    if (url) URL.revokeObjectURL(url);
  }
}

function buildChip(displayName: string, mimeType = ""): HTMLSpanElement {
  const image = isImage(displayName, mimeType);
  const chip = document.createElement("span");
  chip.className = "composer-file-chip";
  chip.contentEditable = "false";
  chip.dataset.name = displayName;
  chip.dataset.kind = image ? "image" : "file";

  const mark = document.createElement("span");
  mark.className = "chip-mark";
  const icon = document.createElement("i");
  icon.className = "file-icon";
  icon.dataset.icon = image ? "file-image" : fileIconName(displayName);
  mark.append(icon);
  const label = document.createElement("span");
  label.className = "chip-name";
  label.textContent = truncateFileName(displayName, 20);
  chip.append(mark, label);
  return chip;
}

function markSaved(chip: HTMLElement, filePath: string) {
  chip.dataset.file = filePath;
  chip.title = filePath;
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "chip-remove";
  remove.dataset.chipRemove = "";
  remove.tabIndex = -1;
  remove.setAttribute("aria-label", `移除 ${chip.dataset.name}`);
  chip.append(remove);
}

export function createFileChipElement(filePath: string, label?: string, loadMedia?: MediaLoader): HTMLSpanElement {
  const displayName = label?.trim() || parseFileRef(filePath, label)?.name || filePath.split(/[\\/]/).pop() || "file";
  const chip = buildChip(displayName);
  markSaved(chip, filePath);
  if (loadMedia && isImage(filePath)) void showThumbnail(chip, loadMedia(filePath));
  return chip;
}

export function createUploadingChipElement(
  uploadId: string,
  name: string,
  mimeType: string,
  previewFile?: File,
): HTMLSpanElement {
  const displayName = name.trim() || "file";
  const chip = buildChip(displayName, mimeType);
  chip.dataset.uploadId = uploadId;
  chip.dataset.uploading = "true";
  chip.title = `上傳中：${displayName}`;
  if (previewFile) {
    uploadingImages.set(chip, previewFile);
    void showThumbnail(chip, previewFile);
  }
  return chip;
}

const findUploadingChip = (root: HTMLElement, uploadId: string) =>
  root.querySelector<HTMLElement>(`[data-upload-id="${CSS.escape(uploadId)}"]`);

export function updateUploadingChipProgress(root: HTMLElement, uploadId: string, percent: number): void {
  const clamped = Math.max(0, Math.min(100, Math.round(percent)));
  findUploadingChip(root, uploadId)?.style.setProperty("--upload-progress", String(clamped));
}

/** Turns an uploading chip into a saved one in place, keeping its picture and the caret. */
export function finalizeUploadingChip(
  root: HTMLElement,
  uploadId: string,
  filePath: string,
): boolean {
  const chip = findUploadingChip(root, uploadId);
  if (!chip) return false;
  delete chip.dataset.uploadId;
  delete chip.dataset.uploading;
  markSaved(chip, filePath);
  ensureAnchorAfterChip(chip);
  uploadingImages.delete(chip);
  return true;
}

export function removeUploadingChip(root: HTMLElement, uploadId: string): void {
  findUploadingChip(root, uploadId)?.remove();
}

function serializeNode(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? "").replace(/\u200B/g, "").replace(/\u00A0/g, " ");
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as HTMLElement;
  if (el.dataset.threadRef) return el.dataset.threadRef;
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
  thread?: boolean;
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
  for (const { start, end, path: filePath } of bareFiles(value)) {
    if (matches.some((prev) => start < prev.end && end > prev.start)) continue;
    const parsed = parseFileRef(filePath);
    if (parsed) {
      matches.push({ start, end, filePath, label: parsed.name });
    }
  }
  for (const m of value.matchAll(THREAD_ID_REGEX)) {
    const start = m.index!;
    const end = start + m[0].length;
    if (!matches.some(prev => start < prev.end && end > prev.start)) {
      matches.push({ start, end, filePath: m[0], thread: true });
    }
  }
  matches.sort((a, b) => a.start - b.start);
  return matches;
}

export function hydrateComposerDom(root: HTMLElement, value: string, loadMedia?: MediaLoader): void {
  const frag = document.createDocumentFragment();
  if (value) {
    const matches = findInlineFileRefs(value);
    let cursor = 0;
    for (const m of matches) {
      if (m.start > cursor) {
        appendPlainTextWithBreaks(frag, value.slice(cursor, m.start));
      }
      if (m.thread) {
        const chip = buildChip(m.filePath);
        markSaved(chip, m.filePath);
        delete chip.dataset.file;
        chip.dataset.threadRef = m.filePath;
        chip.dataset.kind = "thread";
        chip.querySelector(".chip-mark")!.textContent = "#";
        frag.appendChild(chip);
      } else {
        frag.appendChild(createFileChipElement(m.filePath, m.label, loadMedia));
      }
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
    if (el.dataset.file || el.dataset.threadRef || el.dataset.uploadId) {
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
      const raw = node.textContent ?? "";
      const len = raw.replace(/\u200B/g, "").length;
      if (remaining <= len) {
        let domOffset = 0;
        let logical = 0;
        while (domOffset < raw.length && logical < remaining) {
          if (raw[domOffset] !== "\u200B") logical++;
          domOffset++;
        }
        while (domOffset < raw.length && raw[domOffset] === "\u200B") {
          domOffset++;
        }
        return { container: node, offset: domOffset };
      }
      remaining -= len;
      return null;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return null;
    const el = node as HTMLElement;
    if (el.dataset.file || el.dataset.threadRef) {
      const len = el.dataset.threadRef?.length ?? formatInlineFileToken(el.dataset.file!, el.dataset.name).length;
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
  loadMedia?: MediaLoader,
): void {
  insertElementsAtRange(
    root,
    savedRange,
    items.map((item) => createFileChipElement(item.path, item.name, loadMedia)),
  );
}
