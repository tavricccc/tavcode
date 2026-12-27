import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DaemonStore } from "../src/db/store.js";

function withTempStore(fn: (store: DaemonStore, dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-store-test-"));
  const store = new DaemonStore(path.join(dir, "test.db"));
  try {
    fn(store, dir);
  } finally {
    store.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

describe("DaemonStore", () => {
  it("seeds default provider instances once on first boot", () => {
    withTempStore((store) => {
      const list = store.listProviderInstances();
      assert.equal(list.length, 3);
      assert.ok(list.every(i=>!i.defaultModel&&!i.models?.length));
      assert.equal(store.getAppSettings().activeThemeId,"default");
      assert.equal(store.getAppSettings().appearance,"light");
      assert.deepEqual(
        list.map((i) => i.name).sort(),
        ["agy", "claude", "codex"],
      );
      assert.ok(list.every((i) => i.configMode === "shared"));
    });
  });

  it("supports provider instance CRUD and enforces unique names", () => {
    withTempStore((store) => {
      const created = store.createProviderInstance({
        name: "Work Codex",
        driver: "codex",
        configMode: "isolated",
      });
      assert.equal(created.name, "work-codex");
      assert.equal(created.badge, "WO");
      assert.equal(store.getProviderInstance("WORK-CODEX")?.id, created.id);

      assert.throws(() => {
        store.createProviderInstance({
          name: "work-codex",
          driver: "codex",
          configMode: "shared",
        });
      }, /already exists/);

      const updated = store.updateProviderInstance(created.id, { displayName: "Codex Work", badge: "CW" });
      assert.equal(updated?.displayName, "Codex Work");
      assert.equal(updated?.badge, "CW");

      assert.equal(store.deleteProviderInstance(created.id), true);
      assert.equal(store.getProviderInstance(created.id), null);
    });
  });

  it("creates threads with thr_ IDs, appends auto-increment seq events, and searches events", () => {
    withTempStore((store) => {
      const inst = store.getProviderInstance("claude")!;
      const parent = store.createThread({
        environmentId: store.getEnvironmentId(),
        environmentName: "local",
        title: "Parent task",
        cwd: os.tmpdir(),
        providerInstanceId: inst.id,
        providerInstanceName: inst.name,
        providerDriver: inst.driver,
        providerBadge: inst.badge,
        model: "claude-sonnet-4-5",
        thinkingLevel: "medium",
        runtimeMode: "auto",
      });
      assert.match(parent.id, /^thr_[a-z0-9]+$/);

      const child = store.createThread({
        environmentId: store.getEnvironmentId(),
        environmentName: "local",
        parentThreadId: parent.id,
        title: "Child subagent",
        cwd: os.tmpdir(),
        providerInstanceId: inst.id,
        providerInstanceName: inst.name,
        providerDriver: inst.driver,
        providerBadge: inst.badge,
        model: "claude-sonnet-4-5",
        thinkingLevel: "low",
        runtimeMode: "auto",
        status: "running",
      });
      assert.equal(child.parentThreadId, parent.id);

      const refreshedParent = store.getThread(parent.id)!;
      assert.equal(refreshedParent.totalSubagents, 1);
      assert.equal(refreshedParent.activeSubagents, 1);

      const e1 = store.appendEvent(parent.id, "user_message", { content: "Investigate quantum widget bug" });
      const e2 = store.appendEvent(parent.id, "assistant_message", { content: "Checking the parser now." });
      assert.ok(e2.seq > e1.seq);

      const stats = store.getThreadSummaryStats(parent.id);
      assert.equal(stats.totalEvents, 2);
      assert.equal(stats.userMessages, 1);
      assert.equal(stats.assistantMessages, 1);

      const hits = store.searchThreadEvents(parent.id, "quantum widget");
      assert.equal(hits.length, 1);
      assert.equal(hits[0].seq, e1.seq);

      store.updateThread(child.id, { status: "idle" });
      assert.equal(store.getThread(parent.id)!.activeSubagents, 0);
    });
  });

  it("hides raw tunnel token from AppSettings", () => {
    withTempStore((store) => {
      const updated = store.updateAppSettings({
        tunnelEnabled: true,
        tunnelHostname: "dev.example.com",
        tunnelToken: "super-secret-token",
      });
      assert.equal(updated.hasTunnelToken, true);
      assert.equal(updated.tunnelHostname, "dev.example.com");
      assert.equal("tunnelToken" in updated, false);
      assert.equal(store.getTunnelToken(), "super-secret-token");
    });
  });
});
