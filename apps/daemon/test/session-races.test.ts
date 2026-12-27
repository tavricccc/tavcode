import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { DaemonServer } from "../src/server.js";

async function fixture(t: TestContext) {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-races-"));
  const daemon = new DaemonServer({ appDataDir: dir, port: 0, enableBackgroundTimers: false });
  await daemon.start();
  t.after(async () => {
    await daemon.close();
    rmSync(dir, { force: true, recursive: true });
  });
  const { id } = await daemon.sessions.createThread({
    cwd: dir, providerInstanceId: "inst_claude_shared", runtimeMode: "approval-required",
  });
  const events = () => daemon.store.getThreadEvents(id);
  const status = () => daemon.store.getThread(id)?.status;
  return { daemon, id, events, status, sessions: daemon.sessions };
}

async function until(condition: () => boolean) {
  for (let i = 0; i < 300; i++) {
    if (condition()) return;
    await delay(10);
  }
  assert.fail("timed out waiting for ACP");
}

const runtime = {
  command: process.execPath,
  args: ["-e", `
    const send = msg => console.log(JSON.stringify({ jsonrpc: "2.0", ...msg }));
    const reply = (id, result) => send({ id, result });
    let pending;
    require("node:readline").createInterface({input:process.stdin}).on("line", line => {
      const { id, method, params, result } = JSON.parse(line);
      if (method === "session/new") return reply(id, {sessionId:"s"});
      if (method === "session/prompt") {
        const text = params.prompt[0].text.split("\\n").pop();
        if (text === "approve") {
          pending = id;
          for (const n of [20,21]) send({id:n, method:"session/request_permission",
            params:{sessionId:"s", options:[{optionId:"once",kind:"allow_once"}]}});
          return;
        }
        if (text === "fail") return send({id,error:{code:-32000,message:"fixture error"}});
        send({method:"session/update",params:{ sessionId:"s",
          update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text}}}});
        return reply(id, {stopReason:"end_turn"});
      }
      if (!method && result) {
        if (id === 21) reply(pending, {stopReason:"end_turn"});
        return;
      }
      if (id != null) reply(id, {});
    });`],
};

test("simultaneous sends reserve one runtime and allow withdrawal while it starts", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  const gate = Promise.withResolvers<typeof runtime>();
  let starts = 0;
  daemon.runtimes.resolveExecutable = () => { starts++; return gate.promise; };
  const sends = await Promise.all(["first", "second", "third"].map(content => sessions.sendMessage(id, { content })));
  const removed = sessions.withdrawQueuedMessage(id, events().filter(e => e.kind === "user_message").at(-1)!.id);
  gate.resolve(runtime);
  assert.deepEqual(sends.map(s => s.queued), [false, true, true]);
  assert.equal(removed?.content, "third");
  await until(() => status() === "idle");
  assert.equal(starts, 1);
  assert.deepEqual(events().filter(e => e.kind === "assistant_message").map(e => e.payload.content), ["first", "second"]);
});

test("stopping during discovery invalidates that launch even after a new send", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  const gate = Promise.withResolvers<null>();
  daemon.runtimes.resolveExecutable = () => gate.promise;
  await sessions.sendMessage(id, { content: "old" });
  await sessions.stopSession(id);
  daemon.runtimes.resolveExecutable = async () => runtime;
  await sessions.sendMessage(id, { content: "new" });
  await until(() => status() === "idle");
  gate.resolve(null);
  await delay(10);
  assert.equal(status(), "idle");
  assert.equal(events().some(e => e.kind === "error"), false);
});

test("approvals and secret requests stay pending independently and stop cancels all", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  daemon.runtimes.resolveExecutable = async () => runtime;
  await sessions.sendMessage(id, { content: "approve" });
  const approvals = () => events().filter(e => e.kind === "approval_request");
  await until(() => approvals().length === 2);
  const requestId = String(approvals()[0].payload.requestId);
  assert.ok(sessions.approve(id, { requestId, decision: "approve" }));
  assert.equal(status(), "needs_approval");
  const secret = sessions.requestSecret(id, { label: "test", timeoutMs: 1000, delivery: "value" });
  await sessions.stopSession(id);
  assert.equal((await secret).status, "cancelled");
  assert.equal(status(), "stopped");
  assert.equal(events().filter(e => e.kind === "approval_resolved").length, 2);
});

test("a failed turn never runs its cancelled queue after a later prompt", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  daemon.runtimes.resolveExecutable = async () => runtime;
  await sessions.sendMessage(id, { content: "fail" });
  await sessions.sendMessage(id, { content: "discard" });
  await until(() => status() === "error");
  await sessions.sendMessage(id, { content: "new" });
  await until(() => status() === "idle");
  assert.deepEqual(events().filter(e => e.kind === "assistant_message").map(e => e.payload.content), ["new"]);
});

test("startup reconciles interrupted turns, preserves the session ID and leaves idle threads alone", async () => {
  const dir = mkdtempSync(join(tmpdir(), "tavcode-recovery-"));
  const daemon = new DaemonServer({ appDataDir: dir, port: 0, enableBackgroundTimers: false });
  try {
    const input = { cwd: dir, providerInstanceId: "inst_claude_shared" };
    const interrupted = await daemon.sessions.createThread(input);
    const idle = await daemon.sessions.createThread(input);
    daemon.store.updateThread(interrupted.id, { status: "needs_approval", acpSessionId: "existing" });
    await daemon.start();
    assert.equal(daemon.store.getThread(interrupted.id)?.status, "stopped");
    assert.equal(daemon.store.getThread(interrupted.id)?.acpSessionId, "existing");
    assert.equal(daemon.store.getRecentThreadEvents(interrupted.id).at(-1)?.payload.status, "stopped");
    assert.equal(daemon.store.getThread(idle.id)?.status, "idle");
  } finally {
    await daemon.close();
    rmSync(dir, { force: true, recursive: true });
  }
});
