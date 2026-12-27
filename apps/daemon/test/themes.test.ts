import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { isValidThemeJsonV1, ThemeManager } from "../src/themes/manager.js";

describe("ThemeManager", () => {
  it("validates Theme JSON v1 and imports custom themes", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-theme-test-"));
    try {
      const manager = new ThemeManager(dir, []);
      assert.equal(isValidThemeJsonV1({ version: 2, name: "Bad" }), false);

      const imported = manager.importTheme({
        version: 1,
        name: "Quiet Slate",
        appearance: "dark",
        colors: { canvas: "#111318", text: "#E5E7EB" },
      });
      assert.equal(imported.id, "quiet-slate");
      assert.equal(fs.existsSync(imported.filePath), true);

      const list = manager.list();
      assert.equal(list.length, 1);
      assert.equal(list[0].theme.name, "Quiet Slate");

      assert.throws(() => manager.importTheme({ bad: true }), /Invalid Theme JSON v1/);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("does not auto-discover external themes by default, and loads explicit extra dirs", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-theme-user-"));
    const extraDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-theme-ext-"));
    try {
      const defaultManager = new ThemeManager(dir);
      assert.deepEqual(defaultManager.list(), []);

      fs.writeFileSync(
        path.join(extraDir, "custom-extra.json"),
        JSON.stringify({
          version: 1,
          name: "Custom Extra",
          appearance: "light",
          colors: { canvas: "#FFFFFF", text: "#111111" },
        }),
        "utf8",
      );

      const manager = new ThemeManager(dir, [extraDir]);
      const themes = manager.list();
      assert.equal(themes.length, 1);
      assert.equal(themes[0].id, "custom-extra");
      assert.equal(themes[0].source, "external");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
      fs.rmSync(extraDir, { recursive: true, force: true });
    }
  });
});
