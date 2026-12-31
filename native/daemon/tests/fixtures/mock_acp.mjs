#!/usr/bin/env node
/**
 * Deterministic local ACP JSON-RPC 2.0 mock adapter for E2E testing tavcode-daemon.
 * Zero network calls (except optional localhost MCP callback to the test daemon itself).
 */
import readline from "node:readline";

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
let nextRpcId = 100;
const pendingClientCalls = new Map();
let mcpUrl = null;
let mcpAuth = null;
let cancelResolve = null;
let currentModel = "mock-sonnet";
let currentEffort = "medium";
let currentMode = "auto";
let turnCount = 0;
let ownTurnOpen = false;
let loaded = null;
const option = (name) => process.argv.find((arg) => arg.startsWith(`--${name}=`))?.split("=")[1];

function send(obj) {
  process.stdout.write(`${JSON.stringify(obj)}\n`);
}

function requestClient(method, params) {
  const id = nextRpcId++;
  return new Promise((resolve) => {
    pendingClientCalls.set(id, resolve);
    send({ jsonrpc: "2.0", id, method, params });
  });
}

function sessionUpdate(sessionId, update) {
  send({
    jsonrpc: "2.0",
    method: "session/update",
    params: { sessionId, update },
  });
}

const say = (sessionId, text) =>
  sessionUpdate(sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });

function endOwnTurn(sessionId) {
  ownTurnOpen = false;
  sessionUpdate(sessionId, { sessionUpdate: "async_task_state_update", asyncTaskId: "own-1", state: "completed" });
}

rl.on("line", async (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let msg;
  try {
    msg = JSON.parse(trimmed);
  } catch {
    return;
  }

  // Response from daemon to our server->client request
  if (msg.id !== undefined && !msg.method) {
    const resolve = pendingClientCalls.get(msg.id);
    if (resolve) {
      pendingClientCalls.delete(msg.id);
      resolve(msg.result);
    }
    return;
  }

  if (msg.method === "session/cancel") {
    if (cancelResolve) {
      cancelResolve();
      cancelResolve = null;
    }
    return;
  }

  if (msg.method === "initialize") {
    send({
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        protocolVersion: 1,
        _meta: { steering: { supported: true } },
        agentCapabilities: {
          loadSession: true,
          promptCapabilities: { image: true, audio: false, embeddedContext: true },
        },
        agentInfo: { name: "mock-acp", version: "1.0.0" },
      },
    });
    return;
  }

  if (msg.method === "session/new" || msg.method === "session/load") {
    const servers = msg.params?.mcpServers ?? [];
    if (servers[0]?.url) {
      mcpUrl = servers[0].url;
      mcpAuth = servers[0].headers?.find((h) => h.name.toLowerCase() === "authorization")?.value ?? null;
    }
  }

  if (msg.method === "session/new") {
    send({
      jsonrpc: "2.0",
      id: msg.id,
      result: {
        sessionId: option("load") === "fails" ? `sess_${process.pid}` : (option("session") ?? "sess_mock_1"),
        availableCommands: [{ name: "compact" }],
        configOptions: [
          {
            id: "model",
            category: "model",
            currentValue: "mock-sonnet",
            options: [
              { value: "mock-sonnet", name: "Mock Sonnet" },
              { value: "mock-opus", name: "Mock Opus" },
            ],
          },
          {
            id: "thought_level",
            category: "thought_level",
            currentValue: "medium",
            options: [
              { value: "low", name: "Low" },
              { value: "medium", name: "Medium" },
              { value: "high", name: "High" },
            ],
          },
          {
            id: "mode",
            category: "mode",
            currentValue: "auto",
            options: [
              { value: "read-only", name: "Read Only" },
              { value: "auto", name: "Auto" },
            ],
          },
        ],
      },
    });
    return;
  }

  if (msg.method === "session/load" && option("load") === "fails") {
    send({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: "No such session" } });
    return;
  }

  if (msg.method === "session/load") {
    loaded = msg.params.sessionId;
    sessionUpdate(msg.params.sessionId, { sessionUpdate: "available_commands_update", availableCommands: [{ name: "resume" }] });
    sessionUpdate("child", { sessionUpdate: "available_commands_update", availableCommands: [{ name: "child-only" }] });
    sessionUpdate(msg.params.sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "history-replay-only" } });
    send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: msg.params?.sessionId ?? "sess_mock_1" } });
    return;
  }

  if (msg.method === "session/set_config_option" || msg.method === "session/set_model" || msg.method === "session/set_mode") {
    if (msg.params?.value === "broken-model") {
      send({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: "Unknown model" } });
      return;
    }
    if (msg.method === "session/set_config_option") {
      if (msg.params?.configId === "model") currentModel = msg.params?.value ?? currentModel;
      if (msg.params?.configId === "thought_level") currentEffort = msg.params?.value ?? currentEffort;
      if (msg.params?.configId === "mode") currentMode = msg.params?.value ?? currentMode;
    }
    send({ jsonrpc: "2.0", id: msg.id, result: {} });
    return;
  }

  if (msg.method === "_session/async_task/stop") {
    const { sessionId, asyncTaskId } = msg.params;
    sessionUpdate(sessionId, { sessionUpdate: "async_task_state_update", asyncTaskId, state: "stopped" });
    send({ jsonrpc: "2.0", id: msg.id, result: { stopped: true } });
    return;
  }

  if (msg.method === "_session/steering") {
    const { sessionId, prompt, _meta } = msg.params;
    if (prompt[0]?.text === "retry-as-prompt" && cancelResolve) {
      send({ jsonrpc: "2.0", id: msg.id, result: { outcome: "promptRequired" } });
      cancelResolve("end_turn");
      cancelResolve = null;
      return;
    }
    if (!cancelResolve || _meta?.steering?.idleBehavior !== "promptRequired") {
      send({ jsonrpc: "2.0", id: msg.id, result: { outcome: "promptRequired" } });
      return;
    }
    sessionUpdate(sessionId, {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: " steered: " + prompt[0].text },
    });
    send({ jsonrpc: "2.0", id: msg.id, result: { outcome: "injected" } });
    cancelResolve("end_turn");
    cancelResolve = null;
    return;
  }

  if (msg.method === "session/prompt") {
    const sessionId = msg.params?.sessionId ?? "sess_mock_1";
    const promptBlocks = msg.params?.prompt ?? [];
    const rawText = promptBlocks.map((b) => b.text ?? "").join(" ").trim();
    if (rawText.startsWith("Another AI agent takes over")) {
      if (option("notes") === "slow") await new Promise((resolve) => setTimeout(resolve, 60_000));
      if (option("notes") === "tool") {
        sessionUpdate(sessionId, { sessionUpdate: "tool_call", toolCallId: "tc_notes", title: "Write", status: "pending" });
      }
      say(sessionId, `NOTES of ${loaded} by ${currentModel}`);
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }
    turnCount += 1;

    let text = rawText;
    const runtimeMatch = rawText.match(/^<runtime_info>([\s\S]*?)<\/runtime_info>\s*([\s\S]*)$/);
    if (turnCount === 1 && !rawText.startsWith("/")) {
      if (!runtimeMatch) {
        send({
          jsonrpc: "2.0",
          id: msg.id,
          error: { code: -32000, message: "Missing <runtime_info> header on first turn" },
        });
        return;
      }
      const header = runtimeMatch[1];
      if (
        !header.includes("tavcode · ") ||
        !header.includes("limit=3") ||
        !header.includes("NEVER proactively read") ||
        !header.includes("exclusively through tavcode delegate_task") ||
        !header.includes('mode="status"') ||
        !header.includes("includeDiff=true") ||
        !header.includes("afterSeq/nextSeq") ||
        !header.includes("full=true")
      ) {
        send({
          jsonrpc: "2.0",
          id: msg.id,
          error: { code: -32000, message: `Invalid <runtime_info> header: ${header.slice(0, 120)}` },
        });
        return;
      }
      text = runtimeMatch[2].trim();
    } else if (runtimeMatch) {
      send({
        jsonrpc: "2.0",
        id: msg.id,
        error: { code: -32000, message: "Unexpected <runtime_info> header on subsequent turn" },
      });
      return;
    }
    let handoff = null;
    const handoffMatch = text.match(/^<handoff ([\s\S]*?)<\/handoff>\s*([\s\S]*)$/);
    if (handoffMatch) {
      handoff = handoffMatch[1];
      text = handoffMatch[2].trim();
    }
    const ctxMatch = text.match(/^<tavcode_context>[\s\S]*?<\/tavcode_context>\s*([\s\S]*)$/);
    if (ctxMatch) {
      text = ctxMatch[1].trim();
    }

    if (text === "hello") {
      sessionUpdate("child", { sessionUpdate: "session_info_update", title: "child-only" });
      sessionUpdate(sessionId, { sessionUpdate: "session_info_update", title: "Untitled" });
      sessionUpdate(sessionId, { sessionUpdate: "session_info_update", title: " Mock\n  greeting " });
      sessionUpdate(sessionId, { sessionUpdate: "session_info_update", title: "replacement" });
      for (const name of ["compact", "review", "review"]) {
        sessionUpdate(sessionId, { sessionUpdate: "available_commands_update", availableCommands: [{ name }] });
      }
      for (let i = 0; i < 2; i++) {
        sessionUpdate(sessionId, { sessionUpdate: "subagent_update", sessionId: "child" });
      }
      sessionUpdate("child", { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "child-only" } });
    }
    // A prompt takes over from the work that the agent began by itself.
    if (ownTurnOpen) {
      await new Promise((resolve) => setTimeout(resolve, 100));
      say(sessionId, " and more");
      endOwnTurn(sessionId);
    }

    if (text === "background_work" || text === "background_open" || text === "background_idle") {
      sessionUpdate(sessionId, {
        sessionUpdate: "async_task_spawned", asyncTaskId: "bg-1", name: "CI", taskType: "shell", canStop: true,
      });
      say(sessionId, "STARTED");
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      if (text === "background_idle") return;
      await new Promise((resolve) => setTimeout(resolve, 600));
      sessionUpdate(sessionId, { sessionUpdate: "async_task_state_update", asyncTaskId: "bg-1", state: "completed" });
      ownTurnOpen = true;
      sessionUpdate(sessionId, {
        sessionUpdate: "async_task_spawned", asyncTaskId: "own-1", taskType: "turn", canStop: true,
        description: 'Background command "CI" completed (exit code 0)',
      });
      sessionUpdate(sessionId, { sessionUpdate: "tool_call", toolCallId: "tc_own", title: "Check", status: "completed" });
      say(sessionId, "WOKE");
      if (text === "background_work") {
        await new Promise((resolve) => setTimeout(resolve, 600));
        endOwnTurn(sessionId);
      }
      return;
    }

    // What the agent was told, and which session it goes on in.
    if (text === "recall") {
      say(sessionId, JSON.stringify({ loaded, handoff }));
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "crash") {
      send({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: "Something broke" } });
      return;
    }

    if (text === "long_answer") {
      say(sessionId, `LONG ${"x".repeat(13_000)}`);
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "unmarked_work") {
      say(sessionId, "STARTED");
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      await new Promise((resolve) => setTimeout(resolve, 200));
      say(sessionId, "LATE");
      sessionUpdate(sessionId, { sessionUpdate: "usage_update", used: 1, size: 10, cost: { amount: 1, currency: "USD" } });
      return;
    }

    if (text === "inspect_state") {
      const attTypes = promptBlocks.slice(1).map((b) => b.type).join(",");
      sessionUpdate(sessionId, {
        sessionUpdate: "agent_message_chunk",
        content: {
          type: "text",
          text: `STATE model=${currentModel} effort=${currentEffort} mode=${currentMode} atts=${attTypes}`,
        },
      });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "rate_limit") {
      sessionUpdate(sessionId, { sessionUpdate: "available_commands_update", availableCommands: [{ name: "usage" }] });
      sessionUpdate(sessionId, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "checking quota" } });
      await new Promise(resolve => setTimeout(resolve, 350));
      send({
        jsonrpc: "2.0",
        id: msg.id,
        error: { code: -32000, message: "429 rate limit exceeded, retry later" },
      });
      return;
    }

    if (text === "quota_notice") {
      sessionUpdate(sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text",
        text: "\n⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 9m17s.\n" } });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "need_approval") {
      const resp = await requestClient("session/request_permission", {
        sessionId,
        toolCall: { toolCallId: "tc_perm_1", title: "Run dangerous command" },
        options: [
          { optionId: "allow_once", kind: "allow_once", name: "Allow once" },
          { optionId: "reject_once", kind: "reject_once", name: "Deny" },
        ],
      });
      const outcome = resp?.outcome?.optionId ?? resp?.outcome?.outcome ?? "unknown";
      sessionUpdate(sessionId, {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: `Approval result: ${outcome}` },
      });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "need_form") {
      const resp = await requestClient("elicitation/create", {
        sessionId,
        mode: "form",
        message: "Pick a color",
        requestedSchema: {
          type: "object",
          required: ["color"],
          properties: {
            color: { type: "string", title: "Color", enum: ["blue", "green"] },
          },
        },
      });
      sessionUpdate(sessionId, {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: `Form answer: ${resp?.action}:${resp?.content?.color ?? ""}` },
      });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "benchmark_wait") {
      await new Promise((resolve) => { cancelResolve = resolve; });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "cancelled" } });
      return;
    }

    if (text === "slow_stop") {
      sessionUpdate(sessionId, {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: "Working slowly..." },
      });
      const reason = await new Promise((res) => {
        cancelResolve = res;
        setTimeout(res, 10_000);
      });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: reason ?? "cancelled" } });
      return;
    }

    if (text === "brief_work") {
      await new Promise((resolve) => setTimeout(resolve, 1_000));
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    if (text === "delegate_via_mcp") {
      // 1. Verify unauthorized MCP request fails with 401
      const badRes = await fetch(mcpUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
      });
      // 2. Call delegate_task using our injected per-thread Bearer token
      const delRes = await fetch(mcpUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json", Authorization: mcpAuth },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 2,
          method: "tools/call",
          params: {
            name: "delegate_task",
            arguments: { instance: "mock-acp", task: "hello", title: "Child Task" },
          },
        }),
      });
      const delJson = await delRes.json();
      const childText = delJson?.result?.content?.[0]?.text ?? "";
      sessionUpdate(sessionId, {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: `MCP unauth=${badRes.status} delegated=${childText}` },
      });
      send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
      return;
    }

    // Default "hello" streaming turn
    sessionUpdate(sessionId, {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "Thinking carefully..." },
    });
    sessionUpdate(sessionId, {
      sessionUpdate: "tool_call",
      toolCallId: "tc_1",
      title: "Read Cargo.toml",
      status: "in_progress",
    });
    sessionUpdate(sessionId, {
      sessionUpdate: "usage_update",
      used: 1234,
      size: 200000,
    });
    sessionUpdate(sessionId, {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "Hello " },
    });
    // Late tool updates must not split a single assistant message.
    sessionUpdate(sessionId, {
      sessionUpdate: "tool_call_update",
      toolCallId: "tc_1",
      status: "completed",
      output: "ok",
    });
    sessionUpdate(sessionId, {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: `from mock ACP (${text})!` },
    });
    send({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } });
  }
});
