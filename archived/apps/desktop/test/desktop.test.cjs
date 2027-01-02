const assert = require("node:assert/strict");
const { test, after } = require("node:test");
const { EventEmitter } = require("node:events");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tavcode-desktop-"));
after(() => fs.rmSync(dir, { recursive: true, force: true }));
const handlers = new Map();
const updater = new EventEmitter();
const application = { isPackaged: true, getPath: () => dir, getVersion: () => "1.0.0" };
const shellCalls = [];
require.cache[require.resolve("electron")] = { exports: {
  app: application, Notification: { isSupported: () => false },
  shell: {
    openPath: async p => { shellCalls.push(["openPath", p]); return ""; },
    showItemInFolder: p => { shellCalls.push(["showItemInFolder", p]); },
  },
  ipcMain: { removeHandler: key => handlers.delete(key), handle: (key, fn) => handlers.set(key, fn) },
} };
require.cache[require.resolve("electron-updater")] = { exports: { autoUpdater: updater } };
process.env.TAVCODE_DAEMON_URL = "http://127.0.0.1:4380";
const { registerIpcHandlers } = require("../dist/ipc");
const { desktopUpdates } = require("../dist/updates");
const { getHealth, waitUntilStopped } = require("../dist/daemonManager");

test("only the app main frame can invoke desktop operations", () => {
  const origin = "http://127.0.0.1:4380";
  const frame = { url: origin + "/" };
  const sender = { mainFrame: frame };
  const win = { webContents: sender, isDestroyed: () => false };
  registerIpcHandlers({ getAllowedOrigins: () => [origin], getMainWindow: () => win, getDaemonUrl: () => origin });
  const invoke = senderFrame => handlers.get("tavcode:get-daemon-url")({sender, senderFrame});
  assert.equal(invoke(frame), origin);
  assert.throws(() => invoke({...frame}), /Unauthorized/);
  assert.throws(() => invoke(null), /Unauthorized/);
  frame.url = "data:text/html,offline";
  assert.throws(() => invoke(frame), /Unauthorized/);
});

test("openFile and openFolder block executables, UNC paths, and mismatched types", async () => {
  const origin = "http://127.0.0.1:4380";
  const frame = { url: origin + "/" };
  const sender = { mainFrame: frame };
  const win = { webContents: sender, isDestroyed: () => false };
  registerIpcHandlers({ getAllowedOrigins: () => [origin], getMainWindow: () => win, getDaemonUrl: () => origin });
  const ev = { sender, senderFrame: frame };

  const sampleTxt = path.join(dir, "readme.txt");
  const sampleBat = path.join(dir, "run.bat");
  const sampleSub = path.join(dir, "sub");
  fs.writeFileSync(sampleTxt, "hello");
  fs.writeFileSync(sampleBat, "@echo hi");
  fs.mkdirSync(sampleSub, { recursive: true });

  shellCalls.length = 0;
  await handlers.get("tavcode:open-file")(ev, "readme.txt", dir);
  assert.deepEqual(shellCalls.at(-1), ["openPath", sampleTxt]);

  await assert.rejects(() => handlers.get("tavcode:open-file")(ev, "run.bat", dir), /安全考量/);
  await assert.rejects(() => handlers.get("tavcode:open-file")(ev, "sub", dir), /不是檔案/);
  await assert.rejects(() => handlers.get("tavcode:open-file")(ev, "\\\\evil\\share\\a.txt", dir), /UNC/);

  await handlers.get("tavcode:open-folder")(ev, sampleSub);
  assert.deepEqual(shellCalls.at(-1), ["openPath", sampleSub]);
  await handlers.get("tavcode:open-folder")(ev, "sub", dir);
  assert.deepEqual(shellCalls.at(-1), ["openPath", sampleSub]);
  await assert.rejects(() => handlers.get("tavcode:open-folder")(ev, sampleTxt), /不是資料夾/);
  await assert.rejects(() => handlers.get("tavcode:open-folder")(ev, sampleBat), /不是資料夾/);

  await handlers.get("tavcode:reveal-file")(ev, "run.bat", dir);
  assert.deepEqual(shellCalls.at(-1), ["showItemInFolder", sampleBat]);
});

test("a generic response or health timeout cannot confirm startup or shutdown", async t => {
  const request = t.mock.method(global, "fetch", async () => new Response("OK"));
  assert.equal(await getHealth(), null);
  request.mock.mockImplementation(async () => { throw new Error("timeout"); });
  assert.equal(await waitUntilStopped(1), false);
});

test("updates honor the preference, require idle shutdown support and wait for a confirmed stop", async t => {
  let installed, busy = true, supported = false, stopped = false;
  updater.checkForUpdates = async () => {
    updater.emit("update-available", {version:"1.1.0"});
    updater.emit("download-progress", {percent:45.4});
    return {downloadPromise: Promise.resolve()};
  };
  updater.quitAndInstall = (...args) => { installed = args; };
  t.mock.method(global, "fetch", async url => {
    if (url.endsWith("/api/health")) {
      if (stopped) throw new TypeError("offline", {cause:{code:"ECONNREFUSED"}});
      return Response.json({ ok:true, environmentId:"local", supportsIdleShutdown:supported });
    }
    assert.ok(url.endsWith("/api/shutdown?forUpdate=1"));
    if (busy) return new Response(null, {status:409});
    stopped = true;
    return Response.json({ok:true});
  });
  const updates = desktopUpdates("win32");
  assert.equal((await updates.action(false)).automatic, false);
  assert.equal((await updates.action("check")).percent, 45);
  updater.emit("update-downloaded", {version:"1.1.0"});
  assert.equal(await updates.installOnExit(), false);
  assert.match((await updates.action("install")).message, /重新啟動本機/);
  supported = true;
  assert.match((await updates.action("install")).message, /工作進行中/);
  assert.equal(installed, undefined);
  busy = false;
  await updates.action(true);
  assert.equal(await updates.installOnExit(), true);
  assert.deepEqual(installed, [true, false]);
});
