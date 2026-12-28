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
  assert.equal((await fetch(base+"/file/raw?path=../outside", {headers})).status, 403);
  assert.equal(await (await fetch(base+"/file/raw?path=測%20試.txt", {headers})).text(), "hello");
});

test("folder entry inspect supports drill-down, extensionless files, and blocks traversal/arbitrary disk", async t => {
  const { mkdirSync } = await import("node:fs");
  const root = mkdtempSync(join(tmpdir(), "tavcode-folder-root-"));
  const workspace = join(root, "workspace");
  const outside = join(root, "outside 資料夾");
  const secret = join(root, "secret");
  mkdirSync(join(workspace, "sub dir"), { recursive: true });
  mkdirSync(join(outside, "nested"), { recursive: true });
  mkdirSync(secret, { recursive: true });
  writeFileSync(join(workspace, "Makefile"), "all:\n\techo ok\n");
  writeFileSync(join(workspace, "sub dir", "note.txt"), "inside note");
  writeFileSync(join(outside, "nested", "info.md"), "# Outside Info");
  writeFileSync(join(outside, ".env"), "SECRET=1");
  writeFileSync(join(secret, "private.txt"), "top secret");

  const daemon = new DaemonServer({ appDataDir: join(root, "appdata"), port: 0, enableBackgroundTimers: false });
  const { url } = await daemon.start();
  t.after(async () => {
    await daemon.close();
    rmSync(root, { force: true, recursive: true });
  });

  const { id } = await daemon.sessions.createThread({
    cwd: workspace, providerInstanceId: "inst_claude_shared", runtimeMode: "approval-required",
  });
  const db = daemon.store;
  const base = url + "/api/threads/" + id;
  const remote = { "cf-connecting-ip": "203.0.113.9" };
  const headers = { ...remote, authorization: "Bearer " + db.getRemoteAuthToken() };

  // Assistant mentions an outside folder (with spaces & Chinese, percent-encoded) and an extensionless file.
  const assistantMsg = db.appendEvent(id, "assistant_message", {
    content: `查看 [外部目錄](${encodeURI(outside.replace(/\\/g, "/"))}/) 與 \`Makefile\`。`,
  });
  // User tries to mention the secret folder outside workspace — must be blocked.
  const userMsg = db.appendEvent(id, "user_message", {
    content: `讀取 ${secret.replace(/\\/g, "/")}`,
  });

  // Auth is enforced on /entry
  const outsideEntryUrl = `${base}/messages/${assistantMsg.id}/entry?path=${encodeURIComponent(outside.replace(/\\/g, "/"))}`;
  assert.equal((await fetch(outsideEntryUrl, { headers: remote })).status, 401);

  // Inspecting mentioned outside folder succeeds, lists nested/, and hides .env
  const dirRes = await fetch(outsideEntryUrl, { headers });
  assert.equal(dirRes.status, 200);
  const dirData = await dirRes.json();
  assert.equal(dirData.kind, "directory");
  assert.equal(dirData.subpath, "");
  assert.equal(dirData.parentSubpath, null);
  assert.deepEqual(dirData.entries.map((e: { name: string }) => e.name), ["nested"]);

  // Drill down into nested/
  const nestedRes = await fetch(`${outsideEntryUrl}&subpath=nested`, { headers });
  assert.equal(nestedRes.status, 200);
  const nestedData = await nestedRes.json();
  assert.equal(nestedData.kind, "directory");
  assert.equal(nestedData.subpath, "nested");
  assert.equal(nestedData.parentSubpath, "");
  assert.deepEqual(nestedData.entries.map((e: { name: string }) => e.name), ["info.md"]);

  // Read file inside drilled-down folder
  const fileRes = await fetch(`${base}/messages/${assistantMsg.id}/file?path=${encodeURIComponent(outside.replace(/\\/g, "/"))}&subpath=${encodeURIComponent("nested/info.md")}`, { headers });
  assert.equal(fileRes.status, 200);
  assert.equal(await fileRes.text(), "# Outside Info");

  // Hitting /file directly on a folder returns 400 JSON instead of crashing
  const dirAsFile = await fetch(`${base}/messages/${assistantMsg.id}/file?path=${encodeURIComponent(outside.replace(/\\/g, "/"))}`, { headers });
  assert.equal(dirAsFile.status, 400);

  // Traversal escapes via subpath are blocked
  assert.equal((await fetch(`${outsideEntryUrl}&subpath=../secret`, { headers })).status, 403);
  assert.equal((await fetch(`${outsideEntryUrl}&subpath=.env`, { headers })).status, 403);
  assert.equal((await fetch(`${outsideEntryUrl}&subpath=${encodeURIComponent(secret)}`, { headers })).status, 403);

  // User message cannot open arbitrary outside folder
  const userOutside = `${base}/messages/${userMsg.id}/entry?path=${encodeURIComponent(secret.replace(/\\/g, "/"))}`;
  assert.equal((await fetch(userOutside, { headers })).status, 403);

  // Unmentioned outside folder is blocked
  const unmentioned = `${base}/messages/${assistantMsg.id}/entry?path=${encodeURIComponent(secret.replace(/\\/g, "/"))}`;
  assert.equal((await fetch(unmentioned, { headers })).status, 403);

  // Extensionless file Makefile works
  const makeEntry = await fetch(`${base}/messages/${assistantMsg.id}/entry?path=Makefile`, { headers });
  assert.equal(makeEntry.status, 200);
  assert.equal((await makeEntry.json()).kind, "file");
  const makeRaw = await fetch(`${base}/messages/${assistantMsg.id}/file?path=Makefile`, { headers });
  assert.equal(makeRaw.status, 200);
  assert.match(await makeRaw.text(), /echo ok/);

  // Workspace entry endpoint works for workspace folders and blocks outside
  const wsDir = await fetch(`${base}/entry?path=${encodeURIComponent("sub dir")}`, { headers });
  assert.equal(wsDir.status, 200);
  assert.deepEqual((await wsDir.json()).entries.map((e: { name: string }) => e.name), ["note.txt"]);
  assert.equal((await fetch(`${base}/entry?path=${encodeURIComponent("../secret")}`, { headers })).status, 403);

  // Assistant mentioning filesystem root, UNC/device paths, or sensitive dirs must be blocked
  const rootPath = process.platform === "win32" ? "C:/" : "/";
  const dangerousMsg = db.appendEvent(id, "assistant_message", {
    content: `[根目錄](${rootPath}) [設備](C:/Users/CON/a.txt)`,
  });
  assert.equal((await fetch(`${base}/messages/${dangerousMsg.id}/entry?path=${encodeURIComponent(rootPath)}`, { headers })).status, 403);
  assert.equal((await fetch(`${base}/messages/${dangerousMsg.id}/entry?path=${encodeURIComponent("\\\\server\\share\\a.txt")}`, { headers })).status, 403);
  assert.equal((await fetch(`${base}/messages/${dangerousMsg.id}/entry?path=${encodeURIComponent("\\\\?\\C:\\Windows")}`, { headers })).status, 403);
  assert.equal((await fetch(`${base}/messages/${dangerousMsg.id}/entry?path=${encodeURIComponent("C:/Users/CON/a.txt")}`, { headers })).status, 403);
  assert.equal((await fetch(`${outsideEntryUrl}&subpath=CON`, { headers })).status, 403);
});
