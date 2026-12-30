import type { ThreadEntryResponse } from "@tavcode/shared";
import { authFor, entry } from "./connections";
import type { ConversationFile } from "./conversationFiles";
import { responseBlob } from "./responseBlob";

async function readErrorMessage(response: Response, fallback: string): Promise<string> {
  const text = await response.text().catch(() => "");
  if (text) {
    try {
      const parsed = JSON.parse(text) as { error?: string; message?: string };
      if (parsed.error) return parsed.error;
      if (parsed.message) return parsed.message;
    } catch {
      // Ignore non-JSON error bodies.
    }
  }
  if (response.status === 404) return "找不到檔案或資料夾";
  if (response.status === 401 || response.status === 403) {
    return "沒有存取權限，請確認裝置配對與檔案路徑";
  }
  if (response.status === 415) return "不支援預覽此檔案類型";
  return fallback;
}

export async function inspectEntry(
  file: ConversationFile,
  base = entry(),
  signal?: AbortSignal,
): Promise<ThreadEntryResponse> {
  if (base === "offline://device") throw new Error("執行裝置離線，無法讀取此路徑");
  const route = file.eventId ? "messages/" + encodeURIComponent(file.eventId) + "/entry" : "entry";
  const subpathQuery = file.subpath ? "&subpath=" + encodeURIComponent(file.subpath) : "";
  const url = base + "/api/threads/" + encodeURIComponent(file.threadId) + "/" + route +
    "?path=" + encodeURIComponent(file.path) + subpathQuery;
  const token = authFor(base);
  const response = await fetch(url, {
    headers: token ? { Authorization: "Bearer " + token } : {},
    redirect: "error",
    signal,
  });
  if (!response.ok) {
    throw new Error(await readErrorMessage(response, "無法讀取路徑資訊"));
  }
  return (await response.json()) as ThreadEntryResponse;
}

export async function readFile(file: ConversationFile, base = entry(), signal?: AbortSignal, limit = Infinity,
  onProgress?: (percent: number) => void) {
  if (!file.src && base === "offline://device") throw new Error("執行裝置離線，無法讀取此檔案");
  const route = file.eventId ? "messages/" + encodeURIComponent(file.eventId) + "/file" : "file/raw";
  const subpathQuery = file.subpath ? "&subpath=" + encodeURIComponent(file.subpath) : "";
  const url = file.src || base + "/api/threads/" + encodeURIComponent(file.threadId) + "/" + route +
    "?path=" + encodeURIComponent(file.path) + subpathQuery;
  return fetchFile(url, file.src ? undefined : authFor(base), limit, signal, onProgress);
}

export function readMedia(path: string, base = entry(), signal?: AbortSignal) {
  if (base === "offline://device") return Promise.reject(new Error("執行裝置離線，無法讀取圖片"));
  return fetchFile(base + "/api/media?path=" + encodeURIComponent(path), authFor(base), 64 * 1024 * 1024, signal);
}

async function fetchFile(url: string, token: string | undefined, limit: number, signal?: AbortSignal,
  onProgress?: (percent: number) => void) {
  const response = await fetch(url, {
    headers: token ? { Authorization: "Bearer " + token } : {}, redirect: "error", signal,
  });
  if (!response.ok) {
    throw new Error(await readErrorMessage(response, "檔案讀取失敗"));
  }
  return responseBlob(response, limit, onProgress);
}
