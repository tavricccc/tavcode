import assert from "node:assert/strict";
import test from "node:test";
import { DaemonSocket } from "./src/lib/daemonSocket.ts";

test("resumes from the last accepted sequence, probes on wake and retires stale timers", t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const sockets = [];
  class Socket {
    static OPEN = 1;
    readyState = Socket.OPEN;
    sent = [];
    constructor() { sockets.push(this); }
    receive(data) { this.onmessage({ data: JSON.stringify(data) }); }
    send(data) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  Object.assign(globalThis, {
    WebSocket: Socket, document: new EventTarget(),
    window: Object.assign(new EventTarget(), { setTimeout, clearTimeout }),
  });
  const messages = [];
  const client = new DaemonSocket({ url: () => "ws://test", onMessage: m => messages.push(m) });
  client.subscribeThread("a", 10);
  client.connect();
  const first = sockets[0];
  assert.equal(client.connected, false);
  first.receive({ type: "hello" });
  assert.equal(first.sent[0].afterSeq, 10);
  for (const [threadId, seq] of [["a", 12], ["a", 10], ["b", 15]]) {
    first.receive({ type: "thread_event", event: { threadId, seq } });
  }
  assert.equal(messages.length, 2);
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(first.sent.at(-1).type, "ping");
  t.mock.timers.tick(10000);
  assert.equal(client.connected, false);
  window.dispatchEvent(new Event("online"));
  const second = sockets[1];
  second.receive({ type: "hello", supportsThreadResync: true });
  assert.equal(second.sent[0].afterSeq, 12);
  t.mock.timers.tick(800);
  assert.equal(sockets.length, 2);
  client.subscribeThread("b", 0);
  client.unsubscribeThread("a");
  second.onclose();
  t.mock.timers.tick(800);
  sockets[2].receive({ type: "hello" });
  assert.deepEqual(sockets[2].sent, []);
  assert.deepEqual(messages.at(-2), { type: "thread_resync", threadId: "b" });
  client.dispose();
  t.mock.timers.tick(60000);
  assert.equal(sockets.length, 3);
});

import { mergeThreadSnapshot } from "./src/lib/threadSnapshot.ts";

test("late snapshots preserve concurrent additions, changes and deletions", () => {
  const row = (id, n, environmentId = "pc") => ({ id, environmentId, updatedAt: new Date(n).toISOString() });
  const initial = [row("live", 1), row("deleted", 1), row("removed-offline", 1)];
  const incoming = [row("live", 2), row("deleted", 1), row("from-disk", 1)];
  const current = [row("live", 3), row("other", 4, "laptop"), row("new", 5), initial[2]];
  assert.deepEqual(mergeThreadSnapshot("pc", incoming, initial, current), [
    current[2], current[1], current[0], incoming[2],
  ]);
});
