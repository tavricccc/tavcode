import { authFor, entry } from "./connections";
import type { ConversationFile } from "./conversationFiles";

export async function readFile(file: ConversationFile, base = entry(), signal?: AbortSignal, limit = Infinity) {
  if (!file.src && base === "offline://device") throw new Error("裝置離線");
  const route = file.eventId ? "messages/" + encodeURIComponent(file.eventId) + "/file" : "file/raw";
  const url = file.src || base + "/api/threads/" + encodeURIComponent(file.threadId) + "/" + route + "?path=" + encodeURIComponent(file.path);
  const token = !file.src && authFor(base);
  const response = await fetch(url, {
    headers: token ? { Authorization: "Bearer " + token } : {}, redirect: "error", signal,
  });
  if (!response.ok) throw new Error(response.status === 404 ? "找不到檔案" :
    [401,403].includes(response.status) ? "沒有存取權限，請確認裝置配對與檔案路徑" : "檔案讀取失敗");
  if (Number(response.headers.get("content-length")) > limit) {
    await response.body?.cancel();
    throw new Error("檔案超過預覽上限，請下載原檔");
  }
  return response.blob();
}

