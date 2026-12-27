import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { resolveBinaryOnPath, runCommand } from "../util/exec.js";

const MAX_HTML_BYTES = 512_000;
const MAX_INLINE_IMAGE_BYTES = 15 * 1024 * 1024;

export const IMAGE_MIME_BY_EXT: Record<string, string> = {
  ".png": "image/png",
  ".avif": "image/avif",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".gif": "image/gif",
  ".svg": "image/svg+xml",
  ".bmp": "image/bmp",
  ".ico": "image/x-icon",
};

export function getImageMimeType(filePath: string): string | null {
  const ext = path.extname(filePath).toLowerCase();
  return IMAGE_MIME_BY_EXT[ext] ?? null;
}

export function normalizeLocalFilePath(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || /^(https?:|data:|blob:|about:|javascript:|#)/i.test(trimmed)) {
    return null;
  }
  let candidate = trimmed;
  if (/^file:\/\//i.test(candidate)) {
    try {
      candidate = decodeURIComponent(candidate.replace(/^file:\/+/i, ""));
      if (!/^[a-zA-Z]:/.test(candidate) && process.platform !== "win32") {
        candidate = `/${candidate}`;
      }
    } catch {
      return null;
    }
  }
  if (/^[a-zA-Z]:[\\/]/.test(candidate) || candidate.startsWith("/")) {
    return path.normalize(candidate);
  }
  return null;
}

function tryInlineLocalImage(rawUrl: string): string | null {
  const localPath = normalizeLocalFilePath(rawUrl);
  if (!localPath) return null;
  const mime = getImageMimeType(localPath);
  if (!mime) return null;
  try {
    const stat = fs.statSync(localPath);
    if (!stat.isFile() || stat.size > MAX_INLINE_IMAGE_BYTES) return null;
    const buf = fs.readFileSync(localPath);
    return `data:${mime};base64,${buf.toString("base64")}`;
  } catch {
    return null;
  }
}

export function inlineLocalImagesInHtml(html: string): string {
  // Replace src="..." / href="..." attributes pointing to local image files
  let out = html.replace(
    /(\b(?:src|href|xlink:href)\s*=\s*)(["'])([^"']+)\2/gi,
    (full, prefix: string, quote: string, value: string) => {
      const inlined = tryInlineLocalImage(value);
      return inlined ? `${prefix}${quote}${inlined}${quote}` : full;
    },
  );
  // Replace CSS url(...) pointing to local image files
  out = out.replace(/url\(\s*(["']?)([^)"']+)\1\s*\)/gi, (full, quote: string, value: string) => {
    const inlined = tryInlineLocalImage(value);
    return inlined ? `url(${quote}${inlined}${quote})` : full;
  });
  return out;
}

export function validateHtmlLayout(html: string): string | null {
  const styleBlocks: string[] = [];
  const styleTagRe = /<style\b[^>]*>([\s\S]*?)<\/style>/gi;
  let m: RegExpExecArray | null;
  while ((m = styleTagRe.exec(html))) {
    styleBlocks.push(m[1]);
  }
  const inlineStyleRe = /\bstyle\s*=\s*(["'])([\s\S]*?)\1/gi;
  while ((m = inlineStyleRe.exec(html))) {
    styleBlocks.push(m[2]);
  }
  const css = styleBlocks.join("\n");
  if (/\b\d+(?:\.\d+)?(?:[sdl]?vh|[sdl]?vb|[sdl]?vmax)\b/i.test(css)) {
    return "Viewport-height units (vh/vb/vmax) are disallowed in html_preview/html_render; let content determine height.";
  }
  return null;
}

export function loadAndPrepareHtml(input: { path?: string; html?: string }): string {
  let raw = "";
  if (typeof input.path === "string" && input.path.trim()) {
    const abs = path.resolve(input.path.trim());
    if (!fs.existsSync(abs)) {
      throw new Error(`HTML file not found: ${abs}`);
    }
    raw = fs.readFileSync(abs, "utf8");
  } else if (typeof input.html === "string" && input.html.trim()) {
    raw = input.html;
  } else {
    throw new Error("Either 'path' or 'html' is required");
  }

  if (Buffer.byteLength(raw, "utf8") > MAX_HTML_BYTES) {
    throw new Error(`HTML exceeds maximum size of ${MAX_HTML_BYTES} bytes`);
  }

  const layoutErr = validateHtmlLayout(raw);
  if (layoutErr) {
    throw new Error(layoutErr);
  }

  return inlineLocalImagesInHtml(raw);
}

function buildThemeBaseCss(appearance: "light" | "dark"): string {
  const vars =
    appearance === "dark"
      ? `
  --background: #19181E;
  --foreground: #ECECEF;
  --muted: #222129;
  --muted-foreground: #ADAAB8;
  --card: #121216;
  --card-foreground: #ECECEF;
  --popover: #26242F;
  --popover-foreground: #ECECEF;
  --secondary: #1C1C23;
  --secondary-foreground: #E4E4E7;
  --border: #22222A;
  --ring: #B49AEF;
  --primary: #B49AEF;
  --primary-foreground: #211831;
  --accent: #B49AEF;
  --accent-foreground: #211831;
  --accent-surface: #3C3256;
  --accent-surface-foreground: #E9DFFF;
  --destructive: #F87171;
  --destructive-foreground: #2A0A0A;
  --destructive-surface: rgba(248, 113, 113, 0.16);
  --warning: #FBBF24;
  --warning-foreground: #2A1A00;
  --warning-surface: rgba(251, 191, 36, 0.16);
  --success: #4ADE80;
  --info: #60A5FA;
  --code-background: #0A0A0D;
  --code-foreground: #D4D4DA;
  --chart-1: #B49AEF;
  --chart-2: #60A5FA;
  --chart-3: #4ADE80;
  --chart-4: #FBBF24;
  --chart-5: #F472B6;
  --chart-6: #34D399;`
      : `
  --background: #FFFFFF;
  --foreground: #222126;
  --muted: #F5F4F8;
  --muted-foreground: #605C68;
  --card: #FFFFFF;
  --card-foreground: #222126;
  --popover: #F5F4F8;
  --popover-foreground: #222126;
  --secondary: #E9E7EE;
  --secondary-foreground: #393642;
  --border: #E8E6EE;
  --ring: #6750A4;
  --primary: #6750A4;
  --primary-foreground: #FFFFFF;
  --accent: #6750A4;
  --accent-foreground: #FFFFFF;
  --accent-surface: #E3DCF2;
  --accent-surface-foreground: #302440;
  --destructive: #DC2626;
  --destructive-foreground: #FFFFFF;
  --destructive-surface: rgba(220, 38, 38, 0.12);
  --warning: #D97706;
  --warning-foreground: #FFFFFF;
  --warning-surface: rgba(217, 119, 6, 0.12);
  --success: #16A34A;
  --info: #2563EB;
  --code-background: #EDEBF1;
  --code-foreground: #36343C;
  --chart-1: #6750A4;
  --chart-2: #2563EB;
  --chart-3: #16A34A;
  --chart-4: #D97706;
  --chart-5: #DB2777;
  --chart-6: #0D9488;`;

  return `<style data-tavcode-base>
:root {${vars}
  --radius: 12px;
  --font-sans: "SweiInter", "Noto Sans TC", "PingFang TC", "Microsoft JhengHei", system-ui, sans-serif;
  --font-mono: "JetBrains Mono", "Cascadia Code", Consolas, ui-monospace, monospace;
  color-scheme: ${appearance};
}
html { padding: 8px; box-sizing: border-box; background: var(--background); color: var(--foreground); font-family: var(--font-sans); }
body { margin: 0; background: transparent; color: var(--foreground); font-family: var(--font-sans); }
*, *::before, *::after { box-sizing: border-box; }
</style>`;
}

function injectIntoHtmlHead(html: string, snippet: string): string {
  if (/<head\b[^>]*>/i.test(html)) {
    return html.replace(/<head\b[^>]*>/i, (m) => `${m}\n${snippet}`);
  }
  if (/<html\b[^>]*>/i.test(html)) {
    return html.replace(/<html\b[^>]*>/i, (m) => `${m}\n<head>${snippet}</head>`);
  }
  return `<!doctype html><html><head><meta charset="utf-8">${snippet}</head><body>${html}</body></html>`;
}

async function findHeadlessBrowser(): Promise<string | null> {
  const candidates =
    process.platform === "win32"
      ? [
          "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
          "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
          "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
          "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
          path.join(os.homedir(), "AppData", "Local", "Google", "Chrome", "Application", "chrome.exe"),
        ]
      : process.platform === "darwin"
        ? [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
          ]
        : [];

  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  return resolveBinaryOnPath(["msedge", "chrome", "google-chrome", "chromium", "chromium-browser"]);
}

export interface HtmlPreviewResult {
  contentHeight: number;
  width: number;
  console: string[];
  pngBase64?: string;
  note?: string;
}

export async function previewHtml(input: {
  path?: string;
  html?: string;
  width?: number;
  appearance?: "light" | "dark";
}): Promise<HtmlPreviewResult> {
  const prepared = loadAndPrepareHtml(input);
  const width = Math.max(240, Math.min(1600, Math.round(input.width ?? 728)));
  const appearance = input.appearance === "dark" ? "dark" : "light";

  const browser = await findHeadlessBrowser();
  if (!browser) {
    return {
      contentHeight: 420,
      width,
      console: [],
      note: "Headless browser not found; static validation passed.",
    };
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-html-preview-"));
  const htmlPath = path.join(tmpDir, "preview.html");
  const pngPath = path.join(tmpDir, "preview.png");
  const probeScript = `<script data-tavcode-probe>
(function(){
  var logs=[];
  ["log","warn","error"].forEach(function(k){
    var orig=console[k];
    console[k]=function(){
      try{logs.push(k+": "+Array.prototype.map.call(arguments,function(a){return typeof a==="string"?a:JSON.stringify(a)}).join(" "));}catch(e){}
      if(orig)orig.apply(console,arguments);
    };
  });
  window.addEventListener("error",function(ev){logs.push("error: "+(ev.message||String(ev.error)));});
  function writeMeta(){
    var b=document.body;
    var h=Math.ceil(b?b.getBoundingClientRect().height+16:document.documentElement.scrollHeight);
    var m=document.getElementById("tavcode-preview-meta");
    if(!m){m=document.createElement("meta");m.id="tavcode-preview-meta";document.head.appendChild(m);}
    m.setAttribute("content",JSON.stringify({height:h,console:logs.slice(0,50)}));
  }
  window.addEventListener("load",function(){writeMeta();setTimeout(writeMeta,120);});
})();
</script>`;

  const fullDoc = injectIntoHtmlHead(prepared, `${buildThemeBaseCss(appearance)}\n${probeScript}`);
  fs.writeFileSync(htmlPath, fullDoc, "utf8");
  const fileUrl = `file:///${htmlPath.replace(/\\/g, "/")}`;

  try {
    let contentHeight = 420;
    let consoleLogs: string[] = [];

    const domRes = await runCommand(
      browser,
      [
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--hide-scrollbars",
        `--window-size=${width},900`,
        "--virtual-time-budget=2000",
        "--dump-dom",
        fileUrl,
      ],
      { timeoutMs: 15_000 },
    );

    const metaMatch = domRes.stdout.match(/id="tavcode-preview-meta"[^>]*content="([^"]+)"/i);
    if (metaMatch?.[1]) {
      try {
        const decoded = metaMatch[1]
          .replace(/&quot;/g, '"')
          .replace(/&amp;/g, "&")
          .replace(/&lt;/g, "<")
          .replace(/&gt;/g, ">");
        const parsed = JSON.parse(decoded) as { height?: number; console?: string[] };
        if (typeof parsed.height === "number" && Number.isFinite(parsed.height)) {
          contentHeight = Math.max(80, Math.min(2000, Math.ceil(parsed.height)));
        }
        if (Array.isArray(parsed.console)) {
          consoleLogs = parsed.console.map(String);
        }
      } catch {
        // ignore parse failure
      }
    }

    await runCommand(
      browser,
      [
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--hide-scrollbars",
        `--window-size=${width},${contentHeight}`,
        "--virtual-time-budget=2000",
        `--screenshot=${pngPath}`,
        fileUrl,
      ],
      { timeoutMs: 15_000 },
    );

    const pngBase64 = fs.existsSync(pngPath) ? fs.readFileSync(pngPath).toString("base64") : undefined;
    return { contentHeight, width, console: consoleLogs, pngBase64 };
  } finally {
    try {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    } catch {
      // ignore cleanup errors
    }
  }
}
