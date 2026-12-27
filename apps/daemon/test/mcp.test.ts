import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, describe, it } from "node:test";
import { DaemonServer } from "../src/server.js";

async function mcpCall(
  baseUrl: string,
  token: string | null,
  method: string,
  params: Record<string, unknown> = {},
) {
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (token) headers.Authorization = `Bearer ${token}`;
  const res = await fetch(`${baseUrl}/mcp`, {
    method: "POST",
    headers,
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  return { status: res.status, json: (await res.json()) as any };
}

function parseToolPayload(mcpRes: any): any {
  const text = mcpRes.json?.result?.content?.[0]?.text;
  return text ? JSON.parse(text) : null;
}

describe("MCP server", () => {
  let tmpDir: string;
  let daemon: DaemonServer;
  let baseUrl: string;
  let parentThreadId: string;
  let mcpToken: string;

  before(async () => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-mcp-test-"));
    daemon = new DaemonServer({
      appDataDir: tmpDir,
      port: 0,
      enableBackgroundTimers: false,
      extraThemeDirs: [],
    });
    const info = await daemon.start();
    baseUrl = info.url;

    const parent = await daemon.sessions.createThread({
      title: "Parent Coordinator",
      cwd: tmpDir,
      providerInstanceId: "claude",
    });
    parentThreadId = parent.id;
    daemon.store.appendEvent(parentThreadId, "user_message", { content: "Find the login timeout issue" });
    daemon.store.appendEvent(parentThreadId, "thinking_delta", { text: "Checking auth flow..." });
    daemon.store.appendEvent(parentThreadId, "tool_call", { title: "read_file", toolCallId: "tc_1" });
    daemon.store.appendEvent(parentThreadId, "assistant_message", { content: "Investigating auth middleware." });
    mcpToken = daemon.sessions.mintMcpToken(parentThreadId);
  });

  after(async () => {
    await daemon.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("rejects unauthorized MCP requests", async () => {
    const missing = await mcpCall(baseUrl, null, "tools/list");
    assert.equal(missing.status, 401);

    const invalid = await mcpCall(baseUrl, "bad-token", "tools/list");
    assert.equal(invalid.status, 401);
  });

  it("supports initialize and compact eager tools/list + deferred tool_search", async () => {
    const init = await mcpCall(baseUrl, mcpToken, "initialize");
    assert.equal(init.status, 200);
    assert.equal(init.json.result.serverInfo.name, "tavcode-mcp");

    const list = await mcpCall(baseUrl, mcpToken, "tools/list");
    const names = list.json.result.tools.map((t: any) => t.name);
    assert.deepEqual(
      names.sort(),
      ["delegate_cancel", "delegate_status", "delegate_task", "list_instances", "tool_call", "tool_search"],
    );

    const search = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_search",
      arguments: { query: "create html secret schedule settle mcp" },
    });
    const foundNames = parseToolPayload(search).tools.map((t: any) => t.name);
    for (const expected of [
      "thread_create",
      "html_preview",
      "html_render",
      "request_secret",
      "schedule_task",
      "thread_organize",
      "mcp_server_update",
    ]) {
      assert.ok(foundNames.includes(expected), `Missing deferred tool ${expected}`);
    }
  });

  it("stages a script through the shared MCP tool without running it", async () => {
    const script = "exit 42\n# " + "x".repeat(9000);
    const result = parseToolPayload(await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call", arguments: { name: "prepare_bash", arguments: { command: script } },
    }));
    try {
      assert.match(result.command, /^source '/);
      assert.equal(fs.readFileSync(result.file, "utf8"), script + "\n");
    } finally {
      fs.unlinkSync(result.file);
    }
  });

  it("lists instances, reads thread overview/range, and searches events", async () => {
    const instRes = await mcpCall(baseUrl, mcpToken, "tools/call", { name: "list_instances", arguments: {} });
    const instPayload = parseToolPayload(instRes);
    assert.equal(instPayload.instances.length, 3);

    const overview = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_read",
      arguments: { threadId: parentThreadId, mode: "overview" },
    });
    const ovPayload = parseToolPayload(overview);
    assert.equal(ovPayload.mode, "overview");
    assert.equal(ovPayload.thread.id, parentThreadId);
    assert.equal(ovPayload.stats.totalEvents, 4);
    assert.deepEqual(
      ovPayload.recentEvents.map((e: any) => e.kind),
      ["user_message", "assistant_message"],
    );

    const range = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_read",
      arguments: { threadId: parentThreadId, mode: "range", limit: 10 },
    });
    const rangePayload = parseToolPayload(range);
    assert.equal(rangePayload.mode, "range");
    assert.deepEqual(
      rangePayload.events.map((e: any) => e.kind),
      ["user_message", "assistant_message"],
    );

    const rangeWithAll = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_read",
      arguments: { threadId: parentThreadId, mode: "range", includeTools: true, includeThinking: true },
    });
    assert.equal(parseToolPayload(rangeWithAll).events.length, 4);

    const search = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_search",
      arguments: { threadId: parentThreadId, query: "timeout" },
    });
    const searchPayload = parseToolPayload(search);
    assert.equal(searchPayload.count, 1);
  });

  it("supports deferred tool_call for settle, schedule_task, mcp_server_update, and request_secret", async () => {
    // Settle & unsettle via tool_call
    const settleRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "thread_organize", arguments: { action: "settle" } },
    });
    assert.equal(parseToolPayload(settleRes).settled, true);
    assert.equal(daemon.store.getThread(parentThreadId)?.settled, true);

    const unsettleRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "thread_organize", arguments: { action: "unsettle" } },
    });
    assert.equal(parseToolPayload(unsettleRes).settled, false);

    // Schedule task + list + cancel
    const schRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "schedule_task", arguments: { prompt: "Check build", delaySeconds: 60 } },
    });
    const taskId = parseToolPayload(schRes).task.id;
    assert.ok(taskId.startsWith("sch_"));
    const cancelRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "schedule_cancel", arguments: { taskId } },
    });
    assert.equal(parseToolPayload(cancelRes).ok, true);

    // Dynamic MCP server management
    const upsertMcp = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: {
        name: "mcp_server_update",
        arguments: { action: "upsert", name: "demo", type: "http", url: "http://127.0.0.1:9999/mcp" },
      },
    });
    assert.equal(parseToolPayload(upsertMcp).servers.length, 1);
    const removeMcp = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "mcp_server_update", arguments: { action: "remove", name: "demo" } },
    });
    assert.equal(parseToolPayload(removeMcp).servers.length, 0);

    // Masked secret request + HTTP submission (never persisted in events)
    const secretPromise = mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: { name: "request_secret", arguments: { label: "API Key", delivery: "value" } },
    });
    await new Promise((r) => setTimeout(r, 30));
    const events = daemon.store.getRecentThreadEvents(parentThreadId, 10);
    const reqEvt = [...events].reverse().find((e) => e.kind === "secret_request");
    assert.ok(reqEvt);
    const reqId = String(reqEvt.payload.requestId);
    const submitRes = await fetch(`${baseUrl}/api/threads/${parentThreadId}/secret`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ requestId: reqId, value: "super-secret-value" }),
    });
    assert.equal(submitRes.status, 200);
    const secretResult = parseToolPayload(await secretPromise);
    assert.equal(secretResult.ok, true);
    assert.equal(secretResult.value, "super-secret-value");
    const afterEvents = JSON.stringify(daemon.store.getRecentThreadEvents(parentThreadId, 20));
    assert.ok(!afterEvents.includes("super-secret-value"));
  });

  it("supports delegate_task, delegate_status, delegate_cancel, thread_create, and register_background_process", async () => {
    const delRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "delegate_task",
      arguments: {
        instance: "codex",
        title: "Subtask Audit",
        task: "Inspect auth tests",
        isolation: "shared",
      },
    });
    const delPayload = parseToolPayload(delRes);
    assert.equal(delPayload.ok, true);
    assert.equal(delPayload.parentThreadId, parentThreadId);
    assert.equal(delPayload.providerInstanceName, "codex");

    daemon.store.appendEvent(delPayload.childThreadId, "thinking_delta", { text: "Internal thought" });
    daemon.store.appendEvent(delPayload.childThreadId, "tool_call", { title: "grep" });
    daemon.store.appendEvent(delPayload.childThreadId, "assistant_message", { content: "All tests look clean." });

    const statusRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "delegate_status",
      arguments: { threadId: delPayload.childThreadId },
    });
    const statusPayload = parseToolPayload(statusRes);
    assert.equal(statusPayload.threadId, delPayload.childThreadId);
    assert.equal(statusPayload.lastMessage, "All tests look clean.");
    assert.equal(statusPayload.process, undefined);

    const statusProcessRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "delegate_status",
      arguments: { threadId: delPayload.childThreadId, includeProcess: true },
    });
    const processKinds = parseToolPayload(statusProcessRes).process.map((e: any) => e.kind);
    assert.ok(!processKinds.includes("tool_call"));
    assert.ok(!processKinds.includes("thinking_delta"));
    assert.ok(processKinds.includes("assistant_message"));

    const statusToolsRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "delegate_status",
      arguments: { threadId: delPayload.childThreadId, includeTools: true },
    });
    const toolKinds = parseToolPayload(statusToolsRes).process.map((e: any) => e.kind);
    assert.ok(toolKinds.includes("tool_call"));
    assert.ok(toolKinds.includes("thinking_delta"));

    const cancelRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "delegate_cancel",
      arguments: { threadId: delPayload.childThreadId },
    });
    const cancelPayload = parseToolPayload(cancelRes);
    assert.equal(cancelPayload.ok, true);
    assert.equal(cancelPayload.status, "stopped");

    // Independent top-level thread (NOT a subagent)
    const createRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "tool_call",
      arguments: {
        name: "thread_create",
        arguments: { title: "Handoff Thread", instance: "codex" },
      },
    });
    const createPayload = parseToolPayload(createRes);
    assert.equal(createPayload.ok, true);
    assert.equal(createPayload.parentThreadId, null);
    assert.equal(createPayload.title, "Handoff Thread");
    assert.equal(createPayload.providerInstanceName, "codex");

    const procRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "register_background_process",
      arguments: { pid: process.pid, label: "Test Dev Server", port: 5173 },
    });
    const procPayload = parseToolPayload(procRes);
    assert.equal(procPayload.ok, true);
    assert.equal(procPayload.process.pid, process.pid);
    assert.equal(procPayload.process.threadId, parentThreadId);
    assert.deepEqual(procPayload.process.ports, [5173]);
  });
});
