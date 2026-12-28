import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { DaemonServer } from "../src/server.js";
import { resolveVapidSubject } from "../src/webNotifications.js";

test("resolveVapidSubject prefers env, then tunnelHostname, then default", () => {
  assert.equal(resolveVapidSubject("pc.example.com", "mailto:ops@example.com"), "mailto:ops@example.com");
  assert.equal(resolveVapidSubject("https://pc.example.com/", ""), "https://pc.example.com");
  assert.equal(resolveVapidSubject("pc.example.com", undefined), "https://pc.example.com");
  assert.equal(resolveVapidSubject("", ""), "https://github.com/tavricccc/tavcode");
  assert.equal(resolveVapidSubject("localhost", "http://insecure.example.com"), "https://github.com/tavricccc/tavcode");
});

test("push subscriptions are per endpoint, revocable, and restricted to push services", async t => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-push-"));
  const daemon = new DaemonServer({appDataDir: dir, port: 0, enableBackgroundTimers: false});
  const { url } = await daemon.start();
  t.after(async () => {
    await daemon.close();
    rmSync(dir, {force:true, recursive:true});
  });
  const key = async () => (await (await fetch(url + "/api/push/key")).json()).key;
  const publicKey = await key();
  assert.equal(publicKey.length, 87);
  assert.equal(await key(), publicKey);
  const post = (action: string, endpoint = "https://web.push.apple.com/test") =>
    fetch(url + "/api/push", { method:"POST", headers:{"Content-Type":"application/json"},
      body:JSON.stringify({action, subscription:{endpoint, keys:{auth:"a".repeat(22), p256dh:publicKey}}}) });
  assert.equal((await post("enable", "https://localhost/")).status, 400);
  for (const [action, enabled] of [["enable",true],["check",true],["disable",false],["check",false]] as const)
    assert.deepEqual(await (await post(action)).json(), {enabled});
});
