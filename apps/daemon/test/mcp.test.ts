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

  it("supports initialize and tools/list", async () => {
    const init = await mcpCall(baseUrl, mcpToken, "initialize");
    assert.equal(init.status, 200);
    assert.equal(init.json.result.serverInfo.name, "tavcode-mcp");

    const list = await mcpCall(baseUrl, mcpToken, "tools/list");
    const names = list.json.result.tools.map((t: any) => t.name);
    for (const expected of [
      "list_instances",
      "thread_list",
      "thread_read",
      "thread_search",
      "thread_send",
      "delegate_task",
      "task_status",
      "task_cancel",
      "register_background_process",
    ]) {
      assert.ok(names.includes(expected), `Missing tool ${expected}`);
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
    assert.equal(ovPayload.stats.totalEvents, 2);

    const range = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_read",
      arguments: { threadId: parentThreadId, mode: "range", limit: 1 },
    });
    const rangePayload = parseToolPayload(range);
    assert.equal(rangePayload.mode, "range");
    assert.equal(rangePayload.events.length, 1);

    const search = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "thread_search",
      arguments: { threadId: parentThreadId, query: "timeout" },
    });
    const searchPayload = parseToolPayload(search);
    assert.equal(searchPayload.count, 1);
  });

  it("supports delegate_task, task_status, task_cancel, and register_background_process", async () => {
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

    const statusRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "task_status",
      arguments: { threadId: delPayload.childThreadId },
    });
    const statusPayload = parseToolPayload(statusRes);
    assert.equal(statusPayload.threadId, delPayload.childThreadId);

    const cancelRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
      name: "task_cancel",
      arguments: { threadId: delPayload.childThreadId },
    });
    const cancelPayload = parseToolPayload(cancelRes);
    assert.equal(cancelPayload.ok, true);
    assert.equal(cancelPayload.status, "stopped");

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
