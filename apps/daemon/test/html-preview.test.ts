import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import {
  inlineLocalImagesInHtml,
  loadAndPrepareHtml,
  validateHtmlLayout,
} from "../src/mcp/htmlPreview.js";

describe("htmlPreview helpers", () => {
  it("rejects viewport-height units in CSS", () => {
    assert.ok(validateHtmlLayout("<style>body { height: 100vh; }</style>"));
    assert.ok(validateHtmlLayout('<div style="min-height: 50dvh"></div>'));
    assert.equal(validateHtmlLayout("<style>body { height: 320px; }</style>"), null);
  });

  it("inlines local absolute image paths as data URIs", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-html-test-"));
    try {
      const pngPath = path.join(dir, "dot.png");
      // 1x1 transparent PNG
      const png = Buffer.from(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
        "base64",
      );
      fs.writeFileSync(pngPath, png);

      const input = `<!doctype html><html><body><img src="${pngPath}"></body></html>`;
      const out = inlineLocalImagesInHtml(input);
      assert.ok(out.includes("data:image/png;base64,iVBORw0KGgo"));

      const loaded = loadAndPrepareHtml({ html: input });
      assert.ok(loaded.includes("data:image/png;base64,"));
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
