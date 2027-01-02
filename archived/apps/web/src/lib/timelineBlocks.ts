import { stripAgentNotices, type ThreadEvent } from "@tavcode/shared";

export type Turn = { start: string; end: string; live: boolean };
type MessageBlock = { final?: boolean; type: "event"; event: ThreadEvent };
type WorkItem = MessageBlock | { type: "batch"; events: ThreadEvent[] };
type TimelineBlock =
  | MessageBlock
  | { type: "work"; id: string; items: WorkItem[]; active?: boolean; timing?: Turn };

// Threads recorded before the daemon filtered them still contain adapter banners.
function withoutAgentNotices(event: ThreadEvent): ThreadEvent {
  if (event.kind !== "assistant_delta" && event.kind !== "assistant_message") return event;
  const key = typeof event.payload.content === "string" ? "content" : "text";
  const before = String(event.payload[key] ?? "");
  const after = stripAgentNotices(before);
  return after === before ? event : { ...event, payload: { ...event.payload, [key]: after } };
}

// Pair individual runs, since a follow-up may reuse the same child thread.
function subagentPairs(events: ThreadEvent[]) {
  const pending = new Map<string, ThreadEvent>();
  const pairs = new Map<ThreadEvent, ThreadEvent>();
  for (const event of events) {
    if (event.kind !== "subagent_spawned" && event.kind !== "subagent_completed") continue;
    const child = String(event.payload.childThreadId ?? "");
    if (!child) continue;
    if (event.kind === "subagent_spawned") {
      pending.set(child, event);
    } else {
      const start = pending.get(child);
      if (!start) continue;
      pending.delete(child);
      pairs.set(start, event);
      pairs.set(event, start);
    }
  }
  return pairs;
}

function subagentResult(start: ThreadEvent, end: ThreadEvent): ThreadEvent {
  const payload = { ...end.payload };
  for (const key of ["title", "providerDriver", "providerBadge", "model"]) {
    if (start.payload[key] != null) payload[key] ??= start.payload[key];
  }
  const elapsed = Date.parse(end.createdAt) - Date.parse(start.createdAt);
  if (Number.isFinite(elapsed)) payload.durationMs ??= Math.max(0, elapsed);
  return { ...end, payload };
}

export function timelineBlocks(events: ThreadEvent[], running: boolean) {
  const blocks: TimelineBlock[] = [];
  let report: MessageBlock | undefined;
  let turn: Turn | undefined;
  let firstBatch = true;
  let turnStart = 0;
  let groupIndex = -1;
  let outputStarted = false;
  const pairs = subagentPairs(events);
  for (const original of events) {
    const event = withoutAgentNotices(original);
    const { kind, createdAt, payload } = event;
    if (kind === "form_resolved" || (event !== original && !payload.text && !payload.content)) continue;
    if (kind === "user_message" && (payload.pending || payload.cancelled)) {
      groupIndex = -1;
      blocks.push({ type: "event", event });
      continue;
    }
    if (!turn || kind === "user_message") {
      if (report) report.final = true;
      report = undefined;
      turn = { start: createdAt, end: createdAt, live: false };
      groupIndex = -1;
      firstBatch = true;
      turnStart = blocks.length;
      outputStarted = false;
      if (kind === "user_message" && payload.source === "subagent") {
        continue;
      }
    }
    // ACP also streams progress messages. Further work resumes the original clock.
    const isWork =
      kind === "thinking_delta" ||
      kind === "plan" ||
      kind === "form_request" ||
      kind === "tool_call" ||
      kind === "tool_update" ||
      kind === "subagent_spawned";
    if (isWork || kind === "error" || payload.status === "stopped") report = undefined;
    if (isWork) outputStarted = false;
    if (kind === "subagent_spawned" && pairs.has(event)) continue;
    const isText = kind === "assistant_delta" || kind === "assistant_message";
    if (isText) {
      if (!outputStarted) turn.end = String(payload._streamStartedAt ?? createdAt);
      outputStarted = true;
    } else if (!outputStarted) turn.end = createdAt;
    if (kind === "status_change" && payload.status !== "stopped") continue;
    if (isWork) {
      const group = blocks[groupIndex];
      if (group?.type === "work") {
        // Only text followed by more work belongs inside the disclosure.
        for (const progress of blocks.splice(groupIndex + 1)) {
          if (progress.type === "event") group.items.push(progress);
        }
        if (kind === "subagent_spawned") {
          group.items.push({ type: "event", event });
        } else {
          const last = group.items.at(-1);
          if (last?.type === "batch") last.events.push(event);
          else group.items.push({ type: "batch", events: [event] });
        }
      } else {
        const prefix: WorkItem[] = [];
        while (blocks.length) {
          const last = blocks.at(-1);
          if (last?.type !== "event" || !["assistant_delta", "assistant_message"].includes(last.event.kind)) break;
          prefix.unshift(last);
          blocks.pop();
        }
        groupIndex = blocks.length;
        blocks.push({
          type: "work", id: event.id, timing: firstBatch ? turn : undefined,
          items: [
            ...prefix,
            kind === "subagent_spawned" ? { type: "event", event } : { type: "batch", events: [event] },
          ],
        });
        firstBatch = false;
      }
    } else {
      if (!isText) groupIndex = -1;
      const start = pairs.get(event);
      const block: MessageBlock = { type: "event", event: start ? subagentResult(start, event) : event };
      // Older native replies have no stop reason. Only the last candidate
      // survives subsequent tools, interruption and the running-turn check.
      if (isText) report = kind === "assistant_message" && (payload.stopReason ?? "end_turn") === "end_turn"
        ? block : undefined;
      blocks.push(block);
    }
  }
  if (!running && report) report.final = true;
  if (turn) turn.live = running && !outputStarted;
  for (const [index, block] of blocks.entries()) {
    if (block.type === "work") block.active = running && index >= turnStart;
  }
  return blocks;
}
