import test from "node:test";
import assert from "node:assert/strict";
import { turnImages } from "./src/lib/conversationFiles.ts";
import { mergeEvent } from "./src/lib/mergeEvent.ts";
import { delimited, archivePreview } from "./src/lib/documentPreview.ts";
import { zipSync } from "fflate";

test("tool snapshots win over paths in the same turn, including merged tool results", () => {
  const events = [];
  const add = (id,kind,payload) => mergeEvent(events, {id,kind,payload,threadId:"t"});
  add("a","user_message",{});
  add("b","tool_call",{toolCallId:"x",rawInput:{path:"photo.png"}});
  add("c","tool_update",{toolCallId:"x",content:[{type:"content",content:{type:"image",mimeType:"image/png",data:"YWJj"}}]});
  add("d","assistant_message",{content:"![photo](photo.png) [another](other.webp)"});
  add("e","user_message",{});
  add("f","assistant_message",{content:"![photo](photo.png)"});
  const groups = turnImages(events);
  assert.deepEqual(groups.get("e").map(f=>f.path), ["photo.png","other.webp"]);
  assert.equal(groups.get("e")[0].src,"data:image/png;base64,YWJj");
  assert.equal(groups.get("")[0].eventId,"f");
});

test("quoted tables and ZIP previews", () => {
  assert.deepEqual(delimited('a,"b,c"\r\n"d""e",f',","), [["a","b,c"],['d"e',"f"]]);
  assert.equal(archivePreview(zipSync({"hello.txt":new Uint8Array()}),"zip")[0].text,"hello.txt");
});
