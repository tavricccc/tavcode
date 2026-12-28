import { execFile, spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { DAEMON_APP_DIR, DAEMON_HOST, DAEMON_PORT, DAEMON_URL } from "./constants";

const execFileAsync = promisify(execFile);

export interface DaemonHealthResponse {
  ok?: boolean;
  pid?: number;
  version?: string;
  [key: string]: unknown;
}

export interface DaemonStartResult {
  url: string;
  started: boolean;
  alreadyRunning: boolean;
  pid: number | null;
  error?: string;
}

export interface DaemonStopResult {
  stopped: boolean;
  method: "already_stopped" | "http_shutdown" | "process_kill" | "failed";
  error?: string;
}

interface DaemonLaunchSpec {
  command: string;
  args: string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
  fallbackToElectronNode: boolean;
}

let lastKnownPid: number | null = null;
let pidFilePath: string | null = null;

export function configureDaemonPidFile(userDataDir: string): void {
  pidFilePath = path.join(userDataDir, "daemon.pid");
}

function readPidFile(): number | null {
  if (!pidFilePath) {
    return null;
  }
  try {
    const raw = fs.readFileSync(pidFilePath, "utf8").trim();
    const parsed = Number.parseInt(raw, 10);
    return Number.isInteger(parsed) && parsed > 0 ? parsed : null;
  } catch {
    return null;
  }
}

function writePidFile(pid: number): void {
  lastKnownPid = pid;
  if (!pidFilePath) {
    return;
  }
  try {
    fs.mkdirSync(path.dirname(pidFilePath), { recursive: true });
    fs.writeFileSync(pidFilePath, `${pid}\n`, "utf8");
  } catch {
    // Non-fatal.
  }
}

function clearPidFile(): void {
  lastKnownPid = null;
  if (!pidFilePath) {
    return;
  }
  try {
    if (fs.existsSync(pidFilePath)) {
      fs.unlinkSync(pidFilePath);
    }
  } catch {
    // Non-fatal.
  }
}

export async function getHealth(
  baseUrl: string = DAEMON_URL,
  timeoutMs = 1500,
): Promise<DaemonHealthResponse | null> {
  try {
    const res = await fetch(`${baseUrl}/api/health`, {
      method: "GET",
      signal: AbortSignal.timeout(timeoutMs),
      headers: { Accept: "application/json" },
    });
    if (!res.ok) {
      return null;
    }
    const text = await res.text();
    let data: DaemonHealthResponse = { ok: true };
    if (text.trim()) {
      try {
        const parsed = JSON.parse(text) as unknown;
        if (parsed && typeof parsed === "object") {
          data = parsed as DaemonHealthResponse;
        }
      } catch {
        // Plain-text 200 OK health response is still considered healthy.
      }
    }
    if (typeof data.pid === "number" && Number.isInteger(data.pid) && data.pid > 0) {
      writePidFile(data.pid);
    }
    return data;
  } catch {
    return null;
  }
}

export async function checkHealth(
  baseUrl: string = DAEMON_URL,
  timeoutMs = 1500,
): Promise<boolean> {
  return (await getHealth(baseUrl, timeoutMs)) !== null;
}

export async function isHttpUrlReachable(
  url: string,
  timeoutMs = 600,
): Promise<boolean> {
  try {
    const res = await fetch(url, {
      method: "GET",
      signal: AbortSignal.timeout(timeoutMs),
    });
    return res.status >= 200 && res.status < 500;
  } catch {
    return false;
  }
}

function resolveTsxCliPath(): string | null {
  try {
    return require.resolve("tsx/cli");
  } catch {
    const candidates = [
      path.join(__dirname, "..", "node_modules", "tsx", "dist", "cli.mjs"),
      path.join(DAEMON_APP_DIR, "node_modules", "tsx", "dist", "cli.mjs"),
      path.join(DAEMON_APP_DIR, "..", "..", "node_modules", "tsx", "dist", "cli.mjs"),
    ];
    for (const candidate of candidates) {
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }
    return null;
  }
}

function resolveDaemonLaunch(preferDev: boolean): DaemonLaunchSpec | null {
  const packagedDaemonEntry = path.join(process.resourcesPath, "daemon", "index.cjs");
  const packagedWebDir = path.join(process.resourcesPath, "web");
  if (fs.existsSync(packagedDaemonEntry)) {
    const packagedEnv: NodeJS.ProcessEnv = {
      ...process.env,
      TAVCODE_DAEMON_HOST: DAEMON_HOST,
      TAVCODE_DAEMON_PORT: String(DAEMON_PORT),
      TAVCODE_WEB_DIST_DIR: packagedWebDir,
      ELECTRON_RUN_AS_NODE: "1",
    };
    return {
      command: process.execPath,
      args: [packagedDaemonEntry],
      cwd: path.dirname(packagedDaemonEntry),
      env: packagedEnv,
      fallbackToElectronNode: false,
    };
  }

  const distEntry = path.join(DAEMON_APP_DIR, "dist", "index.js");
  const srcEntry = path.join(DAEMON_APP_DIR, "src", "index.ts");
  const hasDist = fs.existsSync(distEntry);
  const hasSrc = fs.existsSync(srcEntry);

  const baseEnv: NodeJS.ProcessEnv = {
    ...process.env,
    TAVCODE_DAEMON_HOST: DAEMON_HOST,
    TAVCODE_DAEMON_PORT: String(DAEMON_PORT),
  };
  delete baseEnv.ELECTRON_RUN_AS_NODE;

  const tryDev = () => {
    if (!hasSrc) {
      return null;
    }
    const tsxCli = resolveTsxCliPath();
    if (!tsxCli) {
      return null;
    }
    return {
      command: "node",
      args: [tsxCli, srcEntry],
      cwd: DAEMON_APP_DIR,
      env: baseEnv,
      fallbackToElectronNode: true,
    };
  };

  const tryProd = () => {
    if (!hasDist) {
      return null;
    }
    return {
      command: "node",
      args: [distEntry],
      cwd: DAEMON_APP_DIR,
      env: baseEnv,
      fallbackToElectronNode: true,
    };
  };

  return preferDev ? tryDev() ?? tryProd() : tryProd() ?? tryDev();
}

function spawnDetachedProcess(spec: DaemonLaunchSpec): Promise<number | null> {
  return new Promise((resolve, reject) => {
    const startWith = (command: string, env: NodeJS.ProcessEnv, allowFallback: boolean) => {
      let settled = false;
      const child = spawn(command, spec.args, {
        cwd: spec.cwd,
        env,
        detached: true,
        stdio: "ignore",
        windowsHide: true,
        shell: false,
      });

      child.once("error", (err: NodeJS.ErrnoException) => {
        if (settled) {
          return;
        }
        if (allowFallback && err.code === "ENOENT") {
          settled = true;
          startWith(
            process.execPath,
            { ...env, ELECTRON_RUN_AS_NODE: "1" },
            false,
          );
          return;
        }
        settled = true;
        reject(err);
      });

      child.once("spawn", () => {
        if (settled) {
          return;
        }
        settled = true;
        const pid = typeof child.pid === "number" ? child.pid : null;
        child.unref();
        resolve(pid);
      });
    };

    startWith(spec.command, spec.env, spec.fallbackToElectronNode);
  });
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function ensureDaemonStarted(options?: {
  preferDev?: boolean;
  timeoutMs?: number;
}): Promise<DaemonStartResult> {
  const preferDev = options?.preferDev ?? false;
  const timeoutMs = options?.timeoutMs ?? 15_000;

  const existingHealth = await getHealth(DAEMON_URL, 1200);
  if (existingHealth) {
    return {
      url: DAEMON_URL,
      started: false,
      alreadyRunning: true,
      pid: typeof existingHealth.pid === "number" ? existingHealth.pid : lastKnownPid,
    };
  }

  const spec = resolveDaemonLaunch(preferDev);
  if (!spec) {
    return {
      url: DAEMON_URL,
      started: false,
      alreadyRunning: false,
      pid: null,
      error: `Daemon entrypoint not found in ${DAEMON_APP_DIR} (expected dist/index.js or src/index.ts).`,
    };
  }

  let spawnedPid: number | null = null;
  try {
    spawnedPid = await spawnDetachedProcess(spec);
    if (spawnedPid !== null) {
      writePidFile(spawnedPid);
    }
  } catch (err) {
    return {
      url: DAEMON_URL,
      started: false,
      alreadyRunning: false,
      pid: null,
      error: err instanceof Error ? err.message : String(err),
    };
  }

  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const health = await getHealth(DAEMON_URL, 1000);
    if (health) {
      return {
        url: DAEMON_URL,
        started: true,
        alreadyRunning: false,
        pid: typeof health.pid === "number" ? health.pid : spawnedPid,
      };
    }
    await delay(250);
  }

  return {
    url: DAEMON_URL,
    started: false,
    alreadyRunning: false,
    pid: spawnedPid,
    error: `Timed out waiting for daemon health at ${DAEMON_URL}/api/health after ${timeoutMs}ms.`,
  };
}

export async function waitUntilStopped(timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (!(await checkHealth(DAEMON_URL, 700))) {
      return true;
    }
    await delay(200);
  }
  return !(await checkHealth(DAEMON_URL, 700));
}

async function killProcessTree(pid: number): Promise<boolean> {
  if (!Number.isInteger(pid) || pid <= 0) {
    return false;
  }
  if (process.platform === "win32") {
    try {
      await execFileAsync("taskkill", ["/PID", String(pid), "/T", "/F"], {
        windowsHide: true,
      });
      return true;
    } catch {
      return false;
    }
  }

  try {
    process.kill(-pid, "SIGTERM");
  } catch {
    try {
      process.kill(pid, "SIGTERM");
    } catch {
      return false;
    }
  }

  const stoppedGracefully = await waitUntilStopped(2000);
  if (stoppedGracefully) {
    return true;
  }

  try {
    process.kill(-pid, "SIGKILL");
  } catch {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      return false;
    }
  }
  return true;
}

export async function stopDaemon(): Promise<DaemonStopResult> {
  const health = await getHealth(DAEMON_URL, 1000);
  if (!health) {
    clearPidFile();
    return { stopped: true, method: "already_stopped" };
  }

  const targetPid =
    typeof health.pid === "number" && Number.isInteger(health.pid) && health.pid > 0
      ? health.pid
      : lastKnownPid ?? readPidFile();

  try {
    await fetch(`${DAEMON_URL}/api/shutdown`, {
      method: "POST",
      signal: AbortSignal.timeout(3000),
    });
  } catch {
    // Endpoint may be unavailable or connection closed immediately on exit.
  }

  if (await waitUntilStopped(4000)) {
    clearPidFile();
    return { stopped: true, method: "http_shutdown" };
  }

  if (targetPid !== null) {
    await killProcessTree(targetPid);
    if (await waitUntilStopped(3000)) {
      clearPidFile();
      return { stopped: true, method: "process_kill" };
    }
  }

  return {
    stopped: false,
    method: "failed",
    error: "Daemon did not stop cleanly.",
  };
}
