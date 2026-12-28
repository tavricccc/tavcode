import assert from "node:assert/strict";
import { test } from "node:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DaemonServer } from "../src/server.js";

test("one pairing grants reciprocal access and independent client connections", async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "tav-group-"));
  const create = (name: string) => new DaemonServer({
    appDataDir: path.join(root, name), port: 0, host: "127.0.0.1",
    enableBackgroundTimers: false, extraThemeDirs: [],
  });
  const a = create("a");
  const b = create("b");
  let closed = false;
  try {
    const first = await a.start();
    const second = await b.start();
    const remote = { "cf-ray": "test" };
    const link = await fetch(first.url + "/api/peers/link", { method: "POST", headers: remote });
    assert.equal(link.status, 401);
    const bundle = b.peers.createPairingBundle();
    await assert.rejects(a.peers.linkRemotePeer({
      urls: [second.url], pairingCode: bundle.pairingCode, expectedEnvironmentId: "other",
    }), /找不到符合/);
    await a.peers.linkRemotePeer({
      urls: [first.url, second.url], pairingCode: bundle.pairingCode, expectedEnvironmentId: bundle.environmentId,
    });
    const grant = async (url: string) => {
      const response = await fetch(url + "/api/peers/connections");
      assert.equal(response.status, 200);
      return (await response.json() as { id: string; token: string }[])[0];
    };
    const read = async (url: string, token: string) => fetch(url + "/api/bootstrap", {
      headers: { ...remote, Authorization: "Bearer " + token },
    });
    const forA = await grant(second.url);
    const forB = await grant(first.url);
    assert.equal(forA.id, a.store.getEnvironmentId());
    assert.equal(forB.id, b.store.getEnvironmentId());
    assert.notEqual(forB.token, b.store.getRemoteAuthToken());
    assert.equal((await read(first.url, forA.token)).status, 200);
    assert.equal((await read(second.url, forA.token)).status, 401);
    await a.close();
    closed = true;
    assert.equal((await read(second.url, forB.token)).status, 200);
    b.peers.deletePeer(forA.id);
    assert.equal((await read(second.url, forB.token)).status, 401);
  } finally {
    if (!closed) await a.close();
    await b.close();
    fs.rmSync(root, { recursive: true, force: true });
  }
});
