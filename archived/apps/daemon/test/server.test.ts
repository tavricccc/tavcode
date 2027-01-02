import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { after, before, describe, it } from "node:test";
import WebSocket from "ws";
import { DaemonServer } from "../src/server.js";

describe("DaemonServer HTTP & WS", () => {
  let tmpDir: string;
  let daemon: DaemonServer;
  let baseUrl: string;
  let wsUrl: string;

  before(async () => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-server-test-"));
    daemon = new DaemonServer({
      appDataDir: tmpDir,
      port: 0,
      enableBackgroundTimers: false,
      extraThemeDirs: [],
    });
    const info = await daemon.start();
    baseUrl = info.url;
    wsUrl = info.url.replace(/^http/, "ws") + "/ws";
  });

  after(async () => {
    await daemon.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("serves only files referenced by the assistant, including outside the project", async () => {
    const cwd = path.join(tmpDir, "project");
    fs.mkdirSync(cwd);
    const response = await fetch(baseUrl + "/api/threads", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ title: "File links", cwd, providerInstanceId: "inst_claude_shared" }),
    });
    const { id } = await response.json() as { id: string };
    const file = path.join(tmpDir, "測試 file.txt");
    fs.writeFileSync(file, "attachment");
    fs.writeFileSync(path.join(cwd, "sample.svg"), "<svg/>");
    const content = "[file](" + pathToFileURL(file).href + "#L5) ![image](sample.svg)";
    const event = daemon.store.appendEvent(id, "assistant_message", { content });
    const user = daemon.store.appendEvent(id, "user_message", { content });
    const get = (name: string, eventId = event.id) =>
      fetch(baseUrl + "/api/threads/" + id + "/messages/" + eventId + "/file?path=" + encodeURIComponent(name));
    const absolute = file.replaceAll("\\", "/");
    const download = await get(absolute);
    assert.equal(await download.text(), "attachment");
    assert.match(download.headers.get("content-disposition") ?? "", /^attachment/);
    assert.equal((await get(absolute, user.id)).status, 403);
    assert.equal((await get("../other.txt")).status, 403);
    const image = await get("sample.svg");
    assert.match(image.headers.get("content-type") ?? "", /^image\/svg/);
    assert.equal(await image.text(), "<svg/>");
  });

  it("serves health, bootstrap, instances, threads, and settings endpoints", async () => {
    const healthRes = await fetch(`${baseUrl}/api/health`);
    assert.equal(healthRes.status, 200);
    const health = (await healthRes.json()) as any;
    assert.equal(health.ok, true);

    const bootRes = await fetch(`${baseUrl}/api/bootstrap`);
    assert.equal(bootRes.status, 200);
    const boot = (await bootRes.json()) as any;
    assert.equal(boot.instances.length, 3);
    assert.equal(boot.runtimes.length, 3);
    assert.equal(boot.environment.id, health.environmentId);

    const instRes = await fetch(`${baseUrl}/api/instances`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        name: "nice",
        driver: "claude",
        configMode: "isolated",
      }),
    });
    assert.equal(instRes.status, 201);
    const createdInst = (await instRes.json()) as any;
    assert.equal(createdInst.name, "nice");
    assert.equal(createdInst.configMode, "isolated");

    const threadRes = await fetch(`${baseUrl}/api/threads`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        title: "Smoke Thread",
        cwd: tmpDir,
        providerInstanceId: "nice",
      }),
    });
    assert.equal(threadRes.status, 201);
    const thread = (await threadRes.json()) as any;
    assert.match(thread.id, /^thr_/);
    assert.equal(thread.providerInstanceName, "nice");

    const settingsRes = await fetch(`${baseUrl}/api/settings`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ environmentName: "my-desktop", tunnelToken: "tok_123" }),
    });
    assert.equal(settingsRes.status, 200);
    const settings = (await settingsRes.json()) as any;
    assert.equal(settings.environmentName, "my-desktop");
    assert.equal(settings.hasTunnelToken, true);
  });

  it("rejects creation after a target device changes without opening a thread", async () => {
    const count = daemon.store.listThreads().length;
    const result = await fetch(baseUrl + "/api/threads", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ environmentId: "wrong-device", providerInstanceId: "claude", cwd: tmpDir }),
    });
    assert.equal(result.status, 409);
    assert.equal(daemon.store.listThreads().length, count);
  });

  it("replays missed thread events on WebSocket connect with lastEventSeq", async () => {
    const thread = await daemon.sessions.createThread({
      title: "WS Replay Thread",
      cwd: tmpDir,
      providerInstanceId: "claude",
    });
    const e1 = daemon.store.appendEvent(thread.id, "user_message", { content: "first" });
    const e2 = daemon.store.appendEvent(thread.id, "assistant_message", { content: "second" });

    const received: any[] = [];
    await new Promise<void>((resolve, reject) => {
      const ws = new WebSocket(`${wsUrl}?lastEventSeq=${e1.seq}`);
      const timer = setTimeout(() => {
        ws.close();
        reject(new Error("Timed out waiting for WS replay"));
      }, 3000);
      ws.on("message", (data) => {
        const msg = JSON.parse(data.toString("utf8"));
        received.push(msg);
        if (msg.type === "thread_event" && msg.event.seq === e2.seq) {
          clearTimeout(timer);
          ws.close();
          resolve();
        }
      });
      ws.on("error", reject);
    });

    assert.ok(received.some((m) => m.type === "hello"));
    assert.ok(received.some((m) => m.type === "thread_event" && m.event.seq === e2.seq));
    assert.ok(!received.some((m) => m.type === "thread_event" && m.event.seq === e1.seq));
  });

  it("streams only explicit subscriptions and requests paginated resync for large gaps", async () => {
    const thread = await daemon.sessions.createThread({ cwd: tmpDir, providerInstanceId: "claude" });
    const ws = new WebSocket(wsUrl + "?subscriptions=explicit");
    const messages: any[] = [];
    const send = (type: string, extra = {}) => ws.send(JSON.stringify({ type, threadId: thread.id, ...extra }));
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => { ws.terminate(); reject(new Error("WS timeout")); }, 5000);
      let phase = 0;
      ws.on("error", reject);
      ws.on("message", raw => {
        const msg = JSON.parse(raw.toString());
        if (msg.type === "hello") {
          daemon.sessions.emitCustomEvent(thread.id, "system_notice", { message: "unsubscribed" });
          send("ping");
        } else if (msg.type === "pong") {
          if (phase++ === 0) {
            const cursor = daemon.store.appendEvent(thread.id, "system_notice", {}).seq;
            daemon.store.appendEvent(thread.id, "system_notice", { message: "missed" });
            send("subscribe_thread", { afterSeq: cursor });
            send("ping");
          } else if (phase === 2) {
            daemon.sessions.emitCustomEvent(thread.id, "system_notice", { message: "live" });
            send("unsubscribe_thread");
            send("ping");
          } else if (phase === 3) {
            daemon.sessions.emitCustomEvent(thread.id, "system_notice", { message: "closed" });
            for (let i = 0; i < 1001; i++) daemon.store.appendEvent(thread.id, "thinking_delta", { text: "x" });
            send("subscribe_thread", { afterSeq: 0 });
            send("ping");
          } else {
            clearTimeout(timer);
            ws.close();
            resolve();
          }
        } else messages.push(msg);
      });
    });
    assert.deepEqual(messages.map(m => m.event?.payload.message ?? m.type), ["missed", "live", "thread_resync"]);
  });

  it("enforces remote auth on forwarded requests while allowing health and pairing redeem", async () => {
    const blocked = await fetch(`${baseUrl}/api/bootstrap`, {
      headers: { "x-forwarded-for": "203.0.113.9" },
    });
    assert.equal(blocked.status, 401);

    const health = await fetch(`${baseUrl}/api/health`, {
      headers: { "x-forwarded-for": "203.0.113.9" },
    });
    assert.equal(health.status, 200);

    const bundleRes = await fetch(`${baseUrl}/api/peers/pair-code`, { method: "POST" });
    const bundle = (await bundleRes.json()) as { pairingCode: string };

    const redeemRes = await fetch(`${baseUrl}/api/peers/redeem`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "x-forwarded-for": "203.0.113.9",
      },
      body: JSON.stringify({ pairingCode: bundle.pairingCode }),
    });
    assert.equal(redeemRes.status, 200);
    const redeemed = (await redeemRes.json()) as { token: string };

    const authed = await fetch(`${baseUrl}/api/bootstrap`, {
      headers: {
        "x-forwarded-for": "203.0.113.9",
        Authorization: `Bearer ${redeemed.token}`,
      },
    });
    assert.equal(authed.status, 200);
  });
});
