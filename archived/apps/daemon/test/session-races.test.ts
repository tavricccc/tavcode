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
    let pending, forms;
    require("node:readline").createInterface({input:process.stdin}).on("line", line => {
      const { id, method, params, result } = JSON.parse(line);
      if (method === "initialize") forms = params.clientCapabilities.elicitation?.form;
      if (method === "session/new") return reply(id, {sessionId:"s"});
      if (method === "session/prompt") {
        const text = params.prompt[0].text.split("\\n").pop();
        if (text === "question" && forms) {
          send({id:"form1",method:"elicitation/create",params:{sessionId:"s",mode:"form",
            _meta:{codex:{delivery:"async"}},requestedSchema:{type:"object",properties:{
              q:{type:"string",title:"Proceed?",oneOf:[{const:"yes"},{const:"no"}]}
            }}}});
          return reply(id,{stopReason:"end_turn"});
        }
        if (text === "approve") {
          pending = id;
          for (const n of [20,21]) send({id:n, method:"session/request_permission",
            params:{sessionId:"s", options:[{optionId:"once",kind:"allow_once"}]}});
          return;
        }
        if (text === "no-reset") return send({id,error:{code:-32000,message:"HTTP 429"}});
        if (text === "partial") {
          send({method:"session/update",params:{sessionId:"s",
            update:{sessionUpdate:"tool_call",title:"working",toolCallId:"tool-1",status:"completed"}}});
          return send({id,error:{code:-32000,message:"HTTP 429",data:{status:429,retryAfter:3600}}});
        }
        if (text === "fail") return send({id,error:{code:-32000,message:"fixture error"}});
        send({method:"session/update",params:{ sessionId:"s",
          update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text}}}});
        return reply(id, {stopReason:"end_turn"});
      }
      if (!method && result) {
        if (id === "form1" && result.action === "accept" && result.content.q === "yes")
          send({method:"session/update",params:{sessionId:"s",update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text:"confirmed"}}}});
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

test("a retry retains messages added during the failed attempt and respects its delay", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  const gate = Promise.withResolvers<typeof runtime>();
  daemon.runtimes.resolveExecutable = () => gate.promise;
  const resumeAt = new Date(Date.now() + 60_000).toISOString();
  sessions.queueAutoResume(id, { content: "fail", resumeAt });
  const due = Date.now() + 130_000;
  await Promise.all([sessions.runDueAutoResumes(due), sessions.runDueAutoResumes(due)]);
  await sessions.sendMessage(id, { content: "queued" });
  sessions.queueAutoResume(id, { content: "later", resumeAt });
  gate.resolve(runtime);
  await until(() => status() === "error");
  const retry = daemon.store.getThread(id)?.autoResume;
  assert.equal(retry?.retryCount, 1);
  assert.deepEqual(retry?.items.map(i => i.content), ["fail", "queued", "later"]);
  assert.equal(events().filter(e => e.kind === "user_message").length, 2);
  sessions.reconcileAutoResumesWithUsage([{
    providerInstanceId: "inst_claude_shared", checkedAt: new Date(Date.now() + 1000).toISOString(),
    available: true, windows: [{ usedPercent: 12 }],
  } as import("@tavcode/shared").ProviderUsageSnapshot]);
  assert.equal(status(), "error");
  assert.equal(daemon.store.getThread(id)?.autoResume?.retryCount, 1);
  const remaining = sessions.removeAutoResumeItem(id, retry!.items[0].id)?.autoResume;
  assert.equal(remaining?.reason, "quota_exhausted");
  assert.equal(remaining?.retryCount, undefined);
  assert.equal(remaining?.detail, undefined);
  assert.deepEqual(remaining?.items.map(i => i.content), ["queued", "later"]);
});

test("a stopped conversation reappears on enqueue and cannot send with another provider", async t => {
  const { sessions, id, daemon, status } = await fixture(t);
  await sessions.stopSession(id);
  daemon.store.updateThread(id, { settled: true });
  const resumeAt = new Date(Date.now() + 3600_000).toISOString();
  const queued = sessions.queueAutoResume(id, { content: "pending", resumeAt })!;
  assert.equal(queued.settled, false);
  assert.equal(queued.autoResume?.reason, "quota_exhausted");
  assert.equal(status(), "stopped");
  const appended = sessions.queueAutoResume(id, { content: "later", resumeAt: new Date(Date.now() + 60000).toISOString() })!;
  assert.equal(appended.autoResume?.resumeAt, queued.autoResume?.resumeAt);
  daemon.store.updateThread(id, { providerInstanceId: "different" });
  await assert.rejects(sessions.triggerAutoResumeNow(id), /供應商/);
  assert.deepEqual(await sessions.runDueAutoResumes(Date.now() + 7200_000), []);
  assert.equal(daemon.store.getThread(id)?.autoResume?.items.length, 2);
  assert.equal(sessions.cancelAutoResume(id)?.status, "stopped");
});

test("an interrupted scheduled turn continues after the new reset without replaying completed tool work", async t => {
  const { sessions, id, daemon, status } = await fixture(t);
  daemon.runtimes.resolveExecutable = async () => runtime;
  const start = Date.now();
  sessions.queueAutoResume(id, { content: "partial", resumeAt: new Date(start + 60_000).toISOString() });
  await sessions.runDueAutoResumes(start + 130_000);
  await until(() => status() === "error");
  const retry = daemon.store.getThread(id)!.autoResume!;
  assert.equal(retry.reason, "limit_reached");
  assert.equal(retry.retryCount, 1);
  assert.ok(Date.parse(retry.resumeAt) >= start + 3600_000);
  assert.deepEqual(retry.items.map(item => item.content), ["請繼續未完成的工作"]);
});

test("a 429 without a deadline uses a targeted refresh unless the user stopped meanwhile", async t => {
  const { sessions, id, daemon, status } = await fixture(t);
  daemon.runtimes.resolveExecutable = async () => runtime;
  const snap = {
    available: true, providerInstanceId: "inst_claude_shared",
    windows: [{ usedPercent: 100, resetsAt: new Date(Date.now() + 3600_000).toISOString() }],
  } as import("@tavcode/shared").ProviderUsageSnapshot;
  const gate = Promise.withResolvers<typeof snap>();
  const probes: string[] = [];
  sessions.setUsageRefresh(provider => { probes.push(provider); return gate.promise; });
  await sessions.sendMessage(id, { content: "no-reset" });
  await until(() => status() === "error");
  await sessions.stopSession(id);
  gate.resolve(snap);
  await delay(0);
  assert.equal(daemon.store.getThread(id)?.autoResume, null);
  await sessions.sendMessage(id, { content: "no-reset" });
  await until(() => Boolean(daemon.store.getThread(id)?.autoResume));
  assert.deepEqual(probes, [snap.providerInstanceId, snap.providerInstanceId]);
  const ar = daemon.store.getThread(id)!.autoResume!;
  assert.equal(ar.reason, "limit_reached");
  assert.equal(ar.items[0].content, "no-reset");
  const mixed = sessions.queueAutoResume(id, { content: "next" })!.autoResume!;
  assert.equal(mixed.reason, "limit_reached");
  assert.equal(sessions.removeAutoResumeItem(id, mixed.items[1].id)?.autoResume?.reason, "limit_reached");
  sessions.queueAutoResume(id, { content: "handwritten" });
  assert.equal(sessions.removeAutoResumeItem(id, ar.items[0].id)?.autoResume?.reason, "quota_exhausted");
});

test("a disabled schedule stays editable and only one device can withdraw an item", async t => {
  const { daemon, sessions, id } = await fixture(t);
  const thread = sessions.queueAutoResume(id, {
    content: "pending", resumeAt: new Date(Date.now() + 60_000).toISOString(),
  });
  const item = thread!.autoResume!.items[0];
  daemon.store.updateAppSettings({ autoResumeEnabled: false });
  assert.deepEqual(await sessions.runDueAutoResumes(Date.now() + 130_000), []);
  assert.equal(sessions.removeAutoResumeItem(id, item.id)?.autoResume, null);
  assert.equal(sessions.removeAutoResumeItem(id, item.id), null);
});

test("a stale device cannot silently switch the provider or elevate access by sending", async t => {
  const { daemon, sessions, id, events } = await fixture(t);
  const thread = daemon.store.getThread(id)!;
  const before = events().length;
  await assert.rejects(sessions.sendMessage(id, {
    content: "old composer",
    expectedSelection: {
      providerInstanceId: "another", model: thread.model, thinkingLevel: thread.thinkingLevel, runtimeMode: "full-access",
    },
  }), /模型或權限已變更/);
  assert.equal(events().length, before);
  assert.deepEqual(daemon.store.getThread(id), thread);
});

test("native async form survives prompt completion and replies once on the original RPC", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  daemon.runtimes.resolveExecutable = async () => runtime;
  await sessions.sendMessage(id, { content: "question" });
  await until(() => status() === "idle" && events().some(e => e.kind === "form_request"));
  const requestId = String(events().find(e => e.kind === "form_request")!.payload.requestId);
  const reply = { requestId, action: "accept" as const, content: { q: "yes" } };
  assert.equal(sessions.answerForm(id, { ...reply, content: { q: "invalid" } }), false);
  assert.equal(sessions.answerForm(id, reply), true);
  assert.equal(sessions.answerForm(id, reply), false);
  await until(() => events().some(e => e.payload.text === "confirmed"));
  assert.equal(events().filter(e => e.kind === "form_resolved").length, 1);
});

test("ACP standard capabilities: attachments, mcpServers, refusal, structured 429, session/close, and config sync", async t => {
  const { daemon, sessions, id, events, status } = await fixture(t);
  daemon.store.upsertCustomMcpServer({ name: "local-stdio", type: "stdio", command: "node", args: ["server.js"] });
  daemon.store.upsertCustomMcpServer({ name: "blocked-sse", type: "sse", url: "http://127.0.0.1:9999/sse" });
  const capturedPath = join(daemon.paths.appDataDir, "acp-capture.json");
  const acpFixture = {
    command: process.execPath,
    args: ["-e", `
      const fs = require("node:fs");
      const cap = { mcpServers: null, prompts: [], closed: false, permissionOutcome: null, formAction: null };
      const save = () => fs.writeFileSync(${JSON.stringify(capturedPath)}, JSON.stringify(cap));
      const send = msg => console.log(JSON.stringify({ jsonrpc: "2.0", ...msg }));
      const reply = (id, result) => send({ id, result });
      let permPromptId;
      require("node:readline").createInterface({input:process.stdin}).on("line", line => {
        const { id, method, params, result } = JSON.parse(line);
        if (method === "initialize") {
          return reply(id, {
            protocolVersion: 1,
            agentCapabilities: {
              loadSession: true,
              promptCapabilities: { image: false, audio: false, embeddedContext: true },
              mcpCapabilities: { http: true, sse: false },
              sessionCapabilities: { close: {} },
            },
          });
        }
        if (method === "session/new") {
          cap.mcpServers = params.mcpServers;
          save();
          send({ method: "session/update", params: { sessionId: "s", update: {
            sessionUpdate: "available_commands_update",
            availableCommands: [{ name: "review", description: "Review" }],
          }}});
          return reply(id, { sessionId: "s" });
        }
        if (method === "session/close") {
          cap.closed = true;
          save();
          return reply(id, {});
        }
        if (method === "session/prompt") {
          cap.prompts.push(params.prompt);
          save();
          const text = params.prompt[0].text.split("\\n").pop();
          if (text === "refuse") return reply(id, { stopReason: "refusal" });
          if (text === "limit-text") {
            send({ method: "session/update", params: { sessionId: "s", update: {
              sessionUpdate: "agent_message_chunk",
              content: { type: "text", text: "You've hit your 5-hour limit · resets 3pm" },
            }}});
            return reply(id, { stopReason: "end_turn" });
          }
          if (text === "rpc-429") {
            return send({ id, error: { code: -32000, message: "Rate limited", data: { status: 429, retryAfter: 120 } } });
          }
          if (text === "config-sync") {
            send({ method: "session/update", params: { sessionId: "s", update: {
              sessionUpdate: "config_option_update",
              configOptions: [
                { id: "model", category: "model", currentValue: "switched-model", options: [{ value: "switched-model", name: "Switched" }] },
                { id: "effort", category: "thought_level", currentValue: "high", options: [{ value: "high", name: "High" }] },
              ],
            }}});
            return reply(id, { stopReason: "end_turn" });
          }
          if (text === "perm-reject-always") {
            permPromptId = id;
            send({ id: 91, method: "session/request_permission", params: {
              sessionId: "s",
              options: [
                { optionId: "opt_allow", kind: "allow_once", name: "Allow" },
                { optionId: "opt_deny_forever", kind: "reject_always", name: "Never allow" },
              ],
            }});
            return;
          }
          if (text === "bool-form") {
            send({ id: "f-bool", method: "elicitation/create", params: {
              sessionId: "s",
              _meta: { codex: { delivery: "async" } },
              requestedSchema: { type: "object", properties: { confirm: { type: "boolean", title: "Confirm?" } }, required: ["confirm"] },
            }});
            return reply(id, { stopReason: "end_turn" });
          }
          return reply(id, { stopReason: "end_turn" });
        }
        if (!method && result) {
          if (id === 91) {
            cap.permissionOutcome = result.outcome;
            save();
            reply(permPromptId, { stopReason: "end_turn" });
          }
          if (id === "f-bool") {
            cap.formAction = result.action;
            save();
          }
          return;
        }
        if (id != null) reply(id, {});
      });`],
  };
  daemon.runtimes.resolveExecutable = async () => acpFixture;

  // 1. Attachments use standard ACP resource (text) & resource_link (image when promptCapabilities.image=false)
  const notePath = join(daemon.paths.appDataDir, "note.txt");
  const { writeFileSync, readFileSync } = await import("node:fs");
  writeFileSync(notePath, "hello acp", "utf8");
  await sessions.sendMessage(id, {
    content: "attachments",
    attachments: [
      { name: "note.txt", mimeType: "text/plain", path: notePath },
      { name: "pic.png", mimeType: "image/png", dataUrl: "data:image/png;base64,iVBORw0KGgo=" },
    ],
  });
  await until(() => status() === "idle");

  // 2. Normal end_turn reply mentioning rate limit text must NEVER schedule auto-resume
  await sessions.sendMessage(id, { content: "limit-text" });
  await until(() => status() === "idle" && events().some(e => e.kind === "assistant_message" && String(e.payload.content).includes("5-hour limit")));
  assert.equal(daemon.store.getThread(id)?.autoResume ?? null, null);

  // 3. Standard ACP stopReason "refusal" emits structured system_notice
  await sessions.sendMessage(id, { content: "refuse" });
  await until(() => status() === "idle" && events().some(e => e.kind === "system_notice" && e.payload.reason === "refusal"));

  // 4. Mid-session config_option_update syncs model & thinkingLevel to thread
  await sessions.sendMessage(id, { content: "config-sync" });
  await until(() => status() === "idle" && daemon.store.getThread(id)?.model === "switched-model");
  assert.equal(daemon.store.getThread(id)?.thinkingLevel, "high");

  // 5. Permission optionId selection supports reject_always
  await sessions.sendMessage(id, { content: "perm-reject-always" });
  await until(() => events().some(e => e.kind === "approval_request"));
  const permReqId = String(events().find(e => e.kind === "approval_request")!.payload.requestId);
  assert.equal(sessions.approve(id, { requestId: permReqId, decision: "deny_always", optionId: "opt_deny_forever" }), true);
  await until(() => status() === "idle");

  // 6. Standard ACP boolean elicitation + decline action
  await sessions.sendMessage(id, { content: "bool-form" });
  await until(() => status() === "idle" && events().some(e => e.kind === "form_request"));
  const formReqId = String(events().find(e => e.kind === "form_request")!.payload.requestId);
  assert.equal(sessions.answerForm(id, { requestId: formReqId, action: "decline" }), true);

  // 7. Auto-compact skips sending /compact when agent advertised availableCommands without compact
  daemon.store.updateThread(id, { contextUsed: 80_000, contextMax: 200_000 });
  const compacted = await sessions.checkAutoCompact(Date.now() + 120 * 60_000);
  assert.deepEqual(compacted, []);

  // 8. Structured ACP JSON-RPC 429 error sets reason: "rate_limit" and schedules auto-resume
  await sessions.sendMessage(id, { content: "rpc-429" });
  await until(() => status() === "error");
  const errEvent = events().find(e => e.kind === "error");
  assert.equal(errEvent?.payload.reason, "rate_limit");
  assert.equal(errEvent?.payload.errorCode, -32000);
  assert.ok(daemon.store.getThread(id)?.autoResume?.resumeAt);

  // 9. Stopping invokes ACP session/close when supported
  await sessions.stopSession(id);
  const captured = JSON.parse(readFileSync(capturedPath, "utf8"));
  assert.equal(captured.closed, true);
  assert.deepEqual(captured.permissionOutcome, { outcome: "selected", optionId: "opt_deny_forever" });
  assert.equal(captured.formAction, "decline");
  // MCP servers follow ACP McpServerStdio (no type, args/env arrays) and skip unsupported sse
  const stdio = captured.mcpServers.find((s: Record<string, unknown>) => s.name === "local-stdio");
  assert.equal("type" in stdio, false);
  assert.deepEqual(stdio.args, ["server.js"]);
  assert.deepEqual(stdio.env, []);
  assert.equal(captured.mcpServers.some((s: Record<string, unknown>) => s.name === "blocked-sse"), false);
  // First prompt blocks: text, embedded resource, and resource_link fallback for image
  assert.equal(captured.prompts[0][1].type, "resource");
  assert.equal(captured.prompts[0][1].resource.text, "hello acp");
  assert.equal(captured.prompts[0][2].type, "resource_link");
  assert.equal(captured.prompts[0][2].mimeType, "image/png");
});
