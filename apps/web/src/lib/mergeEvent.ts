import { toolImagePaths, type ThreadEvent } from "@tavcode/shared";
import { preserveToolImages } from "./conversationFiles.ts";

// The caller owns the working array. Shared event objects are immutable.
export function mergeEvent(nextList: ThreadEvent[], event: ThreadEvent): void {
  // Keep waiting bubbles below live output until the corresponding prompt starts.
  let split = nextList.length;
  while (split && nextList[split - 1].kind === "user_message" && nextList[split - 1].payload.pending) split--;
  const waiting = nextList.splice(split);
  const last = nextList.at(-1);
  if (event.kind === "form_request" && event.payload.replacesChunk === last?.id && last?.kind === "assistant_delta") {
    nextList.pop();
  }
  if (event.kind === "form_resolved" && last?.kind === "assistant_delta") {
    // A form may resolve in the middle of a streamed sentence.
    nextList.splice(nextList.length - 1, 0, event);
  } else if (event.kind === "status_change" && event.payload.messageId) {
    const index = waiting.findIndex(item => item.id === event.payload.messageId);
    if (index >= 0) {
      const [item] = waiting.splice(index, 1);
      if (event.payload.status !== "withdrawn") {
        nextList.push({ ...item, createdAt: event.createdAt, payload: { ...item.payload, pending: false, cancelled: event.payload.status === "cancelled" } });
      }
    }
  } else if (event.kind === "user_message" && event.payload.pending) {
    waiting.push(event);
  } else if (event.kind === "assistant_delta" || event.kind === "thinking_delta") {
    const text = String(event.payload.text ?? event.payload.delta ?? "");
    if (last?.kind === event.kind && last.payload._streamKey === event.payload._streamKey) {
      nextList[nextList.length - 1] = {
        ...last,
        seq: event.seq,
        payload: { ...last.payload, text: String(last.payload.text ?? "") + text },
      };
    } else nextList.push({ ...event, payload: { ...event.payload, text } });
  } else if (event.kind === "plan") {
    // Every ACP plan replaces the previous list for this turn.
    let index = nextList.length - 1;
    while (index >= 0 && !["user_message", "plan"].includes(nextList[index].kind)) index--;
    if (nextList[index]?.kind === "plan") nextList[index] = { ...event, id: nextList[index].id };
    else nextList.push(event);
  } else if (event.kind === "tool_update" || event.kind === "tool_call") {
    const id = event.payload.toolCallId ?? event.payload.callId ?? event.payload.id;
    let index = -1;
    if (event.kind === "tool_update" && id != null) {
      for (let i = nextList.length - 1; i >= 0; --i) {
        const { kind, payload } = nextList[i];
        if ((kind === "tool_call" || kind === "tool_update") &&
            (payload.toolCallId ?? payload.callId ?? payload.id) === id) {
          index = i;
          break;
        }
      }
    }
    const call = nextList[index] ?? event;
    // ACP tool_call_update omits or null-serializes unchanged optional fields; preserve existing values.
    const payload: Record<string, unknown> = { ...call.payload };
    for (const [key, value] of Object.entries(event.payload)) {
      if (value !== undefined && value !== null) payload[key] = value;
      else if (!(key in payload)) payload[key] = value;
    }
    if (index >= 0) {
      const paths = toolImagePaths(event.payload);
      if (paths.size) payload._imageEvents = {
        ...(call.payload._imageEvents as Record<string, string>),
        ...Object.fromEntries([...paths].map(path => [path, event.id])),
      };
    }
    const delta = (event.payload._meta as { terminal_output_delta?: { data?: string } })
      ?.terminal_output_delta?.data;
    if (delta) payload.terminalOutput = String(call.payload.terminalOutput ?? "") + delta;
    const merged = { ...call, payload };
    if (index >= 0) preserveToolImages(call, merged);
    nextList[index < 0 ? nextList.length : index] = merged;
  } else if (event.kind === "approval_resolved") {
    const index = nextList.findIndex(
      (e) => e.kind === "approval_request" && e.payload.requestId === event.payload.requestId,
    );
    if (index >= 0) {
      const request = nextList[index];
      nextList[index] = {
        ...request,
        payload: { ...request.payload, resolved: true, decision: event.payload.decision },
      };
    }
  } else {
    if (event.kind === "error" || (event.kind === "status_change" && event.payload.status === "stopped")) {
      // A daemon restart can leave prompts without individual resolution events.
      for (let i = nextList.length - 1; i >= 0; i--) {
        const item = nextList[i];
        if (item.kind === "user_message" && !item.payload.cancelled) break;
        if (item.kind === "approval_request" && !item.payload.resolved) {
          nextList[i] = { ...item, payload: { ...item.payload, resolved: true, decision: "deny" } };
        } else if (item.kind === "secret_request") {
          nextList[i] = { ...item, payload: { ...item.payload, interrupted: true } };
        }
      }
      for (const item of waiting.splice(0)) {
        nextList.push({ ...item, payload: { ...item.payload, pending: false, cancelled: true } });
      }
    }
    if (event.kind === "assistant_message" && last?.kind === "assistant_delta") {
      nextList[nextList.length - 1] = {
        ...event,
        payload: { ...event.payload, _streamStartedAt: last.createdAt, _streamId: last.id },
      };
    } else nextList.push(event);
  }
  nextList.push(...waiting);
}
