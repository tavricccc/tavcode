/**
 * Makes a partially received Markdown string safe to render. Unfinished syntax is
 * either closed early (bold, code) or held back until the next characters decide
 * what it is, so raw markers never flash on screen.
 */

const listOrQuote = String.raw`(?:>[ \t]?|[-*+][ \t]+|\d{1,9}[.)][ \t]+)`;
const blockPrefix = new RegExp(String.raw`^[ \t]*(?:${listOrQuote}[ \t]*)*(?:#{1,6}[ \t]+)?`);
const fenceOpen = new RegExp(String.raw`^[ \t]*(?:${listOrQuote}[ \t]*)*(\`{3,}|~{3,})([^\`]*)$`);
/** A last line made only of characters that may still become a block marker. */
const undecidedLine = new RegExp(
  String.raw`^[ \t]*(?:${listOrQuote}[ \t]*)*(?:#{1,6}|[-*+_=|][-*_= \t]*|\d{1,9}[.)]?|>|\[[ xX]?\]?)?[ \t]*$`,
);
/** Paths, thread ids and entities change shape with every character. */
const undecidedToken =
  /(?:(?<![\w:/])(?:file:\/\/\/|[a-z]:[\\/]|\/(?=[\w.~-])|(?:\.{1,2}|~)[\\/])[^\s<>"'`，。；、：！？「」『』（）()]*|\bthr_\w*|&#?\w{0,8}|https?:\/{0,2})$/i;
const pathLike = /^(?:[a-z]:|\.{0,2}[\\/]|[.\w-]+[\\/])\S*$/i;

const isSpace = (char: string | undefined) => char === undefined || /\s/.test(char);
const isPunctuation = (char: string | undefined) => char !== undefined && /[\p{P}\p{S}]/u.test(char);
const isWord = (char: string | undefined) => char !== undefined && /[\p{L}\p{N}]/u.test(char);

function openFence(source: string): { lineStart: number; marker: string } | null {
  let open: { lineStart: number; marker: string } | null = null;
  let at = 0;
  for (const line of source.split("\n")) {
    if (open) {
      const close = line.match(/^[ \t>]*(`{3,}|~{3,})[ \t]*$/)?.[1];
      if (close && close[0] === open.marker[0] && close.length >= open.marker.length) open = null;
    } else {
      const marker = line.match(fenceOpen)?.[1];
      if (marker) open = { lineStart: at, marker };
    }
    at += line.length + 1;
  }
  return open;
}

/** Start of a table whose delimiter row has not arrived yet, or -1. */
function pendingTable(source: string): number {
  const start = source.lastIndexOf("\n\n") + 1;
  const lines = source.slice(start).split("\n");
  let offset = start;
  while (lines.length && !lines[0].trim()) offset += lines.shift()!.length + 1;
  const first = lines.findIndex(line => /^\s*\|/.test(line));
  if (first < 0 || lines.length - first > 2) return -1;
  if (lines.length - first === 2 && !/^[\s|:-]*$/.test(lines[first + 1])) return -1;
  return offset + lines.slice(0, first).reduce((sum, line) => sum + line.length + 1, 0);
}

function closeParen(text: string, from: number): number {
  let depth = 0;
  for (let i = from; i < text.length; i++) {
    if (text[i] === "\n") return -1;
    if (text[i] === "\\") i++;
    else if (text[i] === "(") depth++;
    else if (text[i] === ")" && --depth === 0) return i;
  }
  return -1;
}

function closeBracket(text: string, from: number): number {
  let depth = 0;
  for (let i = from; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === "[") depth++;
    else if (text[i] === "]" && --depth === 0) return i;
  }
  return -1;
}

/** Closes or hides unfinished inline syntax in one block. */
function closeInline(text: string): string {
  const open: Array<{ char: string; size: number; at: number }> = [];
  const hidden = new Set<number>();
  let end = text.length;
  let suffix = "";
  for (let i = 0; i < end; ) {
    const char = text[i];
    if (char === "\\") {
      if (i + 1 >= end) end = i;
      i += 2;
    } else if (char === "`") {
      const size = text.slice(i).match(/^`+/)![0].length;
      const rest = text.slice(i + size);
      const close = rest.match(new RegExp("(?<!`)`{" + size + "}(?!`)"));
      if (close) {
        i += size * 2 + close.index!;
        continue;
      }
      const body = rest.replace(/`+$/, "");
      if (!body.trim() || pathLike.test(body)) end = i;
      else {
        end = i + size + body.length;
        suffix = "`".repeat(size);
      }
      break;
    } else if (char === "*" || char === "_" || char === "~") {
      let size = 1;
      while (text[i + size] === char) size++;
      const prev = text[i - 1], next = text[i + size];
      const atEnd = i + size >= end;
      const top = open.at(-1);
      if (atEnd) {
        // Only a run that completes its opener is certain. Hide anything shorter.
        if (top?.char === char && size >= top.size && !isSpace(prev)) open.pop();
        else end = i;
        break;
      }
      const strong = size >= 2;
      const leftFlank = !isSpace(next) && (strong || !isPunctuation(next) || isSpace(prev) || isPunctuation(prev));
      const rightFlank = !isSpace(prev) && (strong || !isPunctuation(prev) || isSpace(next) || isPunctuation(next));
      const canClose = rightFlank && (char !== "_" || !isWord(next));
      const canOpen = leftFlank && (char === "*" ? strong || !/\w/.test(prev ?? "") : char === "_" ? !isWord(prev) : strong);
      let left = size;
      while (canClose && left > 0) {
        const match = open.at(-1);
        if (match?.char !== char) break;
        const used = Math.min(left, match.size);
        left -= used;
        match.size -= used;
        if (!match.size) open.pop();
      }
      if (left && canOpen && left === size) open.push({ char, size, at: i });
      i += size;
    } else if (char === "[") {
      const image = text[i - 1] === "!";
      const close = closeBracket(text, i);
      if (close < 0) {
        if (image) {
          end = i - 1;
          break;
        }
        hidden.add(i++);
        continue;
      }
      if (close + 1 >= end) {
        if (image) end = i - 1;
        else {
          hidden.add(i);
          hidden.add(close);
        }
        break;
      }
      if (text[close + 1] !== "(") {
        i++;
        continue;
      }
      const target = closeParen(text, close + 1);
      if (target >= 0) {
        i = target + 1;
        continue;
      }
      if (text.indexOf("\n", close) >= 0) {
        i++;
        continue;
      }
      if (image) end = i - 1;
      else {
        end = close + 1;
        suffix = "(#)";
      }
      break;
    } else if (char === "!" && i + 1 >= end) {
      end = i;
    } else i++;
  }
  let out = "";
  const positions: number[] = [];
  for (let i = 0; i < end; i++) {
    if (hidden.has(i)) continue;
    positions.push(i);
    out += text[i];
  }
  if (!suffix) {
    const token = out.match(undecidedToken);
    if (token) out = out.slice(0, token.index);
  }
  if (!open.length) return out + suffix;
  if (!suffix) out = out.trimEnd();
  const closers: string[] = [];
  for (const mark of open.reverse()) {
    // Nothing visible follows this opener yet, so drop it.
    const markEnd = positions.indexOf(mark.at) + mark.size;
    if (!suffix && markEnd >= out.length) out = out.slice(0, markEnd - mark.size).trimEnd();
    else closers.push(mark.char.repeat(mark.size));
  }
  return out + suffix + closers.join("");
}

export function stabilizeMarkdown(source: string): string {
  const fence = openFence(source);
  if (fence) {
    const newline = source.indexOf("\n", fence.lineStart);
    if (newline < 0) return source.slice(0, fence.lineStart);
    return source.replace(/\n[ \t>]*(?:`{1,}|~{1,})?$/, "\n");
  }
  const table = pendingTable(source);
  if (table >= 0) return source.slice(0, table);
  const lineStart = source.lastIndexOf("\n") + 1;
  if (undecidedLine.test(source.slice(lineStart))) return stabilizeBlock(source.slice(0, lineStart).trimEnd());
  return stabilizeBlock(source);
}

function stabilizeBlock(source: string): string {
  // Inline syntax cannot cross blank lines, list items, headings or table rows.
  let start = source.lastIndexOf("\n\n");
  start = start < 0 ? 0 : start + 2;
  for (let at = start; at < source.length; ) {
    const newline = source.indexOf("\n", at);
    const line = source.slice(at, newline < 0 ? undefined : newline);
    const prefix = line.match(blockPrefix)![0];
    if (prefix.trim() || /^\s*\|/.test(line)) start = at + prefix.length;
    if (/^[ \t>]*(?:`{3,}|~{3,})/.test(line)) start = at + line.length;
    if (newline < 0) break;
    at = newline + 1;
  }
  return source.slice(0, start) + closeInline(source.slice(start));
}

/** Advances a reveal position without splitting emoji or combined characters. */
export function characterBoundary(text: string, at: number): number {
  let end = Math.min(text.length, Math.max(0, at));
  while (end > 0 && end < text.length &&
    (/^[\udc00-\udfff\u200d\ufe0f\p{M}]/u.test(text.slice(end)) || text[end - 1] === "\u200d" ||
      /^\p{Emoji_Modifier}/u.test(text.slice(end, end + 2)))) end++;
  return end;
}
