export const THREAD_ID_REGEX = /\b(thr_[a-z0-9]{4,16})\b/gi;

export function formatRelativeTime(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return "";
  const diffSec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (diffSec < 60) return "剛剛";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay < 30) return `${diffDay}d`;
  const diffMo = Math.floor(diffDay / 30);
  return `${diffMo}mo`;
}

export function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}h ${m}m ${s}s`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

export function formatCompactDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const d = Math.floor(totalSec / 86400);
  const h = Math.floor((totalSec % 86400) / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m`;
  return `${totalSec}s`;
}

export function formatResetCountdown(iso: string | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return "";
  const diff = ts - nowMs;
  if (diff <= 0) return "即將重設";
  return formatCompactDuration(diff);
}

export function formatCompactCount(n: number): string {
  if (!Number.isFinite(n) || n === 0) return "0";
  const abs = Math.abs(n);
  if (abs >= 1_000_000) {
    const val = n / 1_000_000;
    return `${val >= 10 ? Math.round(val) : val.toFixed(1).replace(/\.0$/, "")}m`;
  }
  if (abs >= 1_000) {
    const val = n / 1_000;
    return `${val >= 10 ? Math.round(val) : val.toFixed(1).replace(/\.0$/, "")}k`;
  }
  return String(Math.round(n));
}

export function formatBytes(bytes: number | undefined): string {
  if (bytes === undefined || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatClockTime(iso: string | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit" });
}

export function formatUptime(startedAt: string, nowMs = Date.now()): string {
  const ts = Date.parse(startedAt);
  if (Number.isNaN(ts)) return "-";
  return formatCompactDuration(nowMs - ts);
}

export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fallback below
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.left = "-9999px";
    ta.style.top = "-9999px";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

export function monogramTone(monogram: string): { bg: string; fg: string } {
  const palettes = [
    { bg: "rgba(99, 102, 241, 0.14)", fg: "#4f46e5" },
    { bg: "rgba(16, 185, 129, 0.14)", fg: "#059669" },
    { bg: "rgba(14, 165, 233, 0.14)", fg: "#0284c7" },
    { bg: "rgba(217, 119, 6, 0.14)", fg: "#b45309" },
    { bg: "rgba(236, 72, 153, 0.14)", fg: "#be185d" },
    { bg: "rgba(100, 116, 139, 0.14)", fg: "#475569" },
  ];
  let hash = 0;
  for (let i = 0; i < monogram.length; i++) {
    hash = (hash * 31 + monogram.charCodeAt(i)) >>> 0;
  }
  return palettes[hash % palettes.length];
}

export function thinkingLabel(level: string | undefined): string {
  switch (level) {
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "xhigh":
      return "XHigh";
    case "max":
      return "Max";
    default:
      return "Medium";
  }
}

export function runtimeModeLabel(mode: string | undefined): string {
  switch (mode) {
    case "approval-required":
      return "逐次核准";
    case "auto-accept-edits":
      return "自動允許編輯";
    case "auto":
      return "自動";
    case "full-access":
      return "完整存取";
    default:
      return "完整存取";
  }
}

export function buildEditorUri(editor: string | undefined, filePath: string): string {
  const normalized = filePath.replace(/\\/g, "/");
  const prefixed = normalized.startsWith("/") ? normalized : `/${normalized}`;
  switch ((editor || "vscode-insiders").toLowerCase()) {
    case "code":
    case "vscode":
      return `vscode://file${prefixed}`;
    case "cursor":
      return `cursor://file${prefixed}`;
    case "windsurf":
      return `windsurf://file${prefixed}`;
    case "zed":
      return `zed://file${prefixed}`;
    case "vscode-insiders":
    default:
      return `vscode-insiders://file${prefixed}`;
  }
}

export function editorDisplayName(editor: string | undefined): string {
  switch ((editor || "vscode-insiders").toLowerCase()) {
    case "code":
    case "vscode":
      return "VS Code";
    case "cursor":
      return "Cursor";
    case "windsurf":
      return "Windsurf";
    case "zed":
      return "Zed";
    case "vscode-insiders":
    default:
      return "VS Code Insiders";
  }
}

export function isImagePath(filePath: string): boolean {
  return /\.(png|jpe?g|gif|webp|svg|bmp|ico)$/i.test(filePath);
}

export function isMarkdownPath(filePath: string): boolean {
  return /\.(md|mdx|markdown)$/i.test(filePath);
}

export function fileLanguageHint(filePath: string): string {
  const ext = filePath.split(".").pop()?.toLowerCase() ?? "";
  const map: Record<string, string> = {
    ts: "typescript",
    tsx: "tsx",
    js: "javascript",
    jsx: "jsx",
    json: "json",
    css: "css",
    html: "html",
    md: "markdown",
    py: "python",
    rs: "rust",
    go: "go",
    sh: "bash",
    ps1: "powershell",
    yml: "yaml",
    yaml: "yaml",
    toml: "toml",
    sql: "sql",
  };
  return map[ext] ?? ext;
}
