import { toolImagePaths, type ThreadEvent } from "@tavcode/shared";
import { preserveToolImages } from "./conversationFiles.ts";

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return Boolean(v && typeof v === "object" && !Array.isArray(v));
}

function isEmptyPlainObject(v: unknown): boolean {
  return isPlainObject(v) && Object.keys(v).length === 0;
}

const GENERIC_TOOL_TITLES = new Set([
  "terminal",
  "bash",
  "load skill",
  "skill",
  "read",
  "read file",
  "edit",
  "write",
  "search",
  "find",
  "grep",
  "glob",
  "run command",
  "execute",
  "執行工具",
]);

function isGenericToolTitle(title: unknown): boolean {
  return typeof title === "string" && GENERIC_TOOL_TITLES.has(title.trim().toLowerCase());
}

// The caller owns the working array. Shared event objects are immutable.
export function mergeEvent(nextList: ThreadEvent[], event: ThreadEvent): void {
  // The native daemon gives each contiguous stream one stable event id.
  // HTTP history and WS catch-up can overlap, including after the final row.
  if (event.payload._streamKey === event.id && event.id) {
    const index = nextList.findLastIndex(item => item.id === event.id);
    if (index >= 0) {
      const old = nextList[index];
      if (old.seq > 0) return;
      if (event.seq > 0) {
        nextList[index] = { ...event, payload: { ...event.payload, _streamStartedAt: old.createdAt, _streamId: old.id } };
      } else {
        const before = Number(old.payload._chunk);
        const chunk = Number(event.payload._chunk);
        if (chunk < before || (chunk === before && !event.payload._snapshot)) return;
        const text = (event.payload._snapshot ? "" : String(old.payload.text ?? "")) + String(event.payload.text ?? "");
        nextList[index] = { ...event, payload: { ...event.payload, text } };
      }
      return;
    }
  }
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
      // If a persisted snapshot (seq > 0) arrives for the same live stream id, replace instead of duplicating.
      const replaceLive = event.kind === "thinking_delta" && event.seq > 0 && last.seq === 0 && event.id === last.id;
      nextList[nextList.length - 1] = {
        ...last,
        seq: event.seq || last.seq,
        payload: { ...last.payload, text: replaceLive ? text : String(last.payload.text ?? "") + text },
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
    if (event.kind === "tool_update") {
      for (let i = nextList.length - 1; i >= 0; --i) {
        const { kind, payload, id: evtId } = nextList[i];
        if (kind !== "tool_call" && kind !== "tool_update") continue;
        const targetId = payload.toolCallId ?? payload.callId ?? payload.id;
        if ((id != null && targetId === id) || (id == null && evtId === event.id)) {
          index = i;
          break;
        }
      }
    }
    const call = nextList[index] ?? event;
    // ACP tool_call_update omits or null-serializes unchanged optional fields; preserve existing values.
    const payload: Record<string, unknown> = { ...call.payload };
    for (const [key, value] of Object.entries(event.payload)) {
      if (value === undefined || value === null) {
        if (!(key in payload)) payload[key] = value;
        continue;
      }
      if (key === "rawInput" && isEmptyPlainObject(value) && isPlainObject(payload.rawInput) && Object.keys(payload.rawInput).length > 0) {
        continue;
      }
      if ((key === "content" || key === "locations") && Array.isArray(value) && value.length === 0 && Array.isArray(payload[key]) && (payload[key] as unknown[]).length > 0) {
        continue;
      }
      if (key === "title" && typeof value === "string") {
        const nextTitle = value.trim();
        const prevTitle = typeof payload.title === "string" ? payload.title.trim() : "";
        if (!nextTitle) continue;
        if (prevTitle && !isGenericToolTitle(prevTitle) && isGenericToolTitle(nextTitle)) continue;
      }
      payload[key] = value;
    }
    if (index >= 0) {
      const paths = toolImagePaths(event.payload);
      if (paths.size) payload._imageEvents = {
        ...(call.payload._imageEvents as Record<string, string>),
        ...Object.fromEntries([...paths].map(path => [path, event.id])),
      };
    }
    const meta = event.payload._meta as {
      terminal_output_delta?: { data?: string };
      terminal_output?: { data?: string };
    } | undefined;
    const delta = meta?.terminal_output_delta?.data;
    if (delta) payload.terminalOutput = String(call.payload.terminalOutput ?? "") + delta;
    else if (typeof meta?.terminal_output?.data === "string" && meta.terminal_output.data) {
      payload.terminalOutput = meta.terminal_output.data;
    }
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
    if (event.kind === "assistant_message" && !event.payload._streamKey && last?.kind === "assistant_delta") {
      nextList[nextList.length - 1] = {
        ...event,
        payload: { ...event.payload, _streamStartedAt: last.createdAt, _streamId: last.id },
      };
    } else nextList.push(event);
  }
  nextList.push(...waiting);
}
