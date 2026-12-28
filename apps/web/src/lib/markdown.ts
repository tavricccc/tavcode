import { Marked, Renderer, type Token, type TokensList } from "marked";
import { bareFilePattern, parseFileRef } from "@tavcode/shared";
import { THREAD_ID_REGEX } from "./format";

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function escapeAttr(text: string): string {
  return escapeHtml(text);
}

/** Wraps thr_xxxxxxxx mentions in interactive button chips outside HTML tags and code blocks. */
function linkifyThreadIds(html: string): string {
  // Split into HTML tags vs text nodes, tracking <pre>/<code> depth so code isn't corrupted.
  const parts = html.split(/(<[^>]+>)/g);
  let codeDepth = 0;
  let preDepth = 0;

  return parts
    .map((part) => {
      if (part.startsWith("<")) {
        const lower = part.toLowerCase();
        if (lower.startsWith("<pre")) preDepth += 1;
        else if (lower.startsWith("</pre")) preDepth = Math.max(0, preDepth - 1);
        else if (lower.startsWith("<code")) codeDepth += 1;
        else if (lower.startsWith("</code")) codeDepth = Math.max(0, codeDepth - 1);
        return part;
      }
      if (preDepth > 0 || codeDepth > 0) return part;
      return part.replace(THREAD_ID_REGEX, (match) => {
        const id = match.toLowerCase();
        return `<button type="button" class="thread-ref-chip" data-thread-ref="${escapeAttr(id)}" title="開啟對話 ${escapeAttr(id)}">${escapeHtml(id)}</button>`;
      });
    })
    .join("");
}

const renderer = new Renderer();

renderer.code = ({ text, lang }) => {
  const cleanLang = (lang || "").trim().split(/\s+/)[0] || "text";
  const escaped = escapeHtml(text);
  const encoded = encodeURIComponent(text);
  return `<div class="chat-markdown-codeblock">
  <div class="chat-markdown-codeblock-header">
    <span>${escapeHtml(cleanLang)}</span>
    <button type="button" class="code-copy-btn" data-copy-code="${escapeAttr(encoded)}" style="cursor:pointer;background:transparent;border:0;color:inherit;font:inherit;padding:2px 6px;border-radius:6px;">複製</button>
  </div>
  <pre><code class="language-${escapeAttr(cleanLang)}">${escaped}</code></pre>
</div>`;
};

renderer.link = ({ href, title, tokens }) => {
  const text = markedInstance.Parser.parseInline(tokens);
  const safeHref = href && /^(https?:|mailto:|vscode:|vscode-insiders:|cursor:|#)/i.test(href) ? href : "#";
  const titleAttr = title ? ` title="${escapeAttr(title)}"` : "";
  return `<a href="${escapeAttr(safeHref)}" target="_blank" rel="noopener noreferrer"${titleAttr}>${text}</a>`;
};

function resolveImageSrc(rawHref: string | null | undefined): string | null {
  if (!rawHref) return null;
  const trimmed = rawHref.trim();
  if (/^(https?:|data:image\/|\/api\/media\?)/i.test(trimmed)) return trimmed;
  let local = trimmed;
  if (/^file:\/\//i.test(local)) {
    try {
      local = decodeURIComponent(local.replace(/^file:\/+/i, ""));
    } catch {
      return null;
    }
  }
  if (/^[a-zA-Z]:[\\/]/.test(local) || local.startsWith("/")) {
    return `/api/media?path=${encodeURIComponent(local)}`;
  }
  return null;
}

renderer.image = ({ href, title, text }) => {
  const src = resolveImageSrc(href);
  if (!src) return escapeHtml(text || href || "");
  const alt = escapeAttr(text || title || "");
  const titleAttr = title ? ` title="${escapeAttr(title)}"` : "";
  return `<figure class="chat-inline-figure"><img class="chat-inline-img" src="${escapeAttr(src)}" alt="${alt}"${titleAttr} loading="lazy" data-zoom-src="${escapeAttr(src)}" data-zoom-alt="${alt}" />${text ? `<figcaption>${escapeHtml(text)}</figcaption>` : ""}</figure>`;
};

renderer.html = ({ text }) => escapeHtml(text);

const markedInstance = new Marked({
  renderer,
  gfm: true,
  breaks: true,
  extensions: [{
    // CommonMark rejects bold that ends in punctuation right before CJK text, e.g. **「重點」**是.
    name: "strong",
    level: "inline",
    start: src => src.indexOf("**"),
    tokenizer(src) {
      const match = /^\*\*(?![\s*])((?:[^*`\n]|`[^`\n]*`)+?)(?<!\s)\*\*(?!\*)/.exec(src);
      if (match) return { type: "strong", raw: match[0], text: match[1], tokens: this.lexer.inlineTokens(match[1]) };
    },
  }],
});

function fileButton(file: NonNullable<ReturnType<typeof parseFileRef>>) {
  const tag = file.image ? "IMG" : file.ext.slice(0, 4).toUpperCase();
  const kind = file.image ? "image" : /^(tsx?|jsx?)$/.test(file.ext) ? "script" : "file";
  return `<button type="button" class="message-file" data-file="${escapeAttr(file.path)}" data-kind="${kind}" title="${escapeAttr(file.path)}"><b>${escapeHtml(tag)}</b>${escapeHtml(file.name + file.lines)}</button>`;
}

const chatRenderer = new Renderer();
chatRenderer.html = renderer.html;
chatRenderer.code = renderer.code;
chatRenderer.image = renderer.image;
chatRenderer.link = token => {
  const file = parseFileRef(token.href, token.text);
  return file ? fileButton(file) : renderer.link(token);
};
chatRenderer.codespan = token => {
  const file = parseFileRef(token.text);
  return file && /^(?:[a-z]:\/|\/|[.\w-]+\/)/i.test(file.path) && /\.\w+$/.test(file.name) ? fileButton(file) : renderer.codespan(token);
};
chatRenderer.text = function(token) {
  const html = Renderer.prototype.text.call(this, token);
  if (!token.raw || ("tokens" in token && token.tokens)) return html;
  return html.replace(bareFilePattern, raw => {
    const file = parseFileRef(raw);
    return file ? fileButton(file) : raw;
  });
};

function rendererFor(fileUrl?: string): Renderer {
  const selected = fileUrl === undefined ? renderer : Object.create(chatRenderer) as Renderer;
  if (fileUrl !== undefined) {
    selected.image = token => {
      const file = parseFileRef(token.href);
      if (!file?.image) return renderer.image(token);
      if (!fileUrl) return fileButton(file);
      const src = escapeAttr(fileUrl + encodeURIComponent(file.path));
      const alt = escapeAttr(token.text || file.name);
      return `<img class="chat-inline-img" src="${src}" alt="${alt}" loading="lazy" data-zoom-src="${src}" data-zoom-alt="${alt}" />`;
    };
  }
  return selected;
}

export function renderMarkdown(source: string, fileUrl?: string): string {
  if (!source) return "";
  return linkifyThreadIds(markedInstance.parse(source, { async: false, renderer: rendererFor(fileUrl) }) as string);
}

/** Later text can still extend a list or table, so recent blocks stay open. */
const openBlocks = 3;

/**
 * Parses a growing message without redoing finished blocks. `head` holds blocks that
 * will not change again; after `commit()` they are left out of later calls.
 */
export function createStreamParser(fileUrl?: string) {
  let done = "";
  return (source: string) => {
    if (!source.startsWith(done)) source = done;
    const tokens = markedInstance.lexer(source.slice(done.length));
    const options = { ...markedInstance.defaults, renderer: rendererFor(fileUrl) };
    const html = (part: Token[]) => linkifyThreadIds(markedInstance.parser(part as TokensList, options));
    const closed = tokens.slice(0, Math.max(0, tokens.length - openBlocks));
    const next = done + closed.map(token => token.raw).join("");
    const split = source.startsWith(next) ? closed.length : 0;
    return {
      head: split ? html(tokens.slice(0, split)) : "",
      tail: html(tokens.slice(split)),
      commit: () => { if (split) done = next; },
    };
  };
}

const MARKDOWN_FILE_LINK_REGEX = /\[([^\]\n]+)\]\((file:\/\/\/[^)\s]+)\)/gi;

/** Plain text with clickable thr_... chips and inline file ref chips (for user bubbles). */
export function renderTextWithThreadRefs(source: string): string {
  const placeholders: string[] = [];
  const hold = (html: string) => {
    const idx = placeholders.push(html) - 1;
    return `\u0000CHIP${idx}\u0000`;
  };

  let out = source.replace(MARKDOWN_FILE_LINK_REGEX, (full, label: string, href: string) => {
    const file = parseFileRef(href, label);
    return file ? hold(fileButton(file)) : full;
  });

  out = out.replace(bareFilePattern, (raw) => {
    const file = parseFileRef(raw);
    return file ? hold(fileButton(file)) : raw;
  });

  out = escapeHtml(out).replace(THREAD_ID_REGEX, (match) => {
    const id = match.toLowerCase();
    return `<button type="button" class="thread-ref-chip" data-thread-ref="${escapeAttr(id)}" title="開啟對話 ${escapeAttr(id)}">${escapeHtml(id)}</button>`;
  });

  return out.replace(/\u0000CHIP(\d+)\u0000/g, (_, idx) => placeholders[Number(idx)] ?? "");
}
