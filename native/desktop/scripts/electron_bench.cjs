const { app, BrowserWindow } = require("electron");
const fs = require("node:fs");

const t0 = performance.now();
const targetUrl = process.env.BENCH_URL;
const outFile = process.env.BENCH_OUT;
const userDir = process.env.BENCH_USER_DATA;
if (userDir) app.setPath("userData", userDir);

app.whenReady().then(async () => {
  const win = new BrowserWindow({
    width: 1280,
    height: 820,
    show: true,
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  });
  win.webContents.once("did-finish-load", async () => {
    const found = await win.webContents.executeJavaScript(`
      new Promise((resolve) => {
        const start = Date.now();
        const check = () => {
          if (document.querySelector('[data-thread-item]')) {
            return requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
          }
          if (Date.now() - start > 8000) return resolve(false);
          requestAnimationFrame(check);
        };
        check();
      })
    `);
    if (!found) {
      console.error("Timed out waiting for [data-thread-item]");
      app.exit(1);
      return;
    }
    const interactiveMs = performance.now() - t0;
    const metrics = app.getAppMetrics();
    const totalKb = metrics.reduce((acc, m) => acc + (m.memory ? m.memory.workingSetSize : 0), 0);
    fs.writeFileSync(
      outFile,
      JSON.stringify({
        interactive_ms: Number(interactiveMs.toFixed(2)),
        rss_mb: Number((totalKb / 1024).toFixed(1)),
        procs: metrics.length,
      }) + "\n"
    );
    app.quit();
  });
  await win.loadURL(targetUrl);
});
