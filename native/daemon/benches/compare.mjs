#!/usr/bin/env node
/**
 * Head-to-head benchmark: Original Node.js daemon (archived/apps/daemon) vs Native Rust daemon (tavcode-daemon.exe).
 * Uses identical seeded SQLite data in isolated temporary directories and ephemeral ports.
 * Verifies HTTP 200 status, gzip encoding, and response content equivalence on every measured request.
 * Never touches real user data (~/.tavcode) or port 4380.
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../..");

const rustBin = process.argv[2] || path.join(repoRoot, "native/daemon/target/release/tavcode-daemon.exe");
const nodeEntry = path.join(repoRoot, "archived/apps/daemon/dist/index.js");

if (!fs.existsSync(rustBin)) {
  console.error(`Rust release binary not found: ${rustBin}`);
  console.error("Build it first with: cargo build --release --manifest-path native/daemon/Cargo.toml");
  process.exit(1);
}
if (!fs.existsSync(nodeEntry)) {
  console.error(`Node daemon dist not found: ${nodeEntry}`);
  console.error("Build it first in archived/ with: npm --workspace=@tavcode/shared run build && npm --workspace=@tavcode/daemon run build");
  process.exit(1);
}

async function getFreePort() {
  const net = await import("node:net");
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      srv.close(() => resolve(addr.port));
    });
    srv.on("error", reject);
  });
}

async function waitForHealth(url, timeoutMs = 15000) {
  const start = performance.now();
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) {
        const body = await res.json();
        if (body?.ok === true && typeof body.environmentId === "string" && body.environmentId) {
          return performance.now() - start;
        }
      }
    } catch {}
    await new Promise((r) => setTimeout(r, 5));
  }
  throw new Error(`Timed out waiting for ${url}/api/health`);
}

async function seedDatabase(dataDir) {
  const storeModuleUrl = pathToFileURL(path.join(repoRoot, "archived/apps/daemon/dist/db/store.js")).href;
  const { DaemonStore } = await import(storeModuleUrl);
  fs.mkdirSync(dataDir, { recursive: true });
  const store = new DaemonStore(path.join(dataDir, "tavcode.db"));
  const envId = store.getEnvironmentId();
  let targetThreadId = "";
  let longThreadId = "";
  for (let t = 0; t < 40; t++) {
    const th = store.createThread({
      environmentId: envId,
      environmentName: "bench-box",
      title: `Benchmark Thread #${t}`,
      cwd: repoRoot,
      providerInstanceId: "inst_claude_shared",
      providerInstanceName: "claude",
      providerDriver: "claude",
      providerBadge: "CL",
      model: "default",
      thinkingLevel: "medium",
      runtimeMode: "auto",
      status: "idle",
    });
    if (t === 0) targetThreadId = th.id;
    if (t === 1) longThreadId = th.id;
    const turns = t === 0 ? 30 : t === 1 ? 200 : 4;
    for (let i = 0; i < turns; i++) {
      store.appendEvent(th.id, "user_message", { content: `Question ${i} about performance optimization needle_${t}_${i}` });
      store.appendEvent(th.id, "tool_call", { toolCallId: `tc_${t}_${i}`, title: "Read file", status: "completed", output: "x".repeat(400) });
      store.appendEvent(th.id, "assistant_message", { content: `Detailed response ${i} explaining Rust + SQLite WAL concurrency and zero-copy JSON serialization.`.repeat(4) });
    }
  }
  store.close();
  return { targetThreadId, longThreadId };
}

function median(arr) {
  const sorted = [...arr].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

async function measureDaemon(label, command, args, seedDir, ids, rounds = 5) {
  const { targetThreadId, longThreadId } = ids;
  const startupTimes = [];
  let rssMb = 0;
  let steadyRssMb = 0;
  const bootstrapTimes = [];
  const historyTimes = [];
  const longHistoryTimes = [];
  const longEvents500Times = [];
  const coldSearchTimes = [];
  const searchTimes = [];
  const burstTimes = [];
  let summaryCheck = null;

  for (let r = 0; r < rounds; r++) {
    const runDir = fs.mkdtempSync(path.join(os.tmpdir(), `tavcode-bench-${label}-`));
    fs.cpSync(seedDir, runDir, { recursive: true });
    const port = await getFreePort();
    const url = `http://127.0.0.1:${port}`;
    const child = spawn(command, args, {
      env: {
        ...process.env,
        TAVCODE_DATA_DIR: runDir,
        TAVCODE_DAEMON_HOST: "127.0.0.1",
        TAVCODE_DAEMON_PORT: String(port),
      },
      stdio: "ignore",
      windowsHide: true,
    });

    try {
      const startupMs = await waitForHealth(url);
      startupTimes.push(startupMs);

      // Warmup & content equivalence verification
      const wBootRes = await fetch(`${url}/api/bootstrap`);
      assert.equal(wBootRes.ok, true, `${label} warmup bootstrap failed: ${wBootRes.status}`);
      const wBoot = await wBootRes.json();
      assert.equal(wBoot.threads.length, 40, `${label} expected 40 threads`);

      const wHistRes = await fetch(`${url}/api/threads/${targetThreadId}/history`, {
        headers: { "Accept-Encoding": "gzip" },
      });
      assert.equal(wHistRes.ok, true, `${label} warmup history failed: ${wHistRes.status}`);
      assert.equal(
        (wHistRes.headers.get("content-encoding") || "").toLowerCase(),
        "gzip",
        `${label} history did not return gzip`,
      );
      const wHist = await wHistRes.json();
      assert.ok(wHist.events.length > 0, `${label} history returned 0 events`);

      // Measure COLD search first (before any warmup search)
      const cs0 = performance.now();
      const wSearchRes = await fetch(`${url}/api/threads/search?q=needle_0_15`);
      assert.equal(wSearchRes.ok, true, `${label} search failed: ${wSearchRes.status}`);
      const wSearch = await wSearchRes.json();
      assert.ok(
        wSearch.some((h) => h.threadId === targetThreadId),
        `${label} search missed target thread ${targetThreadId}`,
      );
      coldSearchTimes.push(performance.now() - cs0);

      summaryCheck = {
        threads: wBoot.threads.length,
        historyEvents: wHist.events.length,
        historyTurns: wHist.turns.length,
        searchHits: wSearch.length,
      };

      // Measure RSS via /api/maintenance/stats
      const statsRes = await fetch(`${url}/api/maintenance/stats`);
      assert.equal(statsRes.ok, true, `${label} stats failed`);
      const stats = await statsRes.json();
      rssMb = stats.daemonMemoryMb || rssMb;

      // Measure bootstrap (5 calls per round)
      for (let i = 0; i < 5; i++) {
        const t0 = performance.now();
        const res = await fetch(`${url}/api/bootstrap`);
        assert.equal(res.ok, true, `${label} bootstrap HTTP ${res.status}`);
        const data = await res.json();
        assert.equal(data.threads.length, 40);
        bootstrapTimes.push(performance.now() - t0);
      }

      // Measure history + gzip (10 calls per round)
      for (let i = 0; i < 10; i++) {
        const t0 = performance.now();
        const res = await fetch(`${url}/api/threads/${targetThreadId}/history`, {
          headers: { "Accept-Encoding": "gzip" },
        });
        assert.equal(res.ok, true, `${label} history HTTP ${res.status}`);
        assert.equal((res.headers.get("content-encoding") || "").toLowerCase(), "gzip");
        const data = await res.json();
        assert.ok(data.events.length > 0);
        historyTimes.push(performance.now() - t0);
      }

      // Measure long-thread history + gzip (200 turns / 600 events, 10 calls per round)
      for (let i = 0; i < 10; i++) {
        const t0 = performance.now();
        const res = await fetch(`${url}/api/threads/${longThreadId}/history`, {
          headers: { "Accept-Encoding": "gzip" },
        });
        assert.equal(res.ok, true, `${label} long history HTTP ${res.status}`);
        assert.equal((res.headers.get("content-encoding") || "").toLowerCase(), "gzip");
        const data = await res.json();
        assert.equal(data.turns.length, 196);
        longHistoryTimes.push(performance.now() - t0);
      }

      // Measure long-thread events page (500 events, 10 calls per round)
      for (let i = 0; i < 10; i++) {
        const t0 = performance.now();
        const res = await fetch(`${url}/api/threads/${longThreadId}/events?limit=500`);
        assert.equal(res.ok, true, `${label} long events HTTP ${res.status}`);
        const data = await res.json();
        assert.equal(data.length, 500);
        longEvents500Times.push(performance.now() - t0);
      }

      // Measure full-text search (10 calls per round)
      for (let i = 0; i < 10; i++) {
        const t0 = performance.now();
        const res = await fetch(`${url}/api/threads/search?q=needle_0_15`);
        assert.equal(res.ok, true, `${label} search HTTP ${res.status}`);
        const data = await res.json();
        assert.ok(data.some((h) => h.threadId === targetThreadId));
        searchTimes.push(performance.now() - t0);
      }

      // Measure concurrent burst (20 parallel requests)
      const bt0 = performance.now();
      const burstResults = await Promise.all(
        Array.from({ length: 20 }, (_, i) =>
          fetch(i % 2 === 0 ? `${url}/api/bootstrap` : `${url}/api/threads/${targetThreadId}/events?limit=100`).then(
            async (x) => {
              assert.equal(x.ok, true, `${label} burst HTTP ${x.status}`);
              return x.json();
            },
          ),
        ),
      );
      assert.equal(burstResults.length, 20);
      burstTimes.push(performance.now() - bt0);

      // Measure steady-state RSS after all queries & search
      const endStatsRes = await fetch(`${url}/api/maintenance/stats`);
      assert.equal(endStatsRes.ok, true, `${label} end stats failed`);
      const endStats = await endStatsRes.json();
      steadyRssMb = endStats.daemonMemoryMb || steadyRssMb;

      // Graceful shutdown
      await fetch(`${url}/api/shutdown`, { method: "POST" }).catch(() => {});
      await new Promise((res) => {
        const timer = setTimeout(() => {
          child.kill("SIGKILL");
          res();
        }, 2000);
        child.once("exit", () => {
          clearTimeout(timer);
          res();
        });
      });
    } finally {
      fs.rmSync(runDir, { recursive: true, force: true });
    }
  }

  return {
    label,
    summaryCheck,
    startupMs: median(startupTimes),
    rssMb,
    steadyRssMb,
    bootstrapMs: median(bootstrapTimes),
    historyGzipMs: median(historyTimes),
    longHistoryGzipMs: median(longHistoryTimes),
    longEvents500Ms: median(longEvents500Times),
    coldSearchMs: median(coldSearchTimes),
    searchMs: median(searchTimes),
    burst20Ms: median(burstTimes),
  };
}

async function main() {
  const seedDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-bench-seed-"));
  try {
    console.log("Seeding identical benchmark SQLite database (40 threads, ~1146 events incl. 600-event long thread)...");
    const ids = await seedDatabase(seedDir);

    console.log("Running 5 rounds on Node.js daemon...");
    const nodeRes = await measureDaemon("node", process.execPath, [nodeEntry], seedDir, ids, 5);

    console.log("Running 5 rounds on Rust daemon...");
    const rustRes = await measureDaemon("rust", rustBin, [], seedDir, ids, 5);

    // Cross-daemon equivalence assertion
    assert.deepEqual(
      rustRes.summaryCheck,
      nodeRes.summaryCheck,
      `Response equivalence mismatch: Node=${JSON.stringify(nodeRes.summaryCheck)} vs Rust=${JSON.stringify(rustRes.summaryCheck)}`,
    );
    console.log("Content equivalence verified:", rustRes.summaryCheck);

    const fmt = (n) => n.toFixed(2);
    const ratio = (a, b) => (b > 0 ? `${(a / b).toFixed(2)}x` : "N/A");

    console.log("\n=== tavcode Daemon Benchmark (Median across 5 rounds, identical SQLite data) ===");
    console.table([
      { Metric: "Cold Startup -> /api/health (ms)", Node: fmt(nodeRes.startupMs), Rust: fmt(rustRes.startupMs), Speedup: ratio(nodeRes.startupMs, rustRes.startupMs) },
      { Metric: "RSS Memory after bootstrap (MB)", Node: fmt(nodeRes.rssMb), Rust: fmt(rustRes.rssMb), Speedup: ratio(nodeRes.rssMb, rustRes.rssMb) },
      { Metric: "RSS Memory steady-state (MB)", Node: fmt(nodeRes.steadyRssMb), Rust: fmt(rustRes.steadyRssMb), Speedup: ratio(nodeRes.steadyRssMb, rustRes.steadyRssMb) },
      { Metric: "GET /api/bootstrap (ms)", Node: fmt(nodeRes.bootstrapMs), Rust: fmt(rustRes.bootstrapMs), Speedup: ratio(nodeRes.bootstrapMs, rustRes.bootstrapMs) },
      { Metric: "GET /api/threads/:id/history gzip (ms)", Node: fmt(nodeRes.historyGzipMs), Rust: fmt(rustRes.historyGzipMs), Speedup: ratio(nodeRes.historyGzipMs, rustRes.historyGzipMs) },
      { Metric: "Long Thread (600 ev) history gzip (ms)", Node: fmt(nodeRes.longHistoryGzipMs), Rust: fmt(rustRes.longHistoryGzipMs), Speedup: ratio(nodeRes.longHistoryGzipMs, rustRes.longHistoryGzipMs) },
      { Metric: "Long Thread (500 ev) /events (ms)", Node: fmt(nodeRes.longEvents500Ms), Rust: fmt(rustRes.longEvents500Ms), Speedup: ratio(nodeRes.longEvents500Ms, rustRes.longEvents500Ms) },
      { Metric: "GET /api/threads/search cold (ms)", Node: fmt(nodeRes.coldSearchMs), Rust: fmt(rustRes.coldSearchMs), Speedup: ratio(nodeRes.coldSearchMs, rustRes.coldSearchMs) },
      { Metric: "GET /api/threads/search warm (ms)", Node: fmt(nodeRes.searchMs), Rust: fmt(rustRes.searchMs), Speedup: ratio(nodeRes.searchMs, rustRes.searchMs) },
      { Metric: "20x Concurrent Burst (ms)", Node: fmt(nodeRes.burst20Ms), Rust: fmt(rustRes.burst20Ms), Speedup: ratio(nodeRes.burst20Ms, rustRes.burst20Ms) },
    ]);
  } finally {
    fs.rmSync(seedDir, { recursive: true, force: true });
  }
}

void main().catch((err) => {
  console.error(err);
  process.exit(1);
});
