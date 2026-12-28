import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, describe, it } from "node:test";
import { DaemonServer } from "../src/server.js";
import { mimeTypeForPath } from "../src/util/clipboardFiles.js";

describe("Clipboard files & attachment handling", () => {
  let tmpDir: string;
  let daemon: DaemonServer;
  let baseUrl: string;

  before(async () => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-clipboard-test-"));
    daemon = new DaemonServer({
      appDataDir: tmpDir,
      port: 0,
      enableBackgroundTimers: false,
      extraThemeDirs: [],
    });
    const info = await daemon.start();
    baseUrl = info.url;
  });

  after(async () => {
    await daemon.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("maps common file extensions to MIME types", () => {
    assert.equal(mimeTypeForPath("photo.PNG"), "image/png");
    assert.equal(mimeTypeForPath("report.pdf"), "application/pdf");
    assert.equal(mimeTypeForPath("notes.md"), "text/markdown");
    assert.equal(mimeTypeForPath("archive.zip"), "application/zip");
    assert.equal(mimeTypeForPath("unknown.xyz123"), "application/octet-stream");
  });

  it("allows loopback /api/clipboard/files and blocks remote/proxied requests", async () => {
    const localRes = await fetch(`${baseUrl}/api/clipboard/files`);
    assert.equal(localRes.status, 200);
    const localBody = (await localRes.json()) as { files: unknown[] };
    assert.ok(Array.isArray(localBody.files));

    const remoteRes = await fetch(`${baseUrl}/api/clipboard/files`, {
      headers: { "cf-ray": "test-ray", "cf-connecting-ip": "203.0.113.10" },
    });
    assert.ok(remoteRes.status === 401 || remoteRes.status === 403);
  });
});
