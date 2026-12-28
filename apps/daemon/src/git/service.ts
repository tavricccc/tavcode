import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import type { DiffFileSummary, FileEntry } from "@tavcode/shared";
import { runCommand } from "../util/exec.js";

const BLOCKED_BASENAMES = new Set([
  ".env",
  ".env.local",
  ".env.development",
  ".env.production",
  ".env.staging",
  ".env.test",
  "id_rsa",
  "id_dsa",
  "id_ecdsa",
  "id_ed25519",
  "authorized_keys",
  "known_hosts",
  ".npmrc",
  ".pypirc",
  "credentials.json",
  "service-account.json",
]);

const BLOCKED_EXTENSIONS = new Set([".pem", ".key", ".p12", ".pfx", ".jks", ".keystore"]);

const IGNORED_DIRS = new Set(["node_modules", ".git", ".next", "dist", "build", ".cache", "target"]);

export function isSensitiveRelativePath(relPath: string): boolean {
  const normalized = relPath.replace(/\\/g, "/").toLowerCase();
  const segments = normalized.split("/").filter(Boolean);
  if (segments.includes(".ssh") || segments.includes(".gnupg") || segments.includes(".aws")) {
    return true;
  }
  const base = segments[segments.length - 1] ?? "";
  if (BLOCKED_BASENAMES.has(base)) return true;
  if (base.startsWith(".env.")) return true;
  if (base.startsWith("id_rsa") || base.startsWith("id_ed25519")) return true;
  const ext = path.extname(base);
  if (BLOCKED_EXTENSIONS.has(ext)) return true;
  return false;
}

export function resolveSafePath(rootDir: string, requestedPath: string): string {
  const root = path.resolve(rootDir);
  const resolved = path.resolve(root, requestedPath || ".");
  const rel = path.relative(root, resolved);
  if (rel === ".." || rel.startsWith(".." + path.sep) || path.isAbsolute(rel)) {
    throw new Error("Path traversal outside workspace root is not allowed");
  }
  if (isSensitiveRelativePath(rel)) {
    throw new Error("Access to sensitive file is blocked");
  }
  return resolved;
}

// Preserve the workspace-relative spelling in the UI, but validate both the
// requested path and the target of any symlink or Windows junction before I/O.
function checkedExistingPath(root: string, requested: string) {
  const full = resolveSafePath(root, requested);
  resolveSafePath(fs.realpathSync(root), fs.realpathSync(full));
  return full;
}

export type DiffSummarySource = "base_commit" | "working_tree" | "unavailable";

export interface DiffSummaryResult {
  branch: string | null;
  added: number;
  removed: number;
  files: DiffFileSummary[];
  source: DiffSummarySource;
}

export function resolvePersistedDiffCounts(
  prev: { diffAdded: number; diffRemoved: number; baseCommit?: string | null },
  diff: DiffSummaryResult | null,
): { diffAdded: number; diffRemoved: number } {
  if (!diff || diff.source === "unavailable") {
    return { diffAdded: prev.diffAdded, diffRemoved: prev.diffRemoved };
  }
  if (prev.baseCommit && diff.source !== "base_commit") {
    return { diffAdded: prev.diffAdded, diffRemoved: prev.diffRemoved };
  }
  return { diffAdded: diff.added, diffRemoved: diff.removed };
}

export function parseGitNumstat(output: string): Map<string, { added: number; removed: number }> {
  const map = new Map<string, { added: number; removed: number }>();
  const nul = output.includes("\0");
  const records = nul ? output.split("\0") : output.split(/\r?\n/);
  for (let i = 0; i < records.length; i++) {
    const line = records[i];
    if (!line.trim()) continue;
    const parts = line.split("\t");
    if (parts.length < 3) continue;
    const added = parts[0] === "-" ? 0 : Number.parseInt(parts[0], 10) || 0;
    const removed = parts[1] === "-" ? 0 : Number.parseInt(parts[1], 10) || 0;
    let filePath = parts.slice(2).join("\t");
    // -z encodes renames as "added TAB removed TAB NUL old NUL new NUL".
    if (nul && !filePath) {
      i += 2;
      filePath = records[i];
    }
    if (!filePath) continue;
    const prev = map.get(filePath) ?? { added: 0, removed: 0 };
    map.set(filePath, { added: prev.added + added, removed: prev.removed + removed });
  }
  return map;
}

export function parseGitStatusPorcelain(output: string): Array<{ path: string; status: DiffFileSummary["status"]; oldPath?: string }> {
  const files: Array<{ path: string; status: DiffFileSummary["status"]; oldPath?: string }> = [];
  const nul = output.includes("\0");
  const records = nul ? output.split("\0") : output.split(/\r?\n/);
  for (let i = 0; i < records.length; i++) {
    const rawLine = records[i];
    if (!rawLine || rawLine.length < 4) continue;
    const xy = rawLine.slice(0, 2);
    const rest = rawLine.slice(3);
    if (!rest) continue;

    if (nul && /[RC]/.test(xy)) {
      const oldPath = records[++i];
      files.push({ path: rest, oldPath, status: xy.includes("R") ? "renamed" : "added" });
    } else if (xy === "??") {
      files.push({ path: rest, status: "untracked" });
    } else if (xy.includes("R") && rest.includes(" -> ")) {
      const [oldPath, newPath] = rest.split(" -> ");
      files.push({ path: newPath, oldPath, status: "renamed" });
    } else if (xy.includes("A")) {
      files.push({ path: rest, status: "added" });
    } else if (xy.includes("D")) {
      files.push({ path: rest, status: "deleted" });
    } else {
      files.push({ path: rest, status: "modified" });
    }
  }
  return files;
}

export function parseGitNameStatus(output: string): Array<{ path: string; status: DiffFileSummary["status"]; oldPath?: string }> {
  const files: Array<{ path: string; status: DiffFileSummary["status"]; oldPath?: string }> = [];
  const records = output.split("\0");
  for (let i = 0; i < records.length; i++) {
    const code = records[i];
    if (!code) continue;
    const kind = code[0];
    if (kind === "R" || kind === "C") {
      const oldPath = records[++i];
      const newPath = records[++i];
      if (!newPath) continue;
      files.push({ path: newPath, oldPath, status: kind === "R" ? "renamed" : "added" });
    } else {
      const filePath = records[++i];
      if (!filePath) continue;
      const status: DiffFileSummary["status"] =
        kind === "A" ? "added" : kind === "D" ? "deleted" : "modified";
      files.push({ path: filePath, status });
    }
  }
  return files;
}

const DEFAULT_WORKTREE_ENV_FILES = [
  ".env",
  ".env.local",
  ".env.development",
  ".env.development.local",
  ".env.test",
];

const WORKTREE_ADJECTIVES = [
  "amber", "blue", "bold", "bright", "calm", "clear", "cool", "crisp",
  "deep", "fair", "fast", "fresh", "gold", "green", "keen", "kind",
  "light", "mint", "neat", "pale", "pure", "quick", "quiet", "red",
  "sharp", "silver", "soft", "still", "sweet", "swift", "warm", "wild",
];

const WORKTREE_NOUNS = [
  "bay", "bear", "bird", "brook", "cedar", "cloud", "cove", "crane",
  "deer", "fern", "field", "finch", "flame", "fox", "grove", "hawk",
  "hill", "lake", "leaf", "maple", "moss", "oak", "owl", "peak",
  "pine", "pond", "reed", "ridge", "river", "rock", "sage", "wolf",
];

export function generateWorktreeSlug(): string {
  const adj = WORKTREE_ADJECTIVES[crypto.randomInt(WORKTREE_ADJECTIVES.length)];
  const noun = WORKTREE_NOUNS[crypto.randomInt(WORKTREE_NOUNS.length)];
  return `${adj}-${noun}`;
}

function resolveInsideRoot(rootDir: string, relPath: string): string | null {
  const root = path.resolve(rootDir);
  const resolved = path.resolve(root, relPath);
  const rel = path.relative(root, resolved);
  if (!rel || rel === ".." || rel.startsWith(".." + path.sep) || path.isAbsolute(rel)) {
    return null;
  }
  return resolved;
}

function readWorktreeIncludeEntries(repoDir: string): string[] {
  const file = path.join(repoDir, ".worktreeinclude");
  if (!fs.existsSync(file)) return [];
  try {
    return fs
      .readFileSync(file, "utf8")
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith("#") && !l.startsWith("!"))
      .map((l) => l.replace(/^\.\//, "").replace(/\/+$/, ""))
      .filter(Boolean);
  } catch {
    return [];
  }
}

function hydrateWorktree(repoDir: string, worktreePath: string): void {
  const linkDir = (rel: string) => {
    const src = resolveInsideRoot(repoDir, rel);
    const dst = resolveInsideRoot(worktreePath, rel);
    if (!src || !dst || fs.existsSync(dst)) return;
    try {
      if (!fs.existsSync(src) || !fs.statSync(src).isDirectory()) return;
      fs.mkdirSync(path.dirname(dst), { recursive: true });
      fs.symlinkSync(src, dst, process.platform === "win32" ? "junction" : "dir");
    } catch {
      // best effort
    }
  };

  const copyFile = (rel: string) => {
    const src = resolveInsideRoot(repoDir, rel);
    const dst = resolveInsideRoot(worktreePath, rel);
    if (!src || !dst || fs.existsSync(dst)) return;
    try {
      if (!fs.existsSync(src) || !fs.statSync(src).isFile()) return;
      fs.mkdirSync(path.dirname(dst), { recursive: true });
      fs.copyFileSync(src, dst);
    } catch {
      // best effort
    }
  };

  for (const rel of readWorktreeIncludeEntries(repoDir)) {
    const src = resolveInsideRoot(repoDir, rel);
    if (!src || !fs.existsSync(src)) continue;
    try {
      const stat = fs.statSync(src);
      if (stat.isDirectory()) linkDir(rel);
      else if (stat.isFile()) copyFile(rel);
    } catch {
      // best effort
    }
  }

  // Zero-config defaults: junction root node_modules (0 extra disk) and copy root .env* files
  linkDir("node_modules");
  for (const envFile of DEFAULT_WORKTREE_ENV_FILES) {
    copyFile(envFile);
  }
}

function unlinkWorktreeSymlinks(repoDir: string, worktreePath: string): void {
  const candidates = new Set(["node_modules", ...readWorktreeIncludeEntries(repoDir)]);
  for (const rel of candidates) {
    const target = resolveInsideRoot(worktreePath, rel);
    if (!target) continue;
    try {
      if (fs.lstatSync(target).isSymbolicLink()) {
        fs.unlinkSync(target);
      }
    } catch {
      // ignore if missing or already removed
    }
  }
}

export interface WorktreeCleanupResult {
  worktreeRemoved: boolean;
  branchDeleted: boolean;
  skippedReason?: "dirty" | "unmerged" | "missing";
}

export class GitService {
  async getCurrentBranch(cwd: string): Promise<string | null> {
    const res = await runCommand("git", ["rev-parse", "--abbrev-ref", "HEAD"], { cwd, timeoutMs: 5000 });
    if (res.exitCode !== 0) return null;
    const branch = res.stdout.trim();
    return branch || null;
  }

  async getHeadCommit(cwd: string): Promise<string | null> {
    const res = await runCommand("git", ["rev-parse", "--verify", "HEAD"], { cwd, timeoutMs: 5000 });
    if (res.exitCode !== 0) return null;
    const sha = res.stdout.trim();
    return sha || null;
  }

  async isGitRepo(cwd: string): Promise<boolean> {
    const res = await runCommand("git", ["rev-parse", "--is-inside-work-tree"], { cwd, timeoutMs: 5000 });
    return res.exitCode === 0 && res.stdout.trim() === "true";
  }

  private countUntrackedLines(cwd: string, relPath: string): { added: number; removed: number } {
    try {
      const full = checkedExistingPath(cwd, relPath);
      if (fs.existsSync(full) && fs.statSync(full).isFile() && fs.statSync(full).size < 256 * 1024) {
        const text = fs.readFileSync(full, "utf8");
        return { added: text && !text.includes("\0") ? text.replace(/\n$/, "").split("\n").length : 0, removed: 0 };
      }
    } catch {
      // ignore unreadable untracked file
    }
    return { added: 0, removed: 0 };
  }

  async getDiffSummary(cwd: string, baseCommit?: string | null): Promise<DiffSummaryResult> {
    if (!cwd || !fs.existsSync(cwd)) {
      return { branch: null, added: 0, removed: 0, files: [], source: "unavailable" };
    }
    const prefixResult = await runCommand("git", ["rev-parse", "--show-prefix"], { cwd, timeoutMs: 5000 });
    if (prefixResult.exitCode !== 0) {
      return { branch: null, added: 0, removed: 0, files: [], source: "unavailable" };
    }

    if (baseCommit) {
      const [branch, nameStatusRes, numstatRes, untrackedRes] = await Promise.all([
        this.getCurrentBranch(cwd),
        runCommand("git", ["diff", "--relative", "--name-status", "-z", baseCommit], { cwd, timeoutMs: 8000 }),
        runCommand("git", ["diff", "--relative", "--numstat", "-z", baseCommit], { cwd, timeoutMs: 8000 }),
        runCommand("git", ["ls-files", "--others", "--exclude-standard", "-z", "--", "."], { cwd, timeoutMs: 8000 }),
      ]);
      if (nameStatusRes.exitCode === 0 && numstatRes.exitCode === 0) {
        const tracked = parseGitNameStatus(nameStatusRes.stdout);
        const numstat = parseGitNumstat(numstatRes.stdout);
        const seen = new Set(tracked.map((f) => f.path));
        const untrackedPaths = untrackedRes.exitCode === 0
          ? untrackedRes.stdout.split("\0").filter((p) => Boolean(p) && !seen.has(p))
          : [];
        const combined = [
          ...tracked,
          ...untrackedPaths.map((p) => ({ path: p, status: "untracked" as const, oldPath: undefined })),
        ];

        let totalAdded = 0;
        let totalRemoved = 0;
        const files: DiffFileSummary[] = combined.map((f) => {
          const counts = f.status === "untracked"
            ? this.countUntrackedLines(cwd, f.path)
            : (numstat.get(f.path) ?? { added: 0, removed: 0 });
          totalAdded += counts.added;
          totalRemoved += counts.removed;
          return {
            path: f.path,
            oldPath: f.oldPath,
            status: f.status,
            added: counts.added,
            removed: counts.removed,
          };
        });
        return { branch, added: totalAdded, removed: totalRemoved, files, source: "base_commit" };
      }
    }

    const [branch, statusRes, unstagedNumstat, stagedNumstat] = await Promise.all([
      this.getCurrentBranch(cwd),
      runCommand("git", ["status", "--porcelain=v1", "-z", "--", "."], { cwd, timeoutMs: 8000 }),
      runCommand("git", ["diff", "--relative", "--numstat", "-z"], { cwd, timeoutMs: 8000 }),
      runCommand("git", ["diff", "--relative", "--cached", "--numstat", "-z"], { cwd, timeoutMs: 8000 }),
    ]);

    const prefix = prefixResult.stdout.replace(/\r?\n$/, "");
    const statusFiles = parseGitStatusPorcelain(statusRes.stdout)
      .filter(f => f.path.startsWith(prefix))
      .map(f => ({ ...f, path: f.path.slice(prefix.length),
        oldPath: f.oldPath?.startsWith(prefix) ? f.oldPath.slice(prefix.length) : undefined }));
    const numstat = new Map<string, { added: number; removed: number }>();

    for (const src of [parseGitNumstat(unstagedNumstat.stdout), parseGitNumstat(stagedNumstat.stdout)]) {
      for (const [k, v] of src.entries()) {
        const prev = numstat.get(k) ?? { added: 0, removed: 0 };
        numstat.set(k, { added: prev.added + v.added, removed: prev.removed + v.removed });
      }
    }

    let totalAdded = 0;
    let totalRemoved = 0;
    const files: DiffFileSummary[] = statusFiles.map((f) => {
      const counts = f.status === "untracked"
        ? this.countUntrackedLines(cwd, f.path)
        : (numstat.get(f.path) ?? { added: 0, removed: 0 });
      totalAdded += counts.added;
      totalRemoved += counts.removed;
      return {
        path: f.path,
        oldPath: f.oldPath,
        status: f.status,
        added: counts.added,
        removed: counts.removed,
      };
    });

    return { branch, added: totalAdded, removed: totalRemoved, files, source: "working_tree" };
  }

  async getFileDiff(cwd: string, relPath: string, baseCommit?: string | null): Promise<{ path: string; diff: string }> {
    const safeFull = resolveSafePath(cwd, relPath);
    const rel = path.relative(path.resolve(cwd), safeFull).replace(/\\/g, "/");

    if (baseCommit) {
      const baseRes = await runCommand("git", ["--literal-pathspecs", "diff", baseCommit, "--", rel], { cwd, timeoutMs: 8000 });
      if (baseRes.exitCode === 0 && baseRes.stdout.trim()) {
        return { path: rel, diff: baseRes.stdout };
      }
    }

    const res = await runCommand("git", ["--literal-pathspecs", "diff", "HEAD", "--", rel], { cwd, timeoutMs: 8000 });
    if (res.exitCode === 0 && res.stdout.trim()) {
      return { path: rel, diff: res.stdout };
    }

    // Check unstaged/staged if HEAD doesn't exist yet (fresh repo)
    const staged = await runCommand("git", ["--literal-pathspecs", "diff", "--cached", "--", rel], { cwd, timeoutMs: 8000 });
    if (staged.stdout.trim()) {
      return { path: rel, diff: staged.stdout };
    }

    // Check untracked file -> synthetic unified diff
    const status = await runCommand("git", ["--literal-pathspecs", "status", "--porcelain=v1", "--", rel], { cwd, timeoutMs: 5000 });
    if (status.stdout.startsWith("??") && fs.existsSync(safeFull) && fs.statSync(safeFull).isFile()) {
      const stat = fs.statSync(safeFull);
      if (stat.size <= 256 * 1024) {
        const content = fs.readFileSync(checkedExistingPath(cwd, rel), "utf8");
        if (!content || content.includes("\0")) return { path: rel, diff: "" };
        const lines = content.replace(/\r?\n$/, "").split(/\r?\n/);
        const body = lines.map((l) => `+${l}`).join("\n");
        return {
          path: rel,
          diff: `diff --git a/${rel} b/${rel}\nnew file mode 100644\n--- /dev/null\n+++ b/${rel}\n@@ -0,0 +1,${lines.length} @@\n${body}\n`,
        };
      }
    }

    return { path: rel, diff: "" };
  }

  listDirectory(cwd: string, subDir = ""): FileEntry[] {
    const root = path.resolve(cwd);
    const targetDir = checkedExistingPath(root, subDir || ".");
    if (!fs.existsSync(targetDir) || !fs.statSync(targetDir).isDirectory()) {
      throw new Error(`Directory not found: ${subDir || "."}`);
    }

    const entries = fs.readdirSync(targetDir, { withFileTypes: true });
    const out: FileEntry[] = [];
    for (const entry of entries) {
      if (entry.isDirectory() && IGNORED_DIRS.has(entry.name)) continue;
      const fullPath = path.join(targetDir, entry.name);
      const rel = path.relative(root, fullPath).replace(/\\/g, "/");
      if (isSensitiveRelativePath(rel)) continue;
      let size: number | undefined;
      if (entry.isFile()) {
        try {
          size = fs.statSync(fullPath).size;
        } catch {
          size = undefined;
        }
      }
      out.push({
        name: entry.name,
        path: rel,
        isDirectory: entry.isDirectory(),
        size,
      });
    }

    out.sort((a, b) => {
      if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1;
      return a.name.localeCompare(b.name);
    });
    return out;
  }

  readFilePreview(
    cwd: string,
    relPath: string,
    maxBytes = 512 * 1024,
  ): { path: string; content: string; truncated: boolean; binary: boolean; mimeType: string; size: number } {
    const full = checkedExistingPath(cwd, relPath);
    const rel = path.relative(path.resolve(cwd), full).replace(/\\/g, "/");
    if (!fs.existsSync(full) || !fs.statSync(full).isFile()) {
      throw new Error(`File not found: ${rel}`);
    }

    const stat = fs.statSync(full);
    const ext = path.extname(rel).toLowerCase();
    const imageMimes: Record<string, string> = {
      ".png": "image/png",
      ".jpg": "image/jpeg",
      ".jpeg": "image/jpeg",
      ".gif": "image/gif",
      ".webp": "image/webp",
      ".svg": "image/svg+xml",
    };
    const mimeType = imageMimes[ext] ?? "text/plain; charset=utf-8";
    const isImage = ext in imageMimes && ext !== ".svg";

    if (isImage) {
      if (stat.size > 4 * 1024 * 1024) {
        return { path: rel, content: "", truncated: true, binary: true, mimeType, size: stat.size };
      }
      const buf = fs.readFileSync(full);
      return {
        path: rel,
        content: `data:${mimeType};base64,${buf.toString("base64")}`,
        truncated: false,
        binary: true,
        mimeType,
        size: stat.size,
      };
    }

    const toRead = Math.min(stat.size, maxBytes);
    const fd = fs.openSync(full, "r");
    const buf = Buffer.alloc(toRead);
    try {
      fs.readSync(fd, buf, 0, toRead, 0);
    } finally {
      fs.closeSync(fd);
    }

    // Detect NUL bytes (binary)
    const sampleLen = Math.min(buf.length, 4096);
    for (let i = 0; i < sampleLen; i += 1) {
      if (buf[i] === 0) {
        return {
          path: rel,
          content: "",
          truncated: stat.size > toRead,
          binary: true,
          mimeType: "application/octet-stream",
          size: stat.size,
        };
      }
    }

    return {
      path: rel,
      content: buf.toString("utf8"),
      truncated: stat.size > maxBytes,
      binary: false,
      mimeType,
      size: stat.size,
    };
  }

  async createWorktree(
    repoDir: string,
    worktreesBaseDir: string,
    threadId: string,
  ): Promise<{ worktreePath: string; branch: string }> {
    if (!(await this.isGitRepo(repoDir))) {
      throw new Error(`Directory "${repoDir}" is not a git repository; cannot create worktree`);
    }
    fs.mkdirSync(worktreesBaseDir, { recursive: true });

    let slug = threadId;
    for (let i = 0; i < 16; i += 1) {
      const candidate = generateWorktreeSlug();
      if (fs.existsSync(path.join(worktreesBaseDir, candidate))) continue;
      const refCheck = await runCommand("git", ["show-ref", "--verify", "--quiet", `refs/heads/tavcode/${candidate}`], {
        cwd: repoDir,
        timeoutMs: 5000,
      });
      if (refCheck.exitCode !== 0) {
        slug = candidate;
        break;
      }
    }

    const branch = `tavcode/${slug}`;
    const worktreePath = path.join(worktreesBaseDir, slug);
    const res = await runCommand("git", ["worktree", "add", "-b", branch, worktreePath, "HEAD"], {
      cwd: repoDir,
      timeoutMs: 30_000,
    });
    if (res.exitCode !== 0) {
      throw new Error(`Failed to create git worktree: ${(res.stderr || res.stdout).trim()}`);
    }
    hydrateWorktree(repoDir, worktreePath);
    return { worktreePath, branch };
  }

  async removeWorktree(repoDir: string, worktreePath: string): Promise<boolean> {
    if (!fs.existsSync(worktreePath)) return false;
    unlinkWorktreeSymlinks(repoDir, worktreePath);
    const res = await runCommand("git", ["worktree", "remove", "--force", worktreePath], {
      cwd: repoDir,
      timeoutMs: 15_000,
    });
    return res.exitCode === 0;
  }

  async cleanupWorktree(
    repoDir: string,
    worktreePath: string,
    branch?: string | null,
  ): Promise<WorktreeCleanupResult> {
    const isManagedBranch = Boolean(branch && branch.startsWith("tavcode/"));
    const exists = fs.existsSync(worktreePath);

    if (exists) {
      const status = await runCommand("git", ["status", "--porcelain=v1"], {
        cwd: worktreePath,
        timeoutMs: 8000,
      });
      if (status.exitCode !== 0 || status.stdout.trim() !== "") {
        return { worktreeRemoved: false, branchDeleted: false, skippedReason: "dirty" };
      }
    }

    if (isManagedBranch) {
      const merged = await runCommand("git", ["merge-base", "--is-ancestor", branch!, "HEAD"], {
        cwd: repoDir,
        timeoutMs: 5000,
      });
      if (merged.exitCode !== 0) {
        return { worktreeRemoved: false, branchDeleted: false, skippedReason: "unmerged" };
      }
    }

    let worktreeRemoved = false;
    if (exists) {
      unlinkWorktreeSymlinks(repoDir, worktreePath);
      const rmRes = await runCommand("git", ["worktree", "remove", worktreePath], {
        cwd: repoDir,
        timeoutMs: 15_000,
      });
      worktreeRemoved = rmRes.exitCode === 0;
      if (!worktreeRemoved) {
        // Retry with --force --force (handles ignored files and submodules; git status was already verified clean)
        const forceRes = await runCommand("git", ["worktree", "remove", "--force", "--force", worktreePath], {
          cwd: repoDir,
          timeoutMs: 15_000,
        });
        worktreeRemoved = forceRes.exitCode === 0;
      }
      if (fs.existsSync(worktreePath)) {
        unlinkWorktreeSymlinks(repoDir, worktreePath);
        try {
          fs.rmSync(worktreePath, { recursive: true, force: true });
        } catch {
          // best effort
        }
        await runCommand("git", ["worktree", "prune"], { cwd: repoDir, timeoutMs: 8000 });
        worktreeRemoved = !fs.existsSync(worktreePath);
      }
    } else {
      await runCommand("git", ["worktree", "prune"], { cwd: repoDir, timeoutMs: 8000 });
    }

    let branchDeleted = false;
    if (isManagedBranch && (worktreeRemoved || !exists)) {
      const delRes = await runCommand("git", ["branch", "-d", branch!], {
        cwd: repoDir,
        timeoutMs: 5000,
      });
      branchDeleted = delRes.exitCode === 0;
    }

    return {
      worktreeRemoved,
      branchDeleted,
      ...(!exists && !branchDeleted ? { skippedReason: "missing" as const } : {}),
    };
  }
}
