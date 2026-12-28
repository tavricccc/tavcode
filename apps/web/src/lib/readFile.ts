import { authFor, entry } from "./connections";
import type { ConversationFile } from "./conversationFiles";
import { responseBlob } from "./responseBlob";

export async function readFile(file: ConversationFile, base = entry(), signal?: AbortSignal, limit = Infinity) {
  if (!file.src && base === "offline://device") throw new Error("裝置離線");
  const route = file.eventId ? "messages/" + encodeURIComponent(file.eventId) + "/file" : "file/raw";
  const url = file.src || base + "/api/threads/" + encodeURIComponent(file.threadId) + "/" + route + "?path=" + encodeURIComponent(file.path);
  return fetchFile(url, file.src ? undefined : authFor(base), limit, signal);
}

export function readMedia(path: string, base = entry(), signal?: AbortSignal) {
  if (base === "offline://device") return Promise.reject(new Error("裝置離線"));
  return fetchFile(base + "/api/media?path=" + encodeURIComponent(path), authFor(base), 64 * 1024 * 1024, signal);
}

async function fetchFile(url: string, token: string | undefined, limit: number, signal?: AbortSignal) {
  const response = await fetch(url, {
    headers: token ? { Authorization: "Bearer " + token } : {}, redirect: "error", signal,
  });
  if (!response.ok) throw new Error(response.status === 404 ? "找不到檔案" :
    [401,403].includes(response.status) ? "沒有存取權限，請確認裝置配對與檔案路徑" : "檔案讀取失敗");
  return responseBlob(response, limit);
}
