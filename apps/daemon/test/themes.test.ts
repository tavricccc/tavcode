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

  it("auto-discovers external t3theme directory when present", () => {
    const t3Dir = "C:\\Users\\tav\\projects\\t3theme\\themes";
    if (!fs.existsSync(t3Dir)) return;
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-theme-ext-"));
    try {
      const manager = new ThemeManager(dir, [t3Dir]);
      const themes = manager.list();
      assert.ok(themes.length >= 1);
      assert.ok(themes.some((t) => t.id === "obsidian-prism"));
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
