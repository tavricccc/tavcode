import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DaemonStore } from "../src/db/store.js";
import { InstanceManager } from "../src/instances/manager.js";
import { resolveDaemonPaths } from "../src/paths.js";
import {
  parseAgyLoginEmail,
  parseClaudeAuthStatus,
  parseCodexAccount,
} from "../src/usage/probes.js";

describe("Provider account parsing & Antigravity isolation", () => {
  it("extracts Antigravity email from agy login --status", () => {
    assert.equal(
      parseAgyLoginEmail("Signed in as alice@example.com (Google OAuth)."),
      "alice@example.com",
    );
    assert.equal(parseAgyLoginEmail("Error: not signed in; run 'agy.exe login' to sign in"), null);
    assert.equal(parseAgyLoginEmail(""), null);
  });

  it("extracts Claude email and plan from claude auth status JSON", () => {
    const parsed = parseClaudeAuthStatus(
      JSON.stringify({
        loggedIn: true,
        email: "dev@example.com",
        subscriptionType: "pro",
        planTier: "pro",
      }),
    );
    assert.deepEqual(parsed, { loggedIn: true, email: "dev@example.com", planLabel: "pro" });

    assert.deepEqual(parseClaudeAuthStatus(JSON.stringify({ loggedIn: false })), {
      loggedIn: false,
      email: null,
      planLabel: null,
    });
    assert.deepEqual(parseClaudeAuthStatus("not json"), {
      loggedIn: null,
      email: null,
      planLabel: null,
    });
  });

  it("extracts Codex email and plan from account/read response", () => {
    assert.deepEqual(
      parseCodexAccount({ account: { email: "codex@example.com", planType: "plus" } }),
      { email: "codex@example.com", planLabel: "plus" },
    );
    assert.deepEqual(parseCodexAccount({ email: "flat@example.com", plan_type: "team" }), {
      email: "flat@example.com",
      planLabel: "team",
    });
    assert.deepEqual(parseCodexAccount(null), { email: null, planLabel: null });
  });

  it("isolates Antigravity via HOME/USERPROFILE and AGY_CLI_FORCE_FILE_TOKEN_STORAGE", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-agy-iso-"));
    try {
      const paths = resolveDaemonPaths(dir);
      const store = new DaemonStore(paths.dbPath);
      const manager = new InstanceManager(store, paths);

      const isolated = manager.create({
        name: "agy-work",
        displayName: "AGY Work",
        badge: "AW",
        driver: "antigravity",
        configMode: "isolated",
      });
      const isoEnv = manager.buildEnv(isolated);
      const expectedHome = path.join(paths.instancesDir, isolated.id, "home");
      assert.equal(isoEnv.AGY_CLI_FORCE_FILE_TOKEN_STORAGE, "1");
      assert.equal(isoEnv.HOME, expectedHome);
      if (process.platform === "win32") {
        assert.equal(isoEnv.USERPROFILE, expectedHome);
      }
      assert.equal(fs.existsSync(path.join(expectedHome, ".gemini")), true);

      const shared = manager.create({
        name: "agy-shared-test",
        displayName: "AGY Shared",
        badge: "AS",
        driver: "antigravity",
        configMode: "shared",
      });
      const sharedEnv = manager.buildEnv(shared);
      assert.equal(sharedEnv.AGY_CLI_FORCE_FILE_TOKEN_STORAGE, process.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE);
      assert.equal(sharedEnv.USERPROFILE, process.env.USERPROFILE);

      store.close();
    } finally {
      fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
    }
  });

  it("hard-links shared rules/config and junctions skills without leaking credentials", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-link-test-"));
    const fakeHome = path.join(dir, "host-home");
    try {
      // Seed fake host home for claude, codex, and antigravity
      fs.mkdirSync(path.join(fakeHome, ".claude", "skills", "demo"), { recursive: true });
      fs.writeFileSync(path.join(fakeHome, ".claude", "CLAUDE.md"), "# Global Claude Rules");
      fs.writeFileSync(path.join(fakeHome, ".claude", ".credentials.json"), '{"secret":"claude"}');
      fs.writeFileSync(path.join(fakeHome, ".claude", "skills", "demo", "SKILL.md"), "skill");

      fs.mkdirSync(path.join(fakeHome, ".codex", "skills"), { recursive: true });
      fs.writeFileSync(path.join(fakeHome, ".codex", "AGENTS.md"), "# Global Codex Rules");
      fs.writeFileSync(path.join(fakeHome, ".codex", "auth.json"), '{"secret":"codex"}');

      fs.mkdirSync(path.join(fakeHome, ".gemini", "config", "skills"), { recursive: true });
      fs.mkdirSync(path.join(fakeHome, ".gemini", "antigravity-cli"), { recursive: true });
      fs.writeFileSync(path.join(fakeHome, ".gemini", "GEMINI.md"), "# Global Gemini Rules");
      fs.writeFileSync(path.join(fakeHome, ".gemini", "antigravity-unified-session"), "secret-session");
      fs.writeFileSync(path.join(fakeHome, ".gemini", "antigravity-cli", "settings.json"), '{"a":1}');
      fs.writeFileSync(path.join(fakeHome, ".gemini", "antigravity-cli", "antigravity-oauth-token"), "secret-token");

      fs.mkdirSync(path.join(dir, "appdata"), { recursive: true });
      const paths = resolveDaemonPaths(path.join(dir, "appdata"));
      const store = new DaemonStore(paths.dbPath);
      const manager = new InstanceManager(store, paths, { hostHome: fakeHome });

      // 1. Claude isolated with shareHostConfig = true
      const claudeIso = manager.create({
        name: "claude-work",
        driver: "claude",
        configMode: "isolated",
        shareHostConfig: true,
      });
      const claudeDir = manager.ensureIsolatedDirs(claudeIso, fakeHome);
      assert.equal(fs.readFileSync(path.join(claudeDir, "CLAUDE.md"), "utf8"), "# Global Claude Rules");
      assert.equal(
        fs.statSync(path.join(claudeDir, "CLAUDE.md")).ino,
        fs.statSync(path.join(fakeHome, ".claude", "CLAUDE.md")).ino,
      );
      assert.equal(fs.existsSync(path.join(claudeDir, "skills", "demo", "SKILL.md")), true);
      assert.equal(fs.existsSync(path.join(claudeDir, ".credentials.json")), false);

      // Toggle off -> links removed, host files untouched
      const claudeOff = manager.update(claudeIso.id, { shareHostConfig: false })!;
      manager.ensureIsolatedDirs(claudeOff, fakeHome);
      assert.equal(fs.existsSync(path.join(claudeDir, "CLAUDE.md")), false);
      assert.equal(fs.existsSync(path.join(claudeDir, "skills")), false);
      assert.equal(fs.existsSync(path.join(fakeHome, ".claude", "CLAUDE.md")), true);
      assert.equal(fs.existsSync(path.join(fakeHome, ".claude", "skills", "demo", "SKILL.md")), true);

      // 2. Codex isolated with shareHostConfig = true
      const codexIso = manager.create({
        name: "codex-work",
        driver: "codex",
        configMode: "isolated",
        shareHostConfig: true,
      });
      const codexDir = manager.ensureIsolatedDirs(codexIso, fakeHome);
      assert.equal(fs.readFileSync(path.join(codexDir, "AGENTS.md"), "utf8"), "# Global Codex Rules");
      assert.equal(fs.existsSync(path.join(codexDir, "auth.json")), false);

      // 3. Antigravity isolated with shareHostConfig = true
      const agyIso = manager.create({
        name: "agy-work2",
        driver: "antigravity",
        configMode: "isolated",
        shareHostConfig: true,
      });
      const agyDir = manager.ensureIsolatedDirs(agyIso, fakeHome);
      const agyHome = path.join(agyDir, "home");
      assert.equal(fs.readFileSync(path.join(agyHome, ".gemini", "GEMINI.md"), "utf8"), "# Global Gemini Rules");
      assert.equal(fs.existsSync(path.join(agyHome, ".gemini", "config", "skills")), true);
      assert.equal(
        fs.readFileSync(path.join(agyHome, ".gemini", "antigravity-cli", "settings.json"), "utf8"),
        '{"a":1}',
      );
      assert.equal(fs.existsSync(path.join(agyHome, ".gemini", "antigravity-unified-session")), false);
      assert.equal(
        fs.existsSync(path.join(agyHome, ".gemini", "antigravity-cli", "antigravity-oauth-token")),
        false,
      );

      // 4. Antigravity isolated with shareHostConfig = false
      const agyClean = manager.create({
        name: "agy-clean",
        driver: "antigravity",
        configMode: "isolated",
        shareHostConfig: false,
      });
      const agyCleanDir = manager.ensureIsolatedDirs(agyClean, fakeHome);
      assert.equal(fs.existsSync(path.join(agyCleanDir, "home", ".gemini", "GEMINI.md")), false);
      assert.equal(fs.existsSync(path.join(agyCleanDir, "home", ".gemini", "config")), false);

      // Remove junctions before recursive rmSync on Windows
      for (const inst of [codexIso, agyIso]) {
        const off = manager.update(inst.id, { shareHostConfig: false })!;
        manager.ensureIsolatedDirs(off, fakeHome);
      }
      assert.equal(fs.existsSync(path.join(codexDir, "skills")), false);
      assert.equal(fs.existsSync(path.join(agyHome, ".gemini", "config")), false);

      store.close();
    } finally {
      try {
        fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
      } catch {
        // Windows sandbox occasionally holds a brief handle on temp dirs after junction removal
      }
    }
  });

  it("searches conversation content across threads and returns snippets", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-search-test-"));
    try {
      const store = new DaemonStore(path.join(dir, "tavcode.db"));
      const envId = store.getEnvironmentId();
      const t1 = store.createThread({
        environmentId: envId,
        environmentName: "local",
        title: "First thread",
        cwd: dir,
        providerInstanceId: "inst_claude_shared",
        providerInstanceName: "claude",
        providerDriver: "claude",
        providerBadge: "CL",
        model: "claude-opus-4-6",
        thinkingLevel: "medium",
        runtimeMode: "full-access",
      });
      store.appendEvent(t1.id, "user_message", { content: "幫我檢查 Cloudflare Workers 自動更新" });
      store.appendEvent(t1.id, "assistant_message", { text: "已完成 Cloudflare PWA 自動更新與快取清理" });

      const hits = store.searchThreadsByContent("Cloudflare");
      assert.equal(hits.length, 1);
      assert.equal(hits[0].threadId, t1.id);
      assert.equal(hits[0].matchCount, 2);
      assert.match(hits[0].snippet, /Cloudflare/);

      assert.deepEqual(store.searchThreadsByContent("不存在的關鍵字xyz"), []);
      store.close();
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
