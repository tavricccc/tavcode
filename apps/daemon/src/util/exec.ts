import { execFile, spawn, type StdioOptions } from "node:child_process";
import { promisify } from "node:util";
import fs from "node:fs";
import path from "node:path";

const execFileAsyncInternal = promisify(execFile);

export interface ExecResult {
  stdout: string;
  stderr: string;
  exitCode: number;
}

export async function runCommand(
  command: string,
  args: string[],
  options: {
    cwd?: string;
    env?: NodeJS.ProcessEnv;
    timeoutMs?: number;
    maxBuffer?: number;
  } = {},
): Promise<ExecResult> {
  try {
    // npm on Windows is a batch shim. Only pass fixed package-manager arguments to cmd.
    const npmShim=process.platform==="win32" && path.basename(command).toLowerCase()==="npm.cmd";
    const { stdout, stderr } = await execFileAsyncInternal(npmShim?"cmd.exe":command, npmShim?["/d","/c",command,...args]:args, {
      cwd: options.cwd,
      env: options.env ?? process.env,
      timeout: options.timeoutMs ?? 15_000,
      maxBuffer: options.maxBuffer ?? 8 * 1024 * 1024,
      windowsHide: true,
      encoding: "utf8",
    });
    return {
      stdout: stdout ?? "",
      stderr: stderr ?? "",
      exitCode: 0,
    };
  } catch (err) {
    const e = err as { stdout?: string; stderr?: string; code?: number | string; message?: string };
    return {
      stdout: typeof e.stdout === "string" ? e.stdout : "",
      stderr: typeof e.stderr === "string" ? e.stderr : (e.message ?? ""),
      exitCode: typeof e.code === "number" ? e.code : 1,
    };
  }
}

export async function resolveBinaryOnPath(candidates: string[]): Promise<string | null> {
  const isWin = process.platform === "win32";
  const pathEnv = process.env.PATH ?? "";
  const dirs = pathEnv.split(path.delimiter).filter(Boolean);
  const exts = isWin
    ? (process.env.PATHEXT ?? ".EXE;.CMD;.BAT;.COM")
        .split(";")
        .map((e) => e.trim())
        .filter(Boolean)
    : [""];

  for (const candidate of candidates) {
    if (path.isAbsolute(candidate) && fs.existsSync(candidate)) {
      return candidate;
    }
    for (const dir of dirs) {
      for (const ext of exts) {
        const hasExt = ext && candidate.toLowerCase().endsWith(ext.toLowerCase());
        const full = path.join(dir, hasExt ? candidate : `${candidate}${ext}`);
        try {
          if (fs.existsSync(full) && fs.statSync(full).isFile()) {
            return full;
          }
        } catch {
          // ignore unreadable entries
        }
      }
      if (!isWin) {
        const full = path.join(dir, candidate);
        try {
          if (fs.existsSync(full) && fs.statSync(full).isFile()) {
            return full;
          }
        } catch {
          // ignore
        }
      }
    }
  }
  return null;
}

export async function killProcessTree(pid: number): Promise<boolean> {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  if (process.platform === "win32") {
    const result = await runCommand("taskkill", ["/PID", String(pid), "/T", "/F"], {
      timeoutMs: 10_000,
    });
    return result.exitCode === 0;
  }
  try {
    process.kill(-pid, "SIGTERM");
    return true;
  } catch {
    try {
      process.kill(pid, "SIGTERM");
      return true;
    } catch {
      return false;
    }
  }
}

export function isProcessAlive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    return code === "EPERM";
  }
}

export function spawnDetachedCommand(
  command: string,
  args: string[],
  options: {
    cwd?: string;
    env?: NodeJS.ProcessEnv;
    windowsHide?: boolean;
    onExit?: (code: number | null) => void;
  } = {},
): { pid: number | null } {
  const isWin = process.platform === "win32";
  const windowsHide = options.windowsHide ?? false;
  const child = isWin && /\.(cmd|bat|ps1)$/i.test(command)
    ? spawn(
        /\.ps1$/i.test(command) ? "powershell.exe" : "cmd.exe",
        /\.ps1$/i.test(command)
          ? ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", command, ...args]
          : ["/c", command, ...args],
        {
          cwd: options.cwd,
          env: options.env ?? process.env,
          detached: true,
          stdio: "ignore",
          windowsHide,
        },
      )
    : spawn(command, args, {
        cwd: options.cwd,
        env: options.env ?? process.env,
        detached: true,
        stdio: "ignore",
        windowsHide,
      });
  if (options.onExit) {
    child.once("exit", (code) => {
      options.onExit?.(code);
    });
  }
  child.unref();
  return { pid: child.pid ?? null };
}

export function spawnCmdAware(
  command: string,
  args: string[],
  options: {
    cwd?: string;
    env?: NodeJS.ProcessEnv;
    stdio?: StdioOptions;
    windowsHide?: boolean;
  } = {},
) {
  const isWin = process.platform === "win32";
  const stdio = options.stdio ?? "pipe";
  if (isWin && /\.(cmd|bat)$/i.test(command)) {
    return spawn("cmd.exe", ["/c", command, ...args], {
      cwd: options.cwd,
      env: options.env ?? process.env,
      stdio,
      windowsHide: options.windowsHide ?? true,
    });
  }
  if (isWin && /\.ps1$/i.test(command)) {
    return spawn(
      "powershell.exe",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", command, ...args],
      {
        cwd: options.cwd,
        env: options.env ?? process.env,
        stdio,
        windowsHide: options.windowsHide ?? true,
      },
    );
  }
  return spawn(command, args, {
    cwd: options.cwd,
    env: options.env ?? process.env,
    stdio,
    windowsHide: options.windowsHide ?? true,
  });
}
