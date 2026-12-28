import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export function getTempUploadsDir(): string {
  return path.join(os.tmpdir(), "tavcode-uploads");
}

function measureEntry(targetPath: string): { bytes: number; files: number; newestMtimeMs: number } {
  let bytes = 0;
  let files = 0;
  let newestMtimeMs = 0;
  try {
    const stat = fs.statSync(targetPath);
    newestMtimeMs = stat.mtimeMs;
    if (stat.isFile()) {
      return { bytes: stat.size, files: 1, newestMtimeMs: stat.mtimeMs };
    }
    if (!stat.isDirectory()) {
      return { bytes: 0, files: 0, newestMtimeMs: stat.mtimeMs };
    }
    for (const dirent of fs.readdirSync(targetPath, { withFileTypes: true })) {
      const child = measureEntry(path.join(targetPath, dirent.name));
      bytes += child.bytes;
      files += child.files;
      if (child.newestMtimeMs > newestMtimeMs) newestMtimeMs = child.newestMtimeMs;
    }
  } catch {
    // ignore vanished/inaccessible entries
  }
  return { bytes, files, newestMtimeMs };
}

export function getTempUploadsStats(): { bytes: number; count: number } {
  const dir = getTempUploadsDir();
  if (!fs.existsSync(dir)) return { bytes: 0, count: 0 };
  const measured = measureEntry(dir);
  return { bytes: measured.bytes, count: measured.files };
}

export function cleanExpiredTempUploads(
  maxAgeHours: number,
  nowMs = Date.now(),
): { removedCount: number; reclaimedBytes: number } {
  if (!Number.isFinite(maxAgeHours) || maxAgeHours <= 0) {
    return { removedCount: 0, reclaimedBytes: 0 };
  }
  const dir = getTempUploadsDir();
  if (!fs.existsSync(dir)) return { removedCount: 0, reclaimedBytes: 0 };

  const cutoffMs = nowMs - maxAgeHours * 3_600_000;
  let removedCount = 0;
  let reclaimedBytes = 0;

  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return { removedCount: 0, reclaimedBytes: 0 };
  }

  for (const dirent of entries) {
    const fullPath = path.join(dir, dirent.name);
    const measured = measureEntry(fullPath);
    if (measured.newestMtimeMs > 0 && measured.newestMtimeMs <= cutoffMs) {
      try {
        fs.rmSync(fullPath, { recursive: true, force: true });
        removedCount += Math.max(1, measured.files);
        reclaimedBytes += measured.bytes;
      } catch {
        // skip locked files
      }
    }
  }

  return { removedCount, reclaimedBytes };
}

export function countWorktreeDirs(worktreesDir: string): number {
  if (!fs.existsSync(worktreesDir)) return 0;
  try {
    return fs.readdirSync(worktreesDir, { withFileTypes: true }).filter((d) => d.isDirectory()).length;
  } catch {
    return 0;
  }
}
