import { bareFilePattern, messageFiles, parseFileRef, toolImagePaths, type ThreadEvent } from "@tavcode/shared";

export function mentionsFile(event: ThreadEvent, requested: string) {
  if (event.kind === "tool_call" || event.kind === "tool_update") {
    return toolImagePaths(event.payload).has(requested);
  }
  const text = String(event.payload.content ?? event.payload.text ?? "");
  if (event.kind === "user_message") {
    const attachments = event.payload.attachments;
    if (Array.isArray(attachments) && attachments.some(item => item?.path === requested)) return true;
    return [...text.matchAll(bareFilePattern)].some(match => parseFileRef(match[0])?.path === requested)
      || messageFiles(text).has(requested);
  }
  return event.kind === "assistant_message" && messageFiles(text).has(requested);
}
