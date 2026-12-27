import type { ThreadEvent } from "@tavcode/shared";

type Turn = { start: string; end: string; live: boolean };
type TimelineBlock =
  | { type: "event"; event: ThreadEvent }
  | { type: "work"; events: ThreadEvent[]; timing?: Turn };

export function timelineBlocks(events: ThreadEvent[], running: boolean) {
  const blocks: TimelineBlock[] = [];
  let turn: Turn | undefined;
  let firstBatch = true;
  for (const event of events) {
    const { kind, createdAt, payload } = event;
    if (kind === "user_message" && (payload.pending || payload.cancelled)) {
      blocks.push({ type: "event", event });
      continue;
    }
    if (!turn || kind === "user_message") {
      turn = { start: createdAt, end: createdAt, live: false };
      firstBatch = true;
    }
    turn.end = createdAt;
    if (kind === "status_change" && payload.status !== "stopped") continue;
    if (kind === "thinking_delta" || kind === "tool_call" || kind === "tool_update") {
      const last = blocks.at(-1);
      if (last?.type === "work") last.events.push(event);
      else {
        blocks.push({ type: "work", events: [event], timing: firstBatch ? turn : undefined });
        firstBatch = false;
      }
    } else {
      blocks.push({ type: "event", event });
    }
  }
  if (turn) turn.live = running;
  return blocks;
}
