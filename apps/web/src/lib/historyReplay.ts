import type { ThreadEvent } from "@tavcode/shared";

// Older clients persisted ACP session/load replays after a stop. Unlike live
// deltas, each replay chunk contains a complete earlier assistant message.
export function withoutHistoryReplay(events: ThreadEvent[]) {
  const result: ThreadEvent[] = [];
  const previous = new Set<string>();
  let partial = "";
  let stopped = false;
  for (let i = 0; i < events.length; i++) {
    const event = events[i];
    if (event.kind === "assistant_delta") partial += String(event.payload.text ?? "");
    if (event.kind === "assistant_message") {
      previous.add(String(event.payload.content ?? ""));
      partial = "";
    }
    if (event.kind === "status_change" && event.payload.status === "stopped") {
      if (partial) previous.add(partial);
      stopped = true;
    }
    result.push(event);
    if (event.kind !== "user_message") continue;
    partial = "";
    if (!stopped) continue;
    stopped = false;
    let matches = 0;
    let end = i;
    let buffered = "";
    for (let j = i + 1; j < events.length; j++) {
      const next = events[j];
      if (next.kind === "assistant_delta") {
        const text = String(next.payload.text ?? "");
        if (!text || !previous.has(text)) break;
        matches++;
        buffered += text;
        end = j;
      } else if (next.kind === "assistant_message" && next.payload.content === buffered) {
        buffered = "";
        end = j;
      } else if (!["tool_call", "tool_update", "thinking_delta"].includes(next.kind)) break;
    }
    if (matches < 2) continue;
    i = end;
    // The final replay chunk may have been joined to the first live reply.
    if (buffered) {
      for (let j = end + 1; j < events.length; j++) {
        const next = events[j];
        if (next.kind === "assistant_delta") continue;
        if (next.kind === "assistant_message" && String(next.payload.content).startsWith(buffered)) {
          result.push({ ...next, payload: { ...next.payload, content: String(next.payload.content).slice(buffered.length) } });
          i = j;
        }
        break;
      }
    }
  }
  return result;
}
