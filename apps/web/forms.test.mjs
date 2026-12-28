import test from "node:test";
import assert from "node:assert/strict";
import { mergeEvent } from "./src/lib/mergeEvent.ts";
import { timelineBlocks } from "./src/lib/timelineBlocks.ts";

test("native forms replace their fallback and resolving does not split text", () => {
  const events = [];
  const add = (kind, payload, id) => mergeEvent(events, {kind, payload, id});
  add("assistant_delta", {text:"Question"}, "fallback");
  add("form_request", {replacesChunk:"fallback"}, "form");
  add("assistant_delta", {text:"目前"});
  add("form_resolved", {});
  add("assistant_delta", {text:"已完成"});
  add("assistant_message", {content:"目前已完成"});
  const blocks = timelineBlocks(events, false);
  assert.equal(blocks.length, 2);
  assert.equal(blocks[0].items[0].events[0].kind, "form_request");
  assert.equal(blocks[1].event.payload.content, "目前已完成");
});
