import test from "node:test";
import assert from "node:assert/strict";
import { turnImages } from "./src/lib/conversationFiles.ts";
import { mergeEvent } from "./src/lib/mergeEvent.ts";
import { delimited, archivePreview } from "./src/lib/documentPreview.ts";
import { zipSync } from "fflate";
import { messageFiles, parseFileRef } from "@tavcode/shared";
import { formatInlineFileToken } from "./src/lib/composerDom.ts";
import { responseBlob } from "./src/lib/responseBlob.ts";

test("preview limits apply to actual bytes even without a reliable length header", async () => {
  for (const headers of [{}, {"Content-Length":"1"}, {"Content-Length":"100"}]) {
    await assert.rejects(responseBlob(new Response("abcd",{headers}),3), /超過預覽上限/);
  }
  const blob = await responseBlob(new Response("abcd",{headers:{"Content-Type":"image/png"}}),4);
  assert.equal(blob.type,"image/png");
  assert.equal(await blob.text(),"abcd");
  assert.equal((await responseBlob(new Response("abcd"),Infinity)).size,4);
});

test("composer file references round-trip punctuation and preserve source locations", () => {
  for (const file of ["C:/報告(新版).png", "C:/docs/a&b.png", "C:/完成 100%.txt", "/tmp/無副檔名"]) {
    assert.deepEqual([...messageFiles(formatInlineFileToken(file))], [file]);
  }
  const ref = parseFileRef("file:///C:/a%20b.ts#L30-L33");
  assert.deepEqual([ref.path,ref.line,ref.endLine], ["C:/a b.ts",30,33]);
  assert.equal(parseFileRef("code.ts","名稱:87").line, 87);
  assert.deepEqual([...messageFiles("C:/test.ts:12:4")], ["C:/test.ts"]);
});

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

test("successive tool snapshots survive content replacement and mirrored raw output", () => {
  const events = [];
  const add = (id, payload) => mergeEvent(events, {id, threadId:"t",
    kind:id === "a" ? "tool_call" : "tool_update", payload:{toolCallId:"read", ...payload}});
  const photo = data => ({type:"image", mimeType:"image/png", data});
  add("a", {rawInput:{path:"chart.png"}});
  add("b", {content:[photo("YQ==")], rawOutput:[photo("YQ==")]});
  add("c", {content:[photo("Yg==")], rawOutput:[photo("Yg==")]});
  add("d", {content:[], rawOutput:{status:"complete"}});
  assert.deepEqual(turnImages(events).get("").map(f => [f.path, f.src]), [
    ["chart.png", "data:image/png;base64,YQ=="],
    ["chart.png", "data:image/png;base64,Yg=="],
  ]);
});
