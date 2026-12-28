import assert from "node:assert/strict";
import { writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { pathToFileURL } from "node:url";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { DaemonServer } from "../src/server.js";

test("remote message downloads enforce authorization and event scope", async t => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-history-"));
  const daemon = new DaemonServer({appDataDir: dir, port: 0, enableBackgroundTimers: false});
  const { url } = await daemon.start();
  t.after(async () => {
    await daemon.close();
    rmSync(dir, {force:true, recursive:true});
  });
  const { id } = await daemon.sessions.createThread({
    cwd: dir, providerInstanceId: "inst_claude_shared", runtimeMode: "approval-required",
  });
  const db = daemon.store;
  db.updateThread(id, {status:"running"});
  assert.equal((await fetch(url + "/api/shutdown?forUpdate=1", {method:"POST"})).status, 409);
  db.updateThread(id, {status:"stopped"});
  writeFileSync(join(dir, "測 試.txt"), "hello");
  writeFileSync(join(dir, "photo.png"), "image");
  const msg = db.appendEvent(id, "assistant_message", {content:"[報告](測%20試.txt)"});
  const tool = db.appendEvent(id, "tool_call", {rawInput:{path:"photo.png"}});
  const base = url + "/api/threads/" + id;
  const remote = {"cf-connecting-ip":"203.0.113.5"};
  const headers = {...remote, authorization:"Bearer " + db.getRemoteAuthToken()};
  const uploaded = await fetch(url + "/api/uploads/temp?name=sample%20image.png", {
    method: "POST", headers, body: "sample",
  });
  const upload = (await uploaded.json()).files[0].path;
  t.after(() => rmSync(dirname(upload), {recursive:true, force:true}));
  const prompt = db.appendEvent(id, "user_message", {content:"[image](" + pathToFileURL(upload).href + ")"});
  const req = base + "/messages/" + prompt.id + "/file?path=" + encodeURIComponent(upload.replaceAll("\\", "/"));
  assert.equal(await (await fetch(req, {headers})).text(), "sample");
  const media = url + "/api/media?path=" + encodeURIComponent(upload);
  assert.equal((await fetch(media, {headers:remote})).status, 401);
  const thumbnail = await fetch(media, {headers});
  assert.match(thumbnail.headers.get("cache-control")!, /no-store/);
  assert.match(thumbnail.headers.get("content-security-policy")!, /sandbox/);
  assert.equal(await thumbnail.text(), "sample");
  writeFileSync(join(dir, ".env.local"), "not for preview");
  const hidden = db.appendEvent(id, "assistant_message", {content:"[settings](.env.local)"});
  assert.equal((await fetch(base+"/messages/"+hidden.id+"/file?path=.env.local", {headers})).status, 403);
  const file = base + "/messages/" + msg.id + "/file?path=測%20試.txt";
  assert.equal((await fetch(file, {headers:remote})).status, 401);
  const download = await fetch(file, {headers});
  assert.match(download.headers.get("content-disposition")!, /attachment/);
  assert.equal(await download.text(), "hello");
  assert.equal((await fetch(file+"x", {headers})).status, 403);
  const pic = await fetch(base+"/messages/"+tool.id+"/file?path=photo.png", {headers});
  assert.equal(pic.headers.get("content-type"), "image/png");
  assert.equal(await pic.text(), "image");
  assert.equal((await fetch(base+"/file/raw?path=../outside", {headers})).status, 404);
  assert.equal(await (await fetch(base+"/file/raw?path=測%20試.txt", {headers})).text(), "hello");
});
