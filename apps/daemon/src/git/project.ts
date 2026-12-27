import fs from "node:fs";
import path from "node:path";
import { runCommand } from "../util/exec.js";

export function repository(remote: string) {
  try {
    const url = new URL(remote.trim().replace(/^([\w.-]+@[\w.-]+):/, "ssh://$1/"));
    if (!["ssh:", "https:", "http:", "git:"].includes(url.protocol)) return;
    const name = url.pathname.replace(/^\/+|\/+$/g, "").replace(/\.git$/, "");
    if (name.includes("/")) return { name, repoKey: url.host + "/" + name };
  } catch {
    // A filesystem remote has no stable identity across computers.
  }
}

const cache = new Map<string, { expires: number; value: ReturnType<typeof repository> }>();
export async function identifyProject(cwd: string) {
  const entry = cache.get(cwd);
  if (entry && entry.expires > Date.now()) return entry.value;
  if (!fs.existsSync(path.join(cwd, ".git"))) return;
  const result = await runCommand("git", ["remote", "get-url", "origin"], { cwd });
  const value = repository(result.stdout);
  cache.set(cwd, { expires: Date.now() + 60000, value });
  return value;
}

export async function pullIfClean(cwd: string) {
  if (!fs.existsSync(path.join(cwd, ".git"))) return;
  const git = (...args: string[]) => runCommand("git", args, {
    cwd, timeoutMs: 30000, env: { ...process.env, GIT_TERMINAL_PROMPT: "0", GCM_INTERACTIVE: "never" },
  });
  if ((await git("rev-parse", "--verify", "@{u}")).exitCode) return;
  const status = await git("status", "--porcelain");
  if (status.exitCode) throw new Error("無法檢查 Git 狀態，請重試或關閉 Auto Pull");
  if (status.stdout.trim()) return "有未提交的修改，已略過 Auto Pull";
  const result = await git("pull", "--ff-only", "--no-rebase", "--no-autostash");
  if (result.exitCode) throw new Error("Auto Pull 失敗，請檢查網路或分支後重試，或關閉 Auto Pull 再送出");
}

const pending = new Map<string, Promise<void>>();
export async function serializeStart<T>(cwd: string, start: () => Promise<T>) {
  const key = await fs.promises.realpath(cwd).catch(() => path.resolve(cwd));
  const previous = pending.get(key);
  let release!: () => void;
  const done = new Promise<void>((resolve) => { release = resolve; });
  pending.set(key, done);
  await previous;
  try {
    return await start();
  } finally {
    release();
    if (pending.get(key) === done) pending.delete(key);
  }
}
