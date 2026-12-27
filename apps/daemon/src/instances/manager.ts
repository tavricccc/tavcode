import fs from "node:fs";
import path from "node:path";
import type { CreateInstanceInput, DriverKind, ProviderInstance, UpdateInstanceInput } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import { getInstanceDir, type DaemonPaths } from "../paths.js";
import { resolveBinaryOnPath, runCommand, spawnDetachedCommand } from "../util/exec.js";

export interface InstanceManagerEvents {
  onInstancesUpdated?: (instances: ProviderInstance[]) => void;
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

  ensureIsolatedDirs(instance: ProviderInstance): string {
    const baseDir = instance.accountDir || instance.configDir || getInstanceDir(this.paths, instance.id);
    fs.mkdirSync(baseDir, { recursive: true });
    if (instance.driver === "antigravity") {
      fs.mkdirSync(path.join(baseDir, "xdg-config"), { recursive: true });
      fs.mkdirSync(path.join(baseDir, "userdata"), { recursive: true });
    }
    return baseDir;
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
        env.ANTIGRAVITY_USER_DATA_DIR = instance.accountDir || path.join(baseDir, "userdata");
        env.XDG_CONFIG_HOME = instance.configDir || path.join(baseDir, "xdg-config");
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

    // Attempt to launch in an interactive terminal window on Windows, falling back to detached spawn.
    if (process.platform === "win32") {
      const cmdLine = [binary, ...args].map((part) => (part.includes(" ") ? `"${part}"` : part)).join(" ");
      const res = spawnDetachedCommand(
        "cmd.exe",
        ["/c", "start", `tavcode login (${instance.name})`, "cmd.exe", "/k", cmdLine],
        {
          env,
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

    const res = spawnDetachedCommand(binary, args, { env });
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
