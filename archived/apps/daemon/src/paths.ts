import os from "node:os";
import path from "node:path";
import fs from "node:fs";
import type { DriverKind } from "@tavcode/shared";

export interface DaemonPaths {
  appDataDir: string;
  dbPath: string;
  instancesDir: string;
  runtimesDir: string;
  themesDir: string;
  worktreesDir: string;
}

export function resolveDaemonPaths(overrideAppDataDir?: string): DaemonPaths {
  const appDataDir = path.resolve(
    overrideAppDataDir || process.env.TAVCODE_DATA_DIR || path.join(os.homedir(), ".tavcode"),
  );
  return {
    appDataDir,
    dbPath: path.join(appDataDir, "tavcode.db"),
    instancesDir: path.join(appDataDir, "instances"),
    runtimesDir: path.join(appDataDir, "runtimes"),
    themesDir: path.join(appDataDir, "themes"),
    worktreesDir: path.join(appDataDir, "worktrees"),
  };
}

export function ensureDaemonDirs(paths: DaemonPaths): void {
  for (const dir of [
    paths.appDataDir,
    paths.instancesDir,
    paths.runtimesDir,
    paths.themesDir,
    paths.worktreesDir,
  ]) {
    fs.mkdirSync(dir, { recursive: true });
  }
}

export function getInstanceDir(paths: DaemonPaths, instanceId: string): string {
  return path.join(paths.instancesDir, instanceId);
}

export function getRuntimeDir(paths: DaemonPaths, driver: DriverKind): string {
  return path.join(paths.runtimesDir, driver);
}
