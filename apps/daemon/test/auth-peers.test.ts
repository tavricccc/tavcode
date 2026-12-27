import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { IncomingMessage } from "node:http";
import { describe, it } from "node:test";
import { isAuthorizedRequest, isDirectLocalRequest } from "../src/auth/middleware.js";
import { DaemonStore } from "../src/db/store.js";
import { PeerManager } from "../src/peers/manager.js";
import { TunnelManager } from "../src/tunnel/manager.js";

function fakeReq(opts: {
  remoteAddress?: string;
  headers?: Record<string, string>;
  url?: string;
}): IncomingMessage {
  return {
    socket: { remoteAddress: opts.remoteAddress ?? "127.0.0.1" },
    headers: opts.headers ?? {},
    url: opts.url ?? "/api/bootstrap",
  } as unknown as IncomingMessage;
}

describe("Auth & Peers", () => {
  it("bypasses auth on direct loopback and enforces token on remote or tunneled requests", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-auth-test-"));
    const store = new DaemonStore(path.join(dir, "auth.db"));
    try {
      const token = store.getRemoteAuthToken();
      assert.equal(isDirectLocalRequest(fakeReq({ remoteAddress: "127.0.0.1" })), true);
      assert.equal(
        isDirectLocalRequest(fakeReq({ remoteAddress: "127.0.0.1", headers: { "cf-connecting-ip": "203.0.113.5" } })),
        false,
      );
      assert.equal(isAuthorizedRequest(fakeReq({ remoteAddress: "127.0.0.1" }), store), true);
      assert.equal(isAuthorizedRequest(fakeReq({ remoteAddress: "192.168.1.25" }), store), false);
      assert.equal(
        isAuthorizedRequest(fakeReq({ remoteAddress: "192.168.1.25", headers: { authorization: `Bearer ${token}` } }), store),
        true,
      );
      assert.equal(
        isAuthorizedRequest(
          fakeReq({
            remoteAddress: "127.0.0.1",
            headers: { "cf-ray": "abc", cookie: `tavcode_session=${encodeURIComponent(token)}` },
          }),
          store,
        ),
        true,
      );
    } finally {
      store.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("generates single-use pairing codes and races candidate URLs", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-peer-test-"));
    const store = new DaemonStore(path.join(dir, "peer.db"));
    try {
      const peers = new PeerManager(store, new TunnelManager(store));
      const bundle = peers.createPairingBundle(60_000);
      assert.equal(bundle.environmentId, store.getEnvironmentId());
      assert.ok(bundle.pairingCode.length >= 6);

      const redeemed = peers.redeemPairingCode(bundle.pairingCode);
      assert.equal(redeemed.token, store.getRemoteAuthToken());

      // Code is single-use
      assert.throws(() => peers.redeemPairingCode(bundle.pairingCode), /Invalid or expired/);

      // Racing resolves fastest healthy URL
      const winner = await peers.raceUrls(
        ["http://slow", "http://fast"],
        async (url) => {
          if (url === "http://slow") {
            await new Promise((r) => setTimeout(r, 80));
            return url;
          }
          return url;
        },
      );
      assert.equal(winner, "http://fast");
    } finally {
      store.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
