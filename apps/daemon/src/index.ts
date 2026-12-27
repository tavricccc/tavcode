import { DaemonServer } from "./server.js";

async function main(): Promise<void> {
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
