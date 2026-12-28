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

  it("saves uploaded files to temp preserving basename and exact bytes", async () => {
    const payload = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x00, 0x01, 0x02]);
    const res = await fetch(`${baseUrl}/api/uploads/temp`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        files: [
          {
            name: "photo.png",
            mimeType: "image/png",
            dataUrl: `data:image/png;base64,${payload.toString("base64")}`,
          },
        ],
      }),
    });
    assert.equal(res.status, 200);
    const body = (await res.json()) as { files: Array<{ name: string; mimeType: string; path: string }> };
    assert.equal(body.files.length, 1);
    assert.equal(body.files[0].name, "photo.png");
    assert.equal(path.basename(body.files[0].path), "photo.png");
    assert.deepEqual(fs.readFileSync(body.files[0].path), payload);
    fs.rmSync(path.dirname(body.files[0].path), { recursive: true, force: true });

    const rawRes = await fetch(`${baseUrl}/api/uploads/temp?name=raw.bin&mimeType=application/octet-stream`, {
      method: "POST",
      headers: { "Content-Type": "application/octet-stream" },
      body: payload,
    });
    assert.equal(rawRes.status, 200);
    const rawBody = (await rawRes.json()) as { files: Array<{ name: string; mimeType: string; path: string }> };
    assert.equal(rawBody.files.length, 1);
    assert.equal(path.basename(rawBody.files[0].path), "raw.bin");
    assert.deepEqual(fs.readFileSync(rawBody.files[0].path), payload);
    fs.rmSync(path.dirname(rawBody.files[0].path), { recursive: true, force: true });
  });
});
