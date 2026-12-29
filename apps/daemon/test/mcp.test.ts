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

  it("compacts wire JSON, paginates cleanly across giant tools/Unicode, and measures exact UTF-8 sizes", async () => {
    const { execFileSync } = await import("node:child_process");
    const repoDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-mcp-fixture-"));
    try {
      // Initialize isolated git repo with 25 dirty files
      execFileSync("git", ["init", "-q"], { cwd: repoDir });
      execFileSync("git", ["config", "user.email", "test@example.com"], { cwd: repoDir });
      execFileSync("git", ["config", "user.name", "Test User"], { cwd: repoDir });
      fs.writeFileSync(path.join(repoDir, "README.md"), "# Fixture\n", "utf8");
      execFileSync("git", ["add", "README.md"], { cwd: repoDir });
      execFileSync("git", ["commit", "-q", "-m", "init"], { cwd: repoDir });
      for (let i = 0; i < 25; i++) {
        fs.writeFileSync(
          path.join(repoDir, `changed_module_file_${String(i).padStart(2, "0")}.ts`),
          `export const value${i} = ${i};\n`,
          "utf8",
        );
      }

      // Seed cached usage snapshot to verify compact list_instances
      daemon.store.upsertUsageSnapshot({
        environmentId: daemon.store.getEnvironmentId(),
        environmentName: "local",
        providerInstanceId: "inst_claude_shared",
        providerInstanceName: "claude",
        driver: "claude",
        displayName: "Claude",
        badge: "CL",
        available: true,
        windows: [
          { id: "win_5h", kind: "session", label: "5h", usedPercent: 22, resetsAt: "2026-12-29T12:00:00Z" },
        ],
        checkedAt: "2026-12-29T09:00:00Z",
      });

      const heavyThread = await daemon.sessions.createThread({
        title: "Heavy MCP Fixture",
        cwd: repoDir,
        providerInstanceId: "claude",
      });
      const tid = heavyThread.id;

      // 1. status_change.commands (~4KB noise)
      daemon.store.appendEvent(tid, "status_change", {
        status: "commands",
        commands: Array.from({ length: 40 }, (_, i) => ({
          name: `cmd_${i}`,
          description: `Slash command description number ${i} with extra metadata text`,
        })),
      });

      // 2. Unicode user message with emoji right around truncation boundaries
      const unicodeChunk = "測試中文與表情符號🚀🎉🔥";
      const longUserMsg = unicodeChunk.repeat(200);
      const userEv = daemon.store.appendEvent(tid, "user_message", { content: longUserMsg });

      // 3. Giant 72KB write_file tool_call with duplicated args/rawInput/content
      const bigFileContent = "const line = 'payload_data_0123456789';\n".repeat(600); // ~24KB
      const writeToolEv = daemon.store.appendEvent(tid, "tool_call", {
        toolCallId: "tc_write_huge",
        name: "write_file",
        title: "Write src/generated/big.ts",
        status: "completed",
        locations: [{ path: "src/generated/big.ts" }],
        args: { path: "src/generated/big.ts", content: bigFileContent },
        rawInput: { path: "src/generated/big.ts", content: bigFileContent },
        content: bigFileContent,
      });

      // 4. 15 consecutive tool_call events to test pagination spanning many tools
      for (let i = 0; i < 15; i++) {
        daemon.store.appendEvent(tid, "tool_call", {
          toolCallId: `tc_mid_${i}`,
          name: "read_file",
          title: `Read file ${i}`,
          status: "completed",
          rawOutput: "x".repeat(2000),
        });
      }

      // 5. Thinking + multiple assistant messages
      daemon.store.appendEvent(tid, "thinking_delta", { text: "思考過程🧠".repeat(200) });
      const msg1 = daemon.store.appendEvent(tid, "assistant_message", { content: "階段一完成：" + unicodeChunk.repeat(120) });
      const msg2 = daemon.store.appendEvent(tid, "assistant_message", { content: "階段二完成：" + unicodeChunk.repeat(120) });
      const msg3 = daemon.store.appendEvent(tid, "assistant_message", { content: "最終報告：" + unicodeChunk.repeat(180) });

      // 6. Trailing tool_call only (for empty-page filtered cursor test)
      const trailingTool = daemon.store.appendEvent(tid, "tool_call", {
        toolCallId: "tc_tail",
        name: "run_command",
        title: "Final cleanup",
        status: "completed",
        output: "done",
      });

      const wireBytes = (res: any) => Buffer.byteLength(res.json.result.content[0].text, "utf8");
      const hasNoLoneSurrogates = (s: string) => {
        for (let i = 0; i < s.length; i++) {
          const code = s.charCodeAt(i);
          if (code >= 0xd800 && code <= 0xdbff) {
            const next = s.charCodeAt(i + 1);
            if (!(next >= 0xdc00 && next <= 0xdfff)) return false;
            i++;
          } else if (code >= 0xdc00 && code <= 0xdfff) {
            return false;
          }
        }
        return true;
      };

      // A. Wire JSON is compact (no pretty-print indentation)
      const statusRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: { threadId: tid, mode: "status" },
      });
      const statusText: string = statusRes.json.result.content[0].text;
      assert.ok(!statusText.includes("\n  "), "wire JSON should not be pretty-printed");
      assert.ok(hasNoLoneSurrogates(statusText), "status text must preserve valid Unicode");
      const statusBytes = wireBytes(statusRes);
      const statusPayload = parseToolPayload(statusRes);
      assert.equal(statusPayload.mode, "status");
      assert.equal(statusPayload.lastSeq, trailingTool.seq);
      assert.equal(statusPayload.toolCalls, 17);
      assert.equal(statusPayload.lastMessage.seq, msg3.seq);
      assert.equal(statusPayload.lastMessage.truncated, true);
      assert.ok(statusPayload.lastMessage.content.endsWith("…"));
      assert.ok(statusBytes < 2000, `status mode should be tiny, got ${statusBytes} bytes`);

      // B. Overview omits git changedFiles by default; includeDiff=true returns them
      const ovCompactRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: { threadId: tid, mode: "overview" },
      });
      const ovCompactBytes = wireBytes(ovCompactRes);
      const ovCompact = parseToolPayload(ovCompactRes);
      assert.equal(ovCompact.diffSummary.changedFiles, undefined);
      assert.ok(ovCompact.recentEvents.every((e: any) => e.kind !== "status_change" && e.kind !== "tool_call"));

      const ovDiffRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: { threadId: tid, mode: "overview", includeDiff: true },
      });
      const ovDiffBytes = wireBytes(ovDiffRes);
      const ovDiff = parseToolPayload(ovDiffRes);
      assert.ok(Array.isArray(ovDiff.diffSummary.changedFiles));
      assert.ok(ovDiff.diffSummary.changedFiles.length >= 25);
      assert.ok(ovCompactBytes < ovDiffBytes, "overview without diff should be smaller than with diff");

      // C. Range pagination: spans 15 tools without empty page, zero skips/duplicates under tight maxBytes
      const seenSeqs: number[] = [];
      let cursor = 0;
      let pages = 0;
      while (pages < 20) {
        pages++;
        const pageRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
          name: "thread_read",
          arguments: { threadId: tid, mode: "range", afterSeq: cursor, limit: 10, maxBytes: 2200 },
        });
        assert.ok(hasNoLoneSurrogates(pageRes.json.result.content[0].text));
        const page = parseToolPayload(pageRes);
        for (const ev of page.events) {
          assert.ok(ev.seq > cursor, `seq ${ev.seq} must be > afterSeq ${cursor}`);
          assert.ok(ev.kind !== "status_change" && ev.kind !== "tool_call");
          seenSeqs.push(ev.seq);
        }
        cursor = page.nextSeq;
        if (!page.hasMore) break;
      }
      assert.deepEqual(seenSeqs, [userEv.seq, msg1.seq, msg2.seq, msg3.seq]);
      assert.equal(cursor, trailingTool.seq);

      // Filtered empty page after last text message (only trailing tool_call remains)
      const emptyPageRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: { threadId: tid, mode: "range", afterSeq: msg3.seq, includeTools: false },
      });
      const emptyPage = parseToolPayload(emptyPageRes);
      assert.deepEqual(emptyPage.events, []);
      assert.equal(emptyPage.hasMore, false);
      assert.equal(emptyPage.nextSeq, trailingTool.seq);

      // D. Range includeTools compact vs full raw retrieval of 72KB write_file
      const rangeToolsCompactRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: { threadId: tid, mode: "range", afterSeq: 0, limit: 12, includeTools: true },
      });
      const rangeToolsCompactBytes = wireBytes(rangeToolsCompactRes);
      const rangeToolsCompact = parseToolPayload(rangeToolsCompactRes);
      const writeCompactEv = rangeToolsCompact.events.find((e: any) => e.seq === writeToolEv.seq);
      assert.ok(writeCompactEv);
      assert.equal(writeCompactEv.payload.name, "write_file");
      assert.equal(writeCompactEv.payload.status, "completed");
      assert.equal(writeCompactEv.payload.toolCallId, "tc_write_huge");
      assert.equal(writeCompactEv.payload.args, undefined);
      assert.equal(writeCompactEv.payload.rawInput, undefined);
      assert.equal(writeCompactEv.payload.content, undefined);
      assert.equal(writeCompactEv.truncated, true);

      const rangeToolsFullRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "thread_read",
        arguments: {
          threadId: tid,
          mode: "range",
          afterSeq: writeToolEv.seq - 1,
          limit: 1,
          includeTools: true,
          full: true,
        },
      });
      const rangeToolsFullBytes = wireBytes(rangeToolsFullRes);
      const rangeToolsFull = parseToolPayload(rangeToolsFullRes);
      assert.equal(rangeToolsFull.events.length, 1);
      assert.equal(rangeToolsFull.events[0].seq, writeToolEv.seq);
      assert.equal(rangeToolsFull.events[0].payload.content, bigFileContent);
      assert.ok(rangeToolsCompactBytes < 7500, `compact includeTools should be < 7.5KB, got ${rangeToolsCompactBytes}`);
      assert.ok(rangeToolsFullBytes > 70_000, `full single write_file should be > 70KB, got ${rangeToolsFullBytes}`);

      // E. delegate_status preserves full final report, compacts tools, avoids duplicating final report in process
      const delDefaultRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "delegate_status",
        arguments: { threadId: tid },
      });
      const delDefault = parseToolPayload(delDefaultRes);
      assert.equal(delDefault.lastMessage, "最終報告：" + unicodeChunk.repeat(180));
      assert.equal(delDefault.lastSeq, trailingTool.seq);
      assert.equal(delDefault.toolCalls, 17);

      const delToolsRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "delegate_status",
        arguments: { threadId: tid, includeTools: true },
      });
      const delToolsBytes = wireBytes(delToolsRes);
      const delTools = parseToolPayload(delToolsRes);
      const dupLast = delTools.process.find((e: any) => e.seq === msg3.seq);
      assert.ok(dupLast);
      assert.equal(dupLast.payload.sameAsLastMessage, true);
      assert.ok(delToolsBytes < 20_000, `delegate_status includeTools should stay compact, got ${delToolsBytes}`);

      // F. tool_search broad vs exact
      const broadSearchRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "tool_search",
        arguments: { query: "thread" },
      });
      const broadSearchBytes = wireBytes(broadSearchRes);
      const broadSearch = parseToolPayload(broadSearchRes);
      assert.ok(broadSearch.tools.length >= 5);
      assert.equal(broadSearch.tools[0].inputSchema, undefined);
      assert.ok(typeof broadSearch.hint === "string");

      const exactSearchRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "tool_search",
        arguments: { query: "thread_read" },
      });
      const exactSearchBytes = wireBytes(exactSearchRes);
      const exactSearch = parseToolPayload(exactSearchRes);
      assert.equal(exactSearch.tools.length, 1);
      assert.equal(exactSearch.tools[0].name, "thread_read");
      assert.ok(exactSearch.tools[0].inputSchema.properties.mode.enum.includes("status"));
      assert.ok(exactSearch.tools[0].inputSchema.properties.full);
      assert.ok(exactSearch.tools[0].inputSchema.properties.includeDiff);

      // G. list_instances compact yet preserves models & usage
      const instRes = await mcpCall(baseUrl, mcpToken, "tools/call", {
        name: "list_instances",
        arguments: {},
      });
      const instBytes = wireBytes(instRes);
      const instPayload = parseToolPayload(instRes);
      const claude = instPayload.instances.find((i: any) => i.id === "inst_claude_shared");
      assert.ok(claude);
      assert.equal(claude.badge, "CL");
      assert.equal(claude.configMode, "shared");
      assert.equal(claude.usage.available, true);
      assert.equal(claude.usage.providerInstanceId, undefined);
      assert.equal(claude.usage.badge, undefined);
      assert.equal(claude.usage.windows[0].usedPercent, 22);

      console.log(
        JSON.stringify({
          tsFixtureUtf8Bytes: {
            threadReadStatus: statusBytes,
            threadReadOverviewCompact: ovCompactBytes,
            threadReadOverviewWithDiff: ovDiffBytes,
            threadReadRangeToolsCompact12: rangeToolsCompactBytes,
            threadReadRangeWriteFull1: rangeToolsFullBytes,
            delegateStatusDefault: wireBytes(delDefaultRes),
            delegateStatusIncludeTools: delToolsBytes,
            toolSearchBroadThread: broadSearchBytes,
            toolSearchExactThreadRead: exactSearchBytes,
            listInstances: instBytes,
          },
        }),
      );
    } finally {
      fs.rmSync(repoDir, { recursive: true, force: true });
    }
  });
});
