import fs from "node:fs";
import { DaemonStore } from "./db/store.js";
import { resolveDaemonPaths } from "./paths.js";
import { DaemonServer } from "./server.js";

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

async function runMigrateOnly(): Promise<void> {
  const paths = resolveDaemonPaths();
  if (!fs.existsSync(paths.dbPath)) {
    console.log("[tavcode-migrate] no existing database found, skipping");
    return;
  }
  const store = new DaemonStore(paths.dbPath);
  try {
    const res = store.runVersionMigrationIfNeeded();
    if (res.ran && res.report) {
      const r = res.report;
      console.log(
        `[tavcode-migrate] compacted DB: ${formatMb(r.beforeDbBytes)} -> ${formatMb(r.afterDbBytes)} ` +
          `(reclaimed ${formatMb(r.reclaimedBytes)}, removed ${r.eventsRemoved} events, compacted ${r.eventsCompacted}, stripped ${r.imagesStripped} inline images)`,
      );
    } else {
      console.log("[tavcode-migrate] database already up to date");
    }
  } finally {
    store.close();
  }
}

async function main(): Promise<void> {
  if (process.argv.includes("--migrate-only")) {
    await runMigrateOnly();
    process.exit(0);
  }

  const daemon = new DaemonServer();
  const info = await daemon.start();
  console.log(`[tavcode-daemon] listening on ${info.url} (env=${daemon.store.getEnvironmentId()})`);

  let shuttingDown = false;
  const shutdown = async (signal: string) => {
    if (shuttingDown) return;
    shuttingDown = true;
    console.log(`[tavcode-daemon] received ${signal}, shutting down...`);
    await daemon.close();
    process.exit(0);
  };

  process.on("SIGINT", () => void shutdown("SIGINT"));
  process.on("SIGTERM", () => void shutdown("SIGTERM"));
}

void main().catch((err) => {
  console.error("[tavcode-daemon] fatal startup error:", err);
  process.exit(1);
});
