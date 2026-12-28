import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  bareFilePattern,
  cleanBareFileMatch,
  messageFiles,
  parseFileRef,
  toolImagePaths,
  type Thread,
  type ThreadEntryItem,
  type ThreadEntryResponse,
  type ThreadEvent,
} from "@tavcode/shared";
import { isSensitiveRelativePath, resolveSafePath } from "./git/service.js";
import { getImageMimeType } from "./mcp/htmlPreview.js";
import { mimeTypeForPath } from "./util/clipboardFiles.js";

const WINDOWS_DEVICE_SEGMENT = /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i;

function isNetworkOrDevicePath(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  // UNC paths (\\server\share, //server/share) and Win32 device namespaces (\\?\, \\.\, //?/, //./)
  if (/^(?:\\\\|\/\/)/.test(trimmed)) return true;
  const segments = trimmed.replace(/\\/g, "/").split("/").filter(Boolean);
  return segments.some(seg => WINDOWS_DEVICE_SEGMENT.test(seg));
}

function isRootDirectory(resolvedPath: string): boolean {
  const normalized = path.resolve(resolvedPath);
  return normalized === path.parse(normalized).root;
}

function isAbsoluteInputPath(raw: string): boolean {
  const trimmed = raw.trim();
  return path.isAbsolute(trimmed) || trimmed.startsWith("/") || trimmed.startsWith("\\") || /^[a-z]:[\\/]/i.test(trimmed);
}

function normalizeRequestedRef(raw: string): string {
  const parsed = parseFileRef(raw);
  if (parsed) return parsed.path;
  const slash = raw.trim().replace(/\\/g, "/");
  if (slash === "/" || /^[a-z]:\/$/i.test(slash)) return slash;
  return slash.replace(/\/+$/, "");
}

export function mentionsFile(event: ThreadEvent, requested: string) {
  const normalized = normalizeRequestedRef(requested);
  if (!normalized) return false;
  if (event.kind === "tool_call" || event.kind === "tool_update") {
    return toolImagePaths(event.payload).has(normalized);
  }
  const text = String(event.payload.content ?? event.payload.text ?? "");
  if (event.kind === "user_message") {
    const attachments = event.payload.attachments;
    if (
      Array.isArray(attachments) &&
      attachments.some(item => typeof item?.path === "string" && (item.path === requested || normalizeRequestedRef(item.path) === normalized))
    ) {
      return true;
    }
    return [...text.matchAll(bareFilePattern)].some(match => parseFileRef(cleanBareFileMatch(match[0]))?.path === normalized)
      || messageFiles(text).has(normalized);
  }
  return event.kind === "assistant_message" && messageFiles(text).has(normalized);
}

export type ResolvedThreadTarget =
  | { ok: true; target: string; rootPath: string; subpath: string }
  | { ok: false; status: number; error: string };

const MAX_DIR_ENTRIES = 500;

function isAbsoluteSubpath(subpath: string): boolean {
  return path.isAbsolute(subpath) || subpath.startsWith("/") || subpath.startsWith("\\") || /^[a-z]:/i.test(subpath);
}

/**
 * Resolves a file or directory target referenced by a thread (optionally anchored to a specific message event)
 * with strict auth, message-mention verification, path traversal rejection, symlink containment,
 * root/network/device path blocking, and sensitive-path blocking.
 */
export async function resolveThreadTarget(
  thread: Thread,
  event: ThreadEvent | null | undefined,
  hasEventId: boolean,
  requested: string,
  rawSubpath = "",
): Promise<ResolvedThreadTarget> {
  if (!requested || requested.includes("\0") || rawSubpath.includes("\0")) {
    return { ok: false, status: 400, error: "無效的路徑格式" };
  }
  if (isNetworkOrDevicePath(requested) || isNetworkOrDevicePath(rawSubpath)) {
    return { ok: false, status: 403, error: "基於安全考量，不支援網路或裝置路徑" };
  }

  const normalizedRequested = normalizeRequestedRef(requested);
  if (!normalizedRequested) {
    return { ok: false, status: 400, error: "無效的路徑格式" };
  }
  if (hasEventId && (!event || !mentionsFile(event, normalizedRequested))) {
    return { ok: false, status: 403, error: "沒有存取權限，此訊息未引用該路徑" };
  }

  const workspaceRoot = thread.worktreePath || thread.cwd;
  const requestedIsAbsolute = isAbsoluteInputPath(normalizedRequested);
  let anchor = path.resolve(workspaceRoot, normalizedRequested);

  // Composer uploads live outside the worktree. User text, unanchored requests, or
  // relative paths must stay strictly inside workspaceRoot (or temp uploads for user_message).
  if (!event || event.kind === "user_message" || !requestedIsAbsolute) {
    const uploads = path.join(os.tmpdir(), "tavcode-uploads");
    const uploaded = Boolean(event?.kind === "user_message" && /^[a-f0-9]{12}[\\/][^\\/]+$/.test(path.relative(uploads, anchor)));
    const allowed = uploaded ? uploads : workspaceRoot;
    let safeAnchor: string;
    try {
      safeAnchor = resolveSafePath(allowed, anchor);
    } catch {
      return { ok: false, status: 403, error: "沒有存取權限，不可存取工作區外或敏感路徑" };
    }
    if (isSensitiveRelativePath(normalizedRequested) || isSensitiveRelativePath(safeAnchor)) {
      return { ok: false, status: 403, error: "基於安全考量，無法存取敏感檔案或資料夾" };
    }
    const realAllowed = await fs.promises.realpath(allowed).catch(() => null);
    const realAnchor = await fs.promises.realpath(safeAnchor).catch(() => null);
    if (!realAllowed || !realAnchor) {
      return { ok: false, status: event && event.kind === "user_message" ? 403 : 404, error: event && event.kind === "user_message" ? "沒有存取權限或找不到路徑" : "找不到檔案或資料夾" };
    }
    if (isNetworkOrDevicePath(realAnchor) || isSensitiveRelativePath(realAnchor)) {
      return { ok: false, status: 403, error: "基於安全考量，無法存取敏感或受限路徑" };
    }
    try {
      anchor = resolveSafePath(realAllowed, realAnchor);
    } catch {
      return { ok: false, status: 403, error: "沒有存取權限，禁止透過符號連結離開允許目錄" };
    }
  } else {
    // Assistant/tool explicitly mentioned an absolute path outside (or inside) workspace.
    if (isRootDirectory(anchor)) {
      return { ok: false, status: 403, error: "基於安全考量，不可直接存取磁碟根目錄" };
    }
    if (isSensitiveRelativePath(normalizedRequested) || isSensitiveRelativePath(anchor)) {
      return { ok: false, status: 403, error: "基於安全考量，無法存取敏感檔案或資料夾" };
    }
    const realAnchor = await fs.promises.realpath(anchor).catch(() => null);
    if (!realAnchor) {
      return { ok: false, status: 404, error: "找不到檔案或資料夾" };
    }
    if (isRootDirectory(realAnchor)) {
      return { ok: false, status: 403, error: "基於安全考量，不可直接存取磁碟根目錄" };
    }
    if (isNetworkOrDevicePath(realAnchor) || isSensitiveRelativePath(realAnchor)) {
      return { ok: false, status: 403, error: "基於安全考量，無法存取敏感或受限路徑" };
    }
    anchor = realAnchor;
  }

  const trimmedSubpath = rawSubpath.trim();
  if (!trimmedSubpath) {
    return { ok: true, target: anchor, rootPath: anchor, subpath: "" };
  }
  if (isAbsoluteSubpath(trimmedSubpath)) {
    return { ok: false, status: 403, error: "沒有存取權限，子路徑不可為絕對路徑" };
  }

  const anchorStat = await fs.promises.stat(anchor).catch(() => null);
  if (!anchorStat?.isDirectory()) {
    return { ok: false, status: 400, error: "此路徑不是資料夾" };
  }

  let candidate: string;
  try {
    candidate = resolveSafePath(anchor, trimmedSubpath);
  } catch {
    return { ok: false, status: 403, error: "沒有存取權限，禁止跨目錄存取或敏感路徑" };
  }
  if (isSensitiveRelativePath(trimmedSubpath) || isSensitiveRelativePath(candidate)) {
    return { ok: false, status: 403, error: "基於安全考量，無法存取敏感檔案或資料夾" };
  }

  const realTarget = await fs.promises.realpath(candidate).catch(() => null);
  if (!realTarget) {
    return { ok: false, status: 404, error: "找不到檔案或資料夾" };
  }

  if (isNetworkOrDevicePath(realTarget) || isSensitiveRelativePath(realTarget)) {
    return { ok: false, status: 403, error: "基於安全考量，無法存取敏感或受限路徑" };
  }
  try {
    resolveSafePath(anchor, realTarget);
  } catch {
    return { ok: false, status: 403, error: "沒有存取權限，禁止透過符號連結離開允許目錄" };
  }

  const relSubpath = path.relative(anchor, candidate).replace(/\\/g, "/");
  return { ok: true, target: realTarget, rootPath: anchor, subpath: relSubpath === "." ? "" : relSubpath };
}

function parentSubpathOf(subpath: string): string | null {
  if (!subpath) return null;
  const parts = subpath.split("/").filter(Boolean);
  if (parts.length <= 1) return "";
  parts.pop();
  return parts.join("/");
}

/**
 * Inspects a resolved thread target (file or directory) for in-place Quick Look preview.
 */
export async function inspectThreadEntry(
  resolved: Extract<ResolvedThreadTarget, { ok: true }>,
): Promise<{ ok: true; data: ThreadEntryResponse } | { ok: false; status: number; error: string }> {
  const { target, rootPath, subpath } = resolved;
  const stat = await fs.promises.stat(target).catch(() => null);
  if (!stat) return { ok: false, status: 404, error: "找不到檔案或資料夾" };

  const parsedRoot = path.parse(target);
  const name = target === parsedRoot.root ? target : path.basename(target);

  if (stat.isDirectory()) {
    let dirents: fs.Dirent[];
    try {
      dirents = await fs.promises.readdir(target, { withFileTypes: true });
    } catch {
      return { ok: false, status: 403, error: "沒有讀取此資料夾的權限" };
    }

    const items: ThreadEntryItem[] = [];
    for (const d of dirents) {
      if (d.name === "." || d.name === "..") continue;
      if (WINDOWS_DEVICE_SEGMENT.test(d.name)) continue;
      const itemSubpath = subpath ? `${subpath}/${d.name}` : d.name;
      if (isSensitiveRelativePath(itemSubpath)) continue;

      const full = path.join(target, d.name);
      let isDirectory = d.isDirectory();
      let size: number | undefined;

      if (d.isSymbolicLink()) {
        const real = await fs.promises.realpath(full).catch(() => null);
        if (!real) continue;
        if (isNetworkOrDevicePath(real) || isSensitiveRelativePath(real)) continue;
        try {
          resolveSafePath(rootPath, real);
        } catch {
          // Hide symlinks that escape the anchor directory.
          continue;
        }
        const linkStat = await fs.promises.stat(real).catch(() => null);
        if (!linkStat) continue;
        isDirectory = linkStat.isDirectory();
        if (linkStat.isFile()) size = linkStat.size;
      } else if (d.isFile()) {
        const fileStat = await fs.promises.stat(full).catch(() => null);
        size = fileStat?.size;
      } else if (!isDirectory) {
        continue;
      }

      const imageMime = isDirectory ? null : getImageMimeType(d.name);
      items.push({
        name: d.name,
        subpath: itemSubpath,
        path: full,
        isDirectory,
        ...(size !== undefined ? { size } : {}),
        ...(!isDirectory ? { mimeType: imageMime || mimeTypeForPath(d.name), isImage: Boolean(imageMime) } : {}),
      });
      if (items.length >= MAX_DIR_ENTRIES) break;
    }

    items.sort((a, b) => {
      if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1;
      return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
    });

    return {
      ok: true,
      data: {
        kind: "directory",
        name,
        path: target,
        rootPath,
        subpath,
        parentSubpath: parentSubpathOf(subpath),
        entries: items,
      },
    };
  }

  if (stat.isFile()) {
    const imageMime = getImageMimeType(target);
    return {
      ok: true,
      data: {
        kind: "file",
        name,
        path: target,
        rootPath,
        subpath,
        parentSubpath: parentSubpathOf(subpath),
        size: stat.size,
        mimeType: imageMime || mimeTypeForPath(target),
        isImage: Boolean(imageMime),
      },
    };
  }

  return { ok: false, status: 415, error: "不支援預覽此檔案類型" };
}
