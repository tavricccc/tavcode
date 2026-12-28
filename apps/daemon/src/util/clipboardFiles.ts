import { execFile } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

export interface ClipboardFileEntry {
  name: string;
  mimeType: string;
  path: string;
  dataUrl?: string;
}

const MIME_BY_EXT: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".bmp": "image/bmp",
  ".svg": "image/svg+xml",
  ".ico": "image/x-icon",
  ".avif": "image/avif",
  ".heic": "image/heic",
  ".pdf": "application/pdf",
  ".doc": "application/msword",
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".xls": "application/vnd.ms-excel",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".ppt": "application/vnd.ms-powerpoint",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".zip": "application/zip",
  ".7z": "application/x-7z-compressed",
  ".tar": "application/x-tar",
  ".gz": "application/gzip",
  ".json": "application/json",
  ".xml": "application/xml",
  ".yaml": "application/yaml",
  ".yml": "application/yaml",
  ".md": "text/markdown",
  ".txt": "text/plain",
  ".csv": "text/csv",
  ".tsv": "text/tab-separated-values",
  ".html": "text/html",
  ".htm": "text/html",
  ".css": "text/css",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".cjs": "text/javascript",
  ".ts": "text/typescript",
  ".tsx": "text/typescript",
  ".jsx": "text/javascript",
  ".py": "text/x-python",
  ".rs": "text/x-rust",
  ".go": "text/x-go",
  ".java": "text/x-java-source",
  ".c": "text/x-c",
  ".cpp": "text/x-c++",
  ".h": "text/x-c",
  ".sh": "text/x-shellscript",
  ".ps1": "text/plain",
  ".sql": "application/sql",
  ".log": "text/plain",
  ".mp3": "audio/mpeg",
  ".wav": "audio/wav",
  ".ogg": "audio/ogg",
  ".m4a": "audio/mp4",
  ".mp4": "video/mp4",
  ".webm": "video/webm",
  ".mov": "video/quicktime",
};

const MAX_IMAGE_INLINE_BYTES = 25 * 1024 * 1024;
const MAX_FILE_INLINE_BYTES = 10 * 1024 * 1024;

export function mimeTypeForPath(filePath: string): string {
  const ext = path.extname(filePath).toLowerCase();
  return MIME_BY_EXT[ext] ?? "application/octet-stream";
}

function readWindowsClipboardDropList(): Promise<string[]> {
  return new Promise((resolve) => {
    const script = [
      "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8",
      "Add-Type -AssemblyName System.Windows.Forms",
      "if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {",
      "  [System.Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { $_ }",
      "}",
    ].join("; ");

    execFile(
      "powershell.exe",
      ["-Sta", "-NoProfile", "-NonInteractive", "-Command", script],
      { timeout: 3000, windowsHide: true, maxBuffer: 1024 * 1024 },
      (err, stdout) => {
        if (err || !stdout) {
          resolve([]);
          return;
        }
        const paths = stdout
          .split(/\r?\n/)
          .map((line) => line.trim())
          .filter(Boolean);
        resolve(paths);
      },
    );
  });
}

export async function readLocalClipboardFiles(): Promise<ClipboardFileEntry[]> {
  if (process.platform !== "win32") return [];
  const rawPaths = await readWindowsClipboardDropList();
  if (rawPaths.length === 0) return [];

  const entries: ClipboardFileEntry[] = [];
  for (const filePath of rawPaths) {
    try {
      const stat = await fs.promises.stat(filePath);
      if (!stat.isFile()) continue;
      const name = path.basename(filePath);
      const mimeType = mimeTypeForPath(filePath);
      const isImage = mimeType.startsWith("image/");
      const inlineLimit = isImage ? MAX_IMAGE_INLINE_BYTES : MAX_FILE_INLINE_BYTES;
      let dataUrl: string | undefined;
      if (stat.size <= inlineLimit) {
        const buf = await fs.promises.readFile(filePath);
        dataUrl = `data:${mimeType};base64,${buf.toString("base64")}`;
      }
      entries.push({ name, mimeType, path: filePath, ...(dataUrl ? { dataUrl } : {}) });
    } catch {
      // Skip unreadable or vanished clipboard entries.
    }
  }
  return entries;
}
