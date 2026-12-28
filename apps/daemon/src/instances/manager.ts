import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { CreateInstanceInput, DriverKind, ProviderInstance, UpdateInstanceInput } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import { getInstanceDir, type DaemonPaths } from "../paths.js";
import { resolveBinaryOnPath, runCommand, spawnDetachedCommand } from "../util/exec.js";

export interface InstanceManagerEvents {
  onInstancesUpdated?: (instances: ProviderInstance[]) => void;
  hostHome?: string;
}

function lstatSafe(target: string): fs.Stats | null {
  try {
    return fs.lstatSync(target);
  } catch {
    return null;
  }
}

function statSafe(target: string): fs.Stats | null {
  try {
    return fs.statSync(target);
  } catch {
    return null;
  }
}

export class InstanceManager {
  constructor(
    private readonly store: DaemonStore,
    private readonly paths: DaemonPaths,
    private readonly events: InstanceManagerEvents = {},
  ) {}

  list(): ProviderInstance[] {
    return this.store.listProviderInstances();
  }

  get(idOrName: string): ProviderInstance | null {
    return this.store.getProviderInstance(idOrName);
  }

  create(input: CreateInstanceInput): ProviderInstance {
    const instance = this.store.createProviderInstance({
      name: input.name,
      displayName: input.displayName,
      badge: input.badge,
      driver: input.driver,
      configMode: input.configMode,
      shareHostConfig: input.shareHostConfig,
      configDir: input.configDir,
      accountDir: input.accountDir,
      command: input.command,
      launchArgs: input.launchArgs,
      env: input.env,
      defaultModel: input.defaultModel,
      showInUsage: input.showInUsage,
    });
    if (instance.configMode === "isolated") {
      this.ensureIsolatedDirs(instance);
    }
    this.notify();
    return instance;
  }

  recordModels(id: string, models: NonNullable<ProviderInstance["models"]>, current?: string) {
    const instance = this.get(id);
    if (!instance || !models.length) return;
    const defaultModel = models.some((m) => m.id === instance.defaultModel) ? instance.defaultModel : current;
    if (instance.defaultModel === defaultModel && JSON.stringify(instance.models) === JSON.stringify(models))
      return;
    this.store.updateProviderInstance(id, { models, defaultModel: defaultModel ?? null });
    this.notify();
  }

  update(id: string, patch: UpdateInstanceInput): ProviderInstance | null {
    const updated = this.store.updateProviderInstance(id, patch);
    if (!updated) return null;
    if (updated.configMode === "isolated") {
      this.ensureIsolatedDirs(updated);
    }
    this.notify();
    return updated;
  }

  remove(id: string): boolean {
    const deleted = this.store.deleteProviderInstance(id);
    if (deleted) {
      this.notify();
    }
    return deleted;
  }

  ensureIsolatedDirs(instance: ProviderInstance, hostHome = this.events.hostHome ?? os.homedir()): string {
    const baseDir = instance.accountDir || instance.configDir || getInstanceDir(this.paths, instance.id);
    fs.mkdirSync(baseDir, { recursive: true });
    if (instance.driver === "antigravity") {
      const isolatedHome = instance.accountDir || path.join(baseDir, "home");
      fs.mkdirSync(path.join(isolatedHome, ".gemini"), { recursive: true });
    }
    this.syncHostConfigLinks(instance, baseDir, hostHome);
    return baseDir;
  }

  private syncHostConfigLinks(instance: ProviderInstance, baseDir: string, hostHome: string): void {
    const enabled = instance.shareHostConfig !== false;
    if (instance.driver === "claude") {
      const srcRoot = path.join(hostHome, ".claude");
      const dstRoot = instance.configDir || baseDir;
      this.syncLinkGroup(
        srcRoot,
        dstRoot,
        ["CLAUDE.md", "settings.json", "keybindings.json"],
        ["agents", "commands", "hooks", "plugins", "rules", "skills"],
        enabled,
      );
      return;
    }
    if (instance.driver === "codex") {
      const srcRoot = path.join(hostHome, ".codex");
      const dstRoot = instance.configDir || baseDir;
      this.syncLinkGroup(
        srcRoot,
        dstRoot,
        ["AGENTS.md", "config.toml"],
        ["agents", "plugins", "rules", "skills"],
        enabled,
      );
      return;
    }
    // antigravity: isolated HOME / USERPROFILE
    const isolatedHome = instance.accountDir || path.join(baseDir, "home");
    this.syncLinkGroup(
      path.join(hostHome, ".gemini"),
      path.join(isolatedHome, ".gemini"),
      ["GEMINI.md"],
      ["config"],
      enabled,
    );
    this.syncLinkGroup(
      path.join(hostHome, ".gemini", "antigravity-cli"),
      path.join(isolatedHome, ".gemini", "antigravity-cli"),
      ["settings.json", "mcp_config.json"],
      ["skills", "agents"],
      enabled,
    );
    this.syncDirLink(path.join(hostHome, ".ssh"), path.join(isolatedHome, ".ssh"), enabled);
  }

  private syncLinkGroup(
    srcRoot: string,
    dstRoot: string,
    files: string[],
    dirs: string[],
    enabled: boolean,
  ): void {
    if (path.resolve(srcRoot) === path.resolve(dstRoot)) return;
    for (const file of files) {
      this.syncFileLink(path.join(srcRoot, file), path.join(dstRoot, file), enabled);
    }
    for (const dir of dirs) {
      this.syncDirLink(path.join(srcRoot, dir), path.join(dstRoot, dir), enabled);
    }
  }

  private syncFileLink(src: string, dst: string, enabled: boolean): void {
    const dstLstat = lstatSafe(dst);
    if (enabled) {
      if (dstLstat) return;
      const srcStat = statSafe(src);
      if (!srcStat?.isFile()) return;
      try {
        fs.mkdirSync(path.dirname(dst), { recursive: true });
        try {
          fs.linkSync(src, dst);
        } catch {
          fs.symlinkSync(src, dst, "file");
        }
      } catch {
        // Ignore link errors (e.g. sandboxed host home or unsupported filesystem)
      }
      return;
    }
    if (!dstLstat) return;
    try {
      if (dstLstat.isSymbolicLink()) {
        fs.unlinkSync(dst);
        return;
      }
      const srcStat = statSafe(src);
      if (srcStat && dstLstat.isFile() && srcStat.dev === dstLstat.dev && srcStat.ino === dstLstat.ino) {
        fs.unlinkSync(dst);
      }
    } catch {
      // Ignore cleanup errors
    }
  }

  private syncDirLink(src: string, dst: string, enabled: boolean): void {
    const dstLstat = lstatSafe(dst);
    if (enabled) {
      if (dstLstat) return;
      const srcStat = statSafe(src);
      if (!srcStat?.isDirectory()) return;
      try {
        fs.mkdirSync(path.dirname(dst), { recursive: true });
        fs.symlinkSync(src, dst, process.platform === "win32" ? "junction" : "dir");
      } catch {
        // Ignore link errors
      }
      return;
    }
    if (!dstLstat?.isSymbolicLink()) return;
    try {
      if (process.platform === "win32") {
        fs.rmdirSync(dst);
      } else {
        fs.unlinkSync(dst);
      }
    } catch {
      try {
        fs.unlinkSync(dst);
      } catch {
        // Ignore cleanup errors
      }
    }
  }

  /**
   * Builds the child process environment for a provider instance.
   * When configMode === "shared", host defaults are inherited untouched.
   * When configMode === "isolated", driver-specific config directories are injected
   * under `<appData>/instances/<id>/` (or custom `configDir`/`accountDir`).
   */
  buildEnv(instance: ProviderInstance, extraEnv?: Record<string, string>): NodeJS.ProcessEnv {
    const env: NodeJS.ProcessEnv = { ...process.env };
    if (instance.configMode === "isolated") {
      const baseDir = this.ensureIsolatedDirs(instance);
      if (instance.driver === "claude") {
        env.CLAUDE_CONFIG_DIR = instance.configDir || baseDir;
      } else if (instance.driver === "codex") {
        env.CODEX_HOME = instance.configDir || baseDir;
      } else if (instance.driver === "antigravity") {
        // agy CLI reads os.UserHomeDir() (USERPROFILE on Windows, HOME on Unix) and
        // stores tokens in the OS keyring unless AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1.
        const isolatedHome = instance.accountDir || path.join(baseDir, "home");
        env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE = "1";
        env.HOME = isolatedHome;
        if (process.platform === "win32") {
          env.USERPROFILE = isolatedHome;
        }
        if (!env.GIT_CONFIG_GLOBAL) {
          const hostGitConfig = path.join(os.homedir(), ".gitconfig");
          if (fs.existsSync(hostGitConfig)) {
            env.GIT_CONFIG_GLOBAL = hostGitConfig;
          }
        }
        if (instance.configDir) {
          env.XDG_CONFIG_HOME = instance.configDir;
        }
      }
    } else if (instance.configDir) {
      if (instance.driver === "claude") env.CLAUDE_CONFIG_DIR = instance.configDir;
      if (instance.driver === "codex") env.CODEX_HOME = instance.configDir;
      if (instance.driver === "antigravity") env.XDG_CONFIG_HOME = instance.configDir;
    }

    if (instance.env) {
      for (const [k, v] of Object.entries(instance.env)) {
        env[k] = v;
      }
    }
    if (extraEnv) {
      for (const [k, v] of Object.entries(extraEnv)) {
        env[k] = v;
      }
    }
    return env;
  }

  async launchLogin(
    idOrName: string,
    options?: { onExit?: () => void },
  ): Promise<{ ok: boolean; command: string; args: string[]; pid: number | null; message: string }> {
    const instance = this.get(idOrName);
    if (!instance) {
      throw new Error(`Provider instance "${idOrName}" not found`);
    }

    const env = this.buildEnv(instance);
    const { binary, args } = await this.resolveLoginCommand(instance.driver);
    if (!binary) {
      return {
        ok: false,
        command: instance.driver,
        args,
        pid: null,
        message: `CLI for "${instance.driver}" not found on PATH`,
      };
    }

    // Attempt to launch in an interactive terminal window on Windows, closing automatically on exit 0
    // and pausing on non-zero exit so errors remain visible.
    if (process.platform === "win32") {
      const cmdLine = [binary, ...args].map((part) => (part.includes(" ") ? `"${part}"` : part)).join(" ");
      const res = spawnDetachedCommand(
        "cmd.exe",
        [
          "/d",
          "/c",
          "start",
          `tavcode login (${instance.name})`,
          "/wait",
          "cmd.exe",
          "/d",
          "/c",
          `call ${cmdLine} || pause`,
        ],
        {
          env,
          windowsHide: true,
          onExit: () => options?.onExit?.(),
        },
      );
      return {
        ok: true,
        command: binary,
        args,
        pid: res.pid,
        message: `Launched ${instance.driver} login for instance "${instance.name}" (${instance.configMode})`,
      };
    }

    const res = spawnDetachedCommand(binary, args, {
      env,
      onExit: () => options?.onExit?.(),
    });
    return {
      ok: true,
      command: binary,
      args,
      pid: res.pid,
      message: `Launched ${instance.driver} login for instance "${instance.name}" (${instance.configMode})`,
    };
  }

  async detectCliVersion(driver: DriverKind): Promise<string | null> {
    const candidates = driver === "antigravity" ? ["agy", "antigravity"] : [driver];
    const bin = await resolveBinaryOnPath(candidates);
    if (!bin) return null;
    const res = await runCommand(bin, ["--version"], { timeoutMs: 8000 });
    const text = (res.stdout || res.stderr).trim();
    const match = text.match(/(\d+\.\d+\.\d+(?:[-+][\w.]+)?)/);
    return match ? match[1] : text.split(/\r?\n/)[0]?.slice(0, 40) || null;
  }

  private async resolveLoginCommand(driver: DriverKind): Promise<{ binary: string | null; args: string[] }> {
    if (driver === "claude") {
      return { binary: await resolveBinaryOnPath(["claude"]), args: ["login"] };
    }
    if (driver === "codex") {
      return { binary: await resolveBinaryOnPath(["codex"]), args: ["login"] };
    }
    return { binary: await resolveBinaryOnPath(["agy", "antigravity"]), args: ["login"] };
  }

  private notify(): void {
    this.events.onInstancesUpdated?.(this.list());
  }
}
