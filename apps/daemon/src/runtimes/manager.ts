import fs from "node:fs";
import path from "node:path";
import type { AcpRuntimeInfo, DriverKind } from "@tavcode/shared";
import type { DaemonStore } from "../db/store.js";
import { getRuntimeDir, type DaemonPaths } from "../paths.js";
import { resolveBinaryOnPath, runCommand } from "../util/exec.js";

interface DriverRuntimeSpec {
  driver: DriverKind;
  label: string;
  packageName: string;
  binNames: string[];
  pathFallbackNames: string[];
  installableViaNpm: boolean;
}

const DRIVER_SPECS: Record<DriverKind, DriverRuntimeSpec> = {
  claude: {
    driver: "claude",
    label: "Claude Agent ACP",
    packageName: "@agentclientprotocol/claude-agent-acp",
    binNames: ["claude-agent-acp", "claude-code-acp"],
    pathFallbackNames: ["claude-agent-acp", "claude-code-acp"],
    installableViaNpm: true,
  },
  codex: {
    driver: "codex",
    label: "Codex ACP",
    packageName: "@agentclientprotocol/codex-acp",
    binNames: ["codex-acp"],
    pathFallbackNames: ["codex-acp"],
    installableViaNpm: true,
  },
  antigravity: {
    driver: "antigravity",
    label: "Antigravity ACP",
    packageName: "antigravity-acp",
    binNames: ["antigravity-acp", "agy"],
    pathFallbackNames: ["antigravity-acp", "agy"],
    installableViaNpm: false,
  },
};

export interface RuntimeManagerEvents {
  onRuntimesUpdated?: (runtimes: AcpRuntimeInfo[]) => void;
}

export class RuntimeManager {
  private readonly cache = new Map<DriverKind, AcpRuntimeInfo>();
  private readonly updating = new Set<DriverKind>();

  constructor(
    private readonly store: DaemonStore,
    private readonly paths: DaemonPaths,
    private readonly events: RuntimeManagerEvents = {},
  ) {
    for (const driver of Object.keys(DRIVER_SPECS) as DriverKind[]) {
      const spec = DRIVER_SPECS[driver];
      this.cache.set(driver, {
        driver,
        label: spec.label,
        packageName: spec.packageName,
        installedVersion: null,
        latestVersion: null,
        binaryPath: null,
        customBinaryPath: this.store.getCustomRuntimePaths()[driver] ?? null,
        status: "missing",
        lastCheckedAt: null,
      });
    }
  }

  list(): AcpRuntimeInfo[] {
    return (Object.keys(DRIVER_SPECS) as DriverKind[]).map((driver) => {
      const info = this.cache.get(driver)!;
      const custom = this.store.getCustomRuntimePaths()[driver] ?? null;
      return { ...info, customBinaryPath: custom };
    });
  }

  get(driver: DriverKind): AcpRuntimeInfo {
    const info = this.cache.get(driver)!;
    const custom = this.store.getCustomRuntimePaths()[driver] ?? null;
    return { ...info, customBinaryPath: custom };
  }

  setCustomBinaryPath(driver: DriverKind, binaryPath: string | null): AcpRuntimeInfo {
    this.store.setCustomRuntimePath(driver, binaryPath);
    const updated = this.get(driver);
    if (binaryPath && fs.existsSync(binaryPath)) {
      updated.binaryPath = binaryPath;
      updated.status = "installed";
      updated.error = undefined;
    }
    this.cache.set(driver, updated);
    this.notify();
    return updated;
  }

  async resolveExecutable(driver: DriverKind, instanceCommand?: string): Promise<{ command: string; args: string[] } | null> {
    if (instanceCommand && instanceCommand.trim()) {
      const resolved = await resolveBinaryOnPath([instanceCommand.trim()]);
      return { command: resolved ?? instanceCommand.trim(), args: driver === "antigravity" && /\bagy(?:\.exe)?$/i.test(instanceCommand) ? ["acp"] : [] };
    }

    const custom = this.store.getCustomRuntimePaths()[driver];
    if (custom && fs.existsSync(custom)) {
      return {
        command: custom,
        args: driver === "antigravity" && /\bagy(?:\.exe)?$/i.test(custom) ? ["acp"] : [],
      };
    }

    const managedBin = this.findManagedBinary(driver);
    if (managedBin) {
      return { command: managedBin, args: [] };
    }

    const spec = DRIVER_SPECS[driver];
    const onPath = await resolveBinaryOnPath(spec.pathFallbackNames);
    if (onPath) {
      const isAgy = driver === "antigravity" && /\bagy(?:\.exe)?$/i.test(onPath);
      return { command: onPath, args: isAgy ? ["acp"] : [] };
    }

    return null;
  }

  async checkAll(): Promise<AcpRuntimeInfo[]> {
    await Promise.all((Object.keys(DRIVER_SPECS) as DriverKind[]).map((d) => this.check(d)));
    return this.list();
  }

  async check(driver: DriverKind): Promise<AcpRuntimeInfo> {
    const spec = DRIVER_SPECS[driver];
    const custom = this.store.getCustomRuntimePaths()[driver] ?? null;
    const prev = this.cache.get(driver)!;

    let binaryPath: string | null = null;
    let installedVersion: string | null = null;
    let error: string | undefined;

    if (custom) {
      binaryPath = fs.existsSync(custom) ? custom : null;
      if (!binaryPath) {
        error = `Custom binary not found: ${custom}`;
      }
    }

    if (!binaryPath) {
      binaryPath = this.findManagedBinary(driver);
      if (binaryPath) {
        installedVersion = this.readManagedPackageVersion(driver);
      }
    }

    if (!binaryPath) {
      binaryPath = await resolveBinaryOnPath(spec.pathFallbackNames);
    }

    if (binaryPath && !installedVersion) {
      installedVersion = await this.probeBinaryVersion(binaryPath);
    }

    let latestVersion = prev.latestVersion;
    if (spec.installableViaNpm) {
      latestVersion = await this.fetchLatestNpmVersion(spec.packageName);
    } else if (driver === "antigravity") {
      latestVersion = installedVersion;
    }

    const status: AcpRuntimeInfo["status"] = this.updating.has(driver)
      ? "updating"
      : binaryPath
        ? "installed"
        : error
          ? "error"
          : "missing";

    const info: AcpRuntimeInfo = {
      driver,
      label: spec.label,
      packageName: spec.packageName,
      installedVersion,
      latestVersion,
      binaryPath,
      customBinaryPath: custom,
      status,
      error,
      lastCheckedAt: new Date().toISOString(),
    };
    this.cache.set(driver, info);
    this.notify();
    return info;
  }

  async update(driver: DriverKind): Promise<AcpRuntimeInfo> {
    const spec = DRIVER_SPECS[driver];
    if (this.updating.has(driver)) {
      return this.get(driver);
    }

    if (!spec.installableViaNpm) {
      return this.check(driver);
    }

    this.updating.add(driver);
    const current = this.get(driver);
    this.cache.set(driver, { ...current, status: "updating", error: undefined });
    this.notify();

    try {
      const runtimeDir = getRuntimeDir(this.paths, driver);
      fs.mkdirSync(runtimeDir, { recursive: true });
      const pkgJsonPath = path.join(runtimeDir, "package.json");
      if (!fs.existsSync(pkgJsonPath)) {
        fs.writeFileSync(
          pkgJsonPath,
          JSON.stringify(
            {
              name: `tavcode-runtime-${driver}`,
              private: true,
              version: "1.0.0",
            },
            null,
            2,
          ),
          "utf8",
        );
      }

      const npmBin = (await resolveBinaryOnPath(["npm"])) ?? "npm";
      const res = await runCommand(
        npmBin,
        ["install", "--no-audit", "--no-fund", `${spec.packageName}@latest`],
        {
          cwd: runtimeDir,
          timeoutMs: 180_000,
        },
      );
      if (res.exitCode !== 0) {
        this.updating.delete(driver);
        const failed: AcpRuntimeInfo = {
          ...this.get(driver),
          status: "error",
          error: (res.stderr || res.stdout || "npm install failed").trim().slice(0, 400),
          lastCheckedAt: new Date().toISOString(),
        };
        this.cache.set(driver, failed);
        this.notify();
        return failed;
      }
    } catch (err) {
      this.updating.delete(driver);
      const failed: AcpRuntimeInfo = {
        ...this.get(driver),
        status: "error",
        error: err instanceof Error ? err.message : String(err),
        lastCheckedAt: new Date().toISOString(),
      };
      this.cache.set(driver, failed);
      this.notify();
      return failed;
    }

    this.updating.delete(driver);
    return this.check(driver);
  }

  private findManagedBinary(driver: DriverKind): string | null {
    const spec = DRIVER_SPECS[driver];
    const binDir = path.join(getRuntimeDir(this.paths, driver), "node_modules", ".bin");
    const exts = process.platform === "win32" ? [".cmd", ".exe", ".ps1", ""] : [""];
    for (const binName of spec.binNames) {
      for (const ext of exts) {
        const candidate = path.join(binDir, `${binName}${ext}`);
        if (fs.existsSync(candidate)) {
          return candidate;
        }
      }
    }
    return null;
  }

  private readManagedPackageVersion(driver: DriverKind): string | null {
    const spec = DRIVER_SPECS[driver];
    const pkgPath = path.join(
      getRuntimeDir(this.paths, driver),
      "node_modules",
      ...spec.packageName.split("/"),
      "package.json",
    );
    try {
      if (!fs.existsSync(pkgPath)) return null;
      const parsed = JSON.parse(fs.readFileSync(pkgPath, "utf8")) as { version?: string };
      return parsed.version ?? null;
    } catch {
      return null;
    }
  }

  private async probeBinaryVersion(binaryPath: string): Promise<string | null> {
    const res = await runCommand(binaryPath, ["--version"], { timeoutMs: 8000 });
    const text = (res.stdout || res.stderr).trim();
    const match = text.match(/(\d+\.\d+\.\d+(?:[-+][\w.]+)?)/);
    return match ? match[1] : null;
  }

  private async fetchLatestNpmVersion(packageName: string): Promise<string | null> {
    try {
      const encoded = packageName.startsWith("@")
        ? `@${encodeURIComponent(packageName.slice(1))}`
        : encodeURIComponent(packageName);
      const res = await fetch(`https://registry.npmjs.org/${encoded}/latest`, {
        signal: AbortSignal.timeout(8000),
      });
      if (!res.ok) return null;
      const data = (await res.json()) as { version?: string };
      return typeof data.version === "string" ? data.version : null;
    } catch {
      return null;
    }
  }

  private notify(): void {
    this.events.onRuntimesUpdated?.(this.list());
  }
}
