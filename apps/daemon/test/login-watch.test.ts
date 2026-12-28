import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import type { ProviderInstance, ProviderUsageSnapshot } from "@tavcode/shared";
import { DaemonStore } from "../src/db/store.js";
import { InstanceManager } from "../src/instances/manager.js";
import { resolveDaemonPaths } from "../src/paths.js";
import { UsageProbeService } from "../src/usage/probes.js";

function makeTempDir(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

describe("UsageProbeService login watcher", () => {
  it("polls a single instance on interval and stops once signedIn becomes true", async () => {
    const tmpDir = makeTempDir("tavcode-login-watch-");
    const paths = resolveDaemonPaths(tmpDir);
    const store = new DaemonStore(paths.dbPath);
    const instances = new InstanceManager(store, paths);
    try {
      const created = instances.create({
        name: "agy-watch-test",
        displayName: "AGY Watch",
        driver: "antigravity",
        configMode: "isolated",
      });
      store.updateProviderInstance(created.id, { signedIn: false });

      let probeCount = 0;
      let updatedEvents = 0;
      const service = new UsageProbeService(store, instances, {
        onInstancesUpdated: () => {
          updatedEvents++;
        },
      });

      // Stub private probeInstance to simulate signing in on the 2nd check
      (service as unknown as {
        probeInstance: (
          envId: string,
          envName: string,
          inst: ProviderInstance,
        ) => Promise<{ snapshot: ProviderUsageSnapshot; accountEmail?: string | null }>;
      }).probeInstance = async (envId, envName, inst) => {
        probeCount++;
        const signedIn = probeCount >= 2;
        return {
          snapshot: {
            environmentId: envId,
            environmentName: envName,
            providerInstanceId: inst.id,
            providerInstanceName: inst.name,
            driver: inst.driver,
            displayName: inst.displayName,
            badge: inst.badge,
            available: signedIn,
            reason: signedIn ? undefined : "not_signed_in",
            windows: signedIn
              ? [{ id: "gemini-5h", kind: "session", label: "5h", usedPercent: 0 }]
              : [],
            checkedAt: new Date().toISOString(),
          },
          accountEmail: signedIn ? "user@example.com" : null,
        };
      };

      service.watchLogin(created.id, { intervalMs: 30, timeoutMs: 2000 });
      await new Promise((r) => setTimeout(r, 220));
      service.stopWatchers();

      const updated = instances.get(created.id);
      assert.equal(updated?.signedIn, true);
      assert.equal(updated?.accountEmail, "user@example.com");
      assert.equal(probeCount, 2, "watcher should stop polling after signedIn becomes true");
      assert.ok(updatedEvents >= 1, "should broadcast instances_updated");
    } finally {
      store.close();
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it("stops watching immediately when triggerLoginCheck observes completion", async () => {
    const tmpDir = makeTempDir("tavcode-login-trigger-");
    const paths = resolveDaemonPaths(tmpDir);
    const store = new DaemonStore(paths.dbPath);
    const instances = new InstanceManager(store, paths);
    try {
      const created = instances.create({
        name: "agy-trigger-test",
        displayName: "AGY Trigger",
        driver: "antigravity",
        configMode: "isolated",
      });
      store.updateProviderInstance(created.id, { signedIn: false });

      let probeCount = 0;
      const service = new UsageProbeService(store, instances);
      (service as unknown as {
        probeInstance: (
          envId: string,
          envName: string,
          inst: ProviderInstance,
        ) => Promise<{ snapshot: ProviderUsageSnapshot; accountEmail?: string | null }>;
      }).probeInstance = async (envId, envName, inst) => {
        probeCount++;
        return {
          snapshot: {
            environmentId: envId,
            environmentName: envName,
            providerInstanceId: inst.id,
            providerInstanceName: inst.name,
            driver: inst.driver,
            displayName: inst.displayName,
            badge: inst.badge,
            available: true,
            windows: [{ id: "gemini-5h", kind: "session", label: "5h", usedPercent: 0 }],
            checkedAt: new Date().toISOString(),
          },
          accountEmail: "fast@example.com",
        };
      };

      service.watchLogin(created.id, { intervalMs: 10_000, timeoutMs: 180_000 });
      await service.triggerLoginCheck(created.id, true);
      service.stopWatchers();

      assert.equal(probeCount, 1);
      const updated = instances.get(created.id);
      assert.equal(updated?.signedIn, true);
      assert.equal(updated?.accountEmail, "fast@example.com");
    } finally {
      store.close();
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
