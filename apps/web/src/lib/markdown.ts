import { Marked, Renderer } from "marked";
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
});

export function renderMarkdown(source: string): string {
  if (!source) return "";
  const rawHtml = markedInstance.parse(source, { async: false }) as string;
  return linkifyThreadIds(rawHtml);
}

/** Plain text with clickable thr_... chips (for user bubbles). */
export function renderTextWithThreadRefs(source: string): string {
  const escaped = escapeHtml(source);
  return escaped.replace(THREAD_ID_REGEX, (match) => {
    const id = match.toLowerCase();
    return `<button type="button" class="thread-ref-chip" data-thread-ref="${escapeAttr(id)}" title="開啟對話 ${escapeAttr(id)}">${escapeHtml(id)}</button>`;
  });
}
