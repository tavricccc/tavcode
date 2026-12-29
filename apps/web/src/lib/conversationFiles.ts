import { messageFiles, parseFileRef, toolImagePaths, type FileRefKind, type ThreadEvent } from "@tavcode/shared";

export type ConversationFile = {
  threadId: string;
  eventId?: string;
  path: string;
  subpath?: string;
  src?: string;
  named?: boolean;
  kind?: FileRefKind;
  line?: number;
  endLine?: number;
};
export const fileName = (file: ConversationFile) => {
  const target = file.subpath || file.path;
  if (target === "/" || /^[a-z]:\/?$/i.test(target)) return target;
  const trimmed = target.replace(/[\\/]+$/, "");
  return trimmed.split(/[\\/]/).pop() || "image";
};
export const previewEnabled = () => localStorage.getItem("tavcode.filePreview") !== "off";

const cache = new WeakMap<ThreadEvent, ConversationFile[]>();
export function eventImages(event: ThreadEvent) {
  const cached = cache.get(event);
  if (cached) return cached;
  const { threadId, id: eventId, kind, payload } = event;
  const result: ConversationFile[] = [];
  const tool = kind === "tool_call" || kind === "tool_update";
  const paths = tool ? [...toolImagePaths(payload)] : [];
  const seen = new Set<string>();
  function collect(value: unknown, depth = 0) {
    if (!value || typeof value !== "object" || depth > 6) return;
    const item = value as Record<string, unknown>;
    const mime = String(item.mimeType ?? item.media_type ?? "");
    const src = typeof item.dataUrl === "string" ? item.dataUrl :
      typeof item.data === "string" && mime.startsWith("image/") ? "data:" + mime + ";base64," + item.data : "";
    if (/^data:image\//i.test(src)) {
      if (seen.has(src)) return;
      seen.add(src);
      const path = paths[result.length] || String(item.name || "image-" + (result.length + 1) + "." + (src.split(";",1)[0].slice(11).split("+")[0] || "png"));
      result.push({ threadId, eventId, path, src, named: Boolean(paths[result.length]) });
    } else for (const child of Object.values(item)) collect(child, depth + 1);
  }
  if (tool) {
    collect(payload.content);
    collect(payload.rawOutput);
    for (const path of paths.slice(result.length)) {
      const source = (payload._imageEvents as Record<string,string> | undefined)?.[path];
      result.push({ threadId, eventId: source || eventId, path });
    }
  } else if (kind === "assistant_message" || kind === "user_message") {
    collect(payload.images ?? payload.attachments);
    if (Array.isArray(payload.attachments)) {
      for (const att of payload.attachments) {
        if (att?.path && !att.dataUrl && att.mimeType?.startsWith("image/")) {
          result.push({ threadId, eventId, path: att.path });
        }
      }
    }
    const text = String(payload.content ?? payload.text ?? "");
    const external = new Set<string>();
    const refs = messageFiles(text, external);
    if (kind === "assistant_message") {
      for (const src of external) result.push({ threadId, eventId, src, path: src.startsWith("data:") ? "image.png" : new URL(src).pathname.split("/").pop() || "image" });
    }
    for (const path of refs) {
      if (parseFileRef(path)?.image) result.push({ threadId, eventId, path });
    }
  }
  cache.set(event, result);
  return result;
}

function addImage(images: Map<string, ConversationFile>, image: ConversationFile) {
  const key = image.src && !image.named ? image.src : image.path;
  const existing = images.get(key);
  if (!existing?.src) images.set(key, image);
  else if (image.src && existing.src !== image.src) images.set(image.src, image);
}

// Tool updates replace content in the timeline. Keep the earlier snapshots
// alongside the merged event without duplicating the full tool payload.
export function preserveToolImages(previous: ThreadEvent, merged: ThreadEvent) {
  const before = eventImages(previous);
  if (!before.length) return;
  const images = new Map<string, ConversationFile>();
  for (const item of before) addImage(images, item);
  for (const item of eventImages(merged)) addImage(images, item);
  cache.set(merged, [...images.values()]);
}

export function turnImages(events: ThreadEvent[]) {
  const groups = new Map<string, ConversationFile[]>();
  let images = new Map<string, ConversationFile>();
  function flush(before: string) {
    if (images.size) groups.set(before, [...images.values()]);
    images = new Map();
  }
  for (const event of events) {
    if (event.kind === "user_message" && event.payload.source !== "subagent") {
      flush(event.id);
      // User-attached images render directly inside the user bubble, not in the assistant gallery below.
      continue;
    }
    for (const image of eventImages(event)) addImage(images, image);
  }
  flush("");
  return groups;
}
