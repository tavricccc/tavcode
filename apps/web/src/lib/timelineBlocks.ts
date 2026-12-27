import type { ThreadEvent } from "@tavcode/shared";

type Turn = { start: string; end: string; live: boolean };
type MessageBlock = { type: "event"; event: ThreadEvent };
type WorkItem = MessageBlock | { type: "batch"; events: ThreadEvent[] };
type TimelineBlock =
  | MessageBlock
  | { type: "work"; id: string; items: WorkItem[]; active?: boolean; timing?: Turn };

export function timelineBlocks(events: ThreadEvent[], running: boolean) {
  const blocks: TimelineBlock[] = [];
  let turn: Turn | undefined;
  let firstBatch = true;
  let groupIndex = -1;
  let outputStarted = false;
  for (const event of events) {
    const { kind, createdAt, payload } = event;
    if (kind === "user_message" && (payload.pending || payload.cancelled)) {
      groupIndex = -1;
      blocks.push({ type: "event", event });
      continue;
    }
    if (!turn || kind === "user_message") {
      turn = { start: createdAt, end: createdAt, live: false };
      groupIndex = -1;
      firstBatch = true;
      outputStarted = false;
    }
    // ACP also streams progress messages. Further work resumes the original clock.
    const isWork = kind === "thinking_delta" || kind === "tool_call" || kind === "tool_update";
    if (isWork) outputStarted = false;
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
        const last = group.items.at(-1);
        if (last?.type === "batch") last.events.push(event);
        else group.items.push({ type: "batch", events: [event] });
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
          items: [...prefix, { type: "batch", events: [event] }],
        });
        firstBatch = false;
      }
    } else {
      if (!isText) groupIndex = -1;
      blocks.push({ type: "event", event });
    }
  }
  if (turn) turn.live = running && !outputStarted;
  for (const block of blocks) {
    if (block.type === "work" && block.timing) block.active = running && block.timing === turn;
  }
  return blocks;
}
