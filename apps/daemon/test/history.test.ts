import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { DaemonServer } from "../src/server.js";

test("recent history retains navigation, commands and complete interactive turns", async t => {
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
  const commands = db.appendEvent(id, "status_change", {status:"commands"});
  for (let i = 0; i < 22; i++) {
    const msg = db.appendEvent(id, "user_message", {content: String(i), pending:i === 19, attachments:[{ dataUrl:"large" }]});
    if (i === 19) db.appendEvent(id, "status_change", {status:"started", messageId:msg.id});
    db.appendEvent(id, "assistant_message", {content:"answer"});
  }
  const endpoint = url + "/api/threads/" + id + "/history";
  const response = await fetch(endpoint);
  assert.equal(response.headers.get("content-encoding"), "gzip");
  const page = await response.json();
  assert.equal(page.events[0].payload.content, "18");
  assert.equal(page.commands.id, commands.id);
  assert.equal(page.turns.length, 18);
  assert.ok(page.turns.every((e: any) => !e.payload.attachments));
  const original = db.getThreadEvents(id);
  db.appendEvent(id, "form_request", {requestId:"question"});
  for (let i = 0; i < 6; i++) db.appendEvent(id, "user_message", {content:"more"});
  assert.ok(db.getThreadPage(id).events.some(e => e.kind === "form_request"));
  const events = page.events;
  let before = page.before;
  while (before) {
    const older = db.getThreadPage(id, before);
    assert.ok(older.before < before);
    before = older.before;
    events.unshift(...older.events);
  }
  assert.deepEqual(events, original);
  assert.equal((await fetch(endpoint + "?before=-1")).status, 400);
});
