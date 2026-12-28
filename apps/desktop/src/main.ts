import fs from "node:fs";
import path from "node:path";
import type { AppSettings } from "@tavcode/shared";
import { BrowserWindow, Menu, app, dialog, shell } from "electron";
import {
  DAEMON_URL,
  VITE_DEV_URL,
  WINDOW_MIN_HEIGHT,
  WINDOW_MIN_WIDTH,
  titleBarOverlay,
} from "./constants";
import {
  checkHealth,
  configureDaemonPidFile,
  ensureDaemonStarted,
  isHttpUrlReachable,
  stopDaemon,
} from "./daemonManager";
import { desktopUpdates } from "./updates";
import { registerIpcHandlers } from "./ipc";
import { createAppTray, type TrayController } from "./tray";
import { attachWindowStateTracker, loadWindowState } from "./windowState";

const cliArgs = new Set(process.argv.slice(1));
const START_IN_BACKGROUND = cliArgs.has("--background");
const DEV_MODE =
  cliArgs.has("--dev") ||
  process.env.TAVCODE_DEV === "1" ||
  process.env.NODE_ENV === "development";

let mainWindow: BrowserWindow | null = null;
let trayController: TrayController | null = null;
let isQuitting = false;
let closeToTrayEnabled = true;
let activeAppUrl = DAEMON_URL;
let healthMonitorTimer: NodeJS.Timeout | null = null;

function getWindowStatePath(): string {
  return path.join(app.getPath("userData"), "window-state.json");
}

function getAllowedOrigins(): string[] {
  const origins = new Set<string>();
  for (const candidate of [DAEMON_URL, activeAppUrl]) {
    try {
      origins.add(new URL(candidate).origin);
    } catch {
      // Ignore malformed env overrides.
    }
  }
  return Array.from(origins);
}

function isAllowedNavigationUrl(targetUrl: string): boolean {
  try {
    const parsed = new URL(targetUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      return false;
    }
    return getAllowedOrigins().includes(parsed.origin);
  } catch {
    return false;
  }
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function buildOfflinePageDataUrl(errorMessage: string): string {
  const html = `<!doctype html>
<html lang="zh-Hant">
<head>
  <meta charset="utf-8" />
  <title>tavcode</title>
  <style>
    html, body {
      margin: 0;
      height: 100%;
      background: #0b0c0f;
      color: #e6e8ee;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      display: grid;
      place-items: center;
    }
    .card {
      max-width: 440px;
      padding: 28px 32px;
      border-radius: 14px;
      background: #12141a;
      border: 1px solid #262a34;
    }
    h1 {
      margin: 0 0 10px;
      font-size: 16px;
      font-weight: 600;
    }
    p {
      margin: 0 0 18px;
      font-size: 13px;
      line-height: 1.5;
      color: #9ba3b4;
      word-break: break-word;
    }
    button {
      background: #f4f5f7;
      color: #0b0c0f;
      border: none;
      border-radius: 8px;
      padding: 8px 16px;
      font-size: 13px;
      font-weight: 600;
      cursor: pointer;
    }
    button:hover {
      background: #dde1e8;
    }
  </style>
</head>
<body>
  <div class="card">
    <h1>無法連上背景服務</h1>
    <p>${escapeHtml(errorMessage)}</p>
    <button onclick="location.href=${escapeHtml(JSON.stringify(DAEMON_URL))}">重試</button>
  </div>
</body>
</html>`;
  return `data:text/html;charset=utf-8,${encodeURIComponent(html)}`;
}

async function syncCloseToTraySetting(): Promise<boolean> {
  try {
    const res = await fetch(`${DAEMON_URL}/api/settings`, {
      method: "GET",
      signal: AbortSignal.timeout(1500),
      headers: { Accept: "application/json" },
    });
    if (!res.ok) {
      return closeToTrayEnabled;
    }
    const data = (await res.json()) as Partial<AppSettings>;
    if (typeof data.closeToTray === "boolean") {
      closeToTrayEnabled = data.closeToTray;
    }
  } catch {
    // Keep last known setting (default true).
  }
  return closeToTrayEnabled;
}

async function resolveTargetUrl(): Promise<string> {
  if (DEV_MODE && (await isHttpUrlReachable(VITE_DEV_URL, 600))) {
    return VITE_DEV_URL;
  }
  return DAEMON_URL;
}

function resolveAppIconPath(): string | undefined {
  const candidates = [
    path.join(process.resourcesPath, "build", "icon.ico"),
    path.join(process.resourcesPath, "build", "icon.png"),
    path.resolve(__dirname, "..", "build", "icon.ico"),
    path.resolve(__dirname, "..", "build", "icon.png"),
  ];
  return candidates.find((p) => fs.existsSync(p));
}

function createMainWindow(): BrowserWindow {
  const statePath = getWindowStatePath();
  const state = loadWindowState(statePath);
  const iconPath = resolveAppIconPath();

  const win = new BrowserWindow({
    x: state.x,
    y: state.y,
    width: state.width,
    height: state.height,
    minWidth: WINDOW_MIN_WIDTH,
    minHeight: WINDOW_MIN_HEIGHT,
    title: "tavcode",
    ...(iconPath ? { icon: iconPath } : {}),
    backgroundColor: "#f2f1f5",
    ...(process.platform === "win32"
      ? { titleBarStyle: "hidden" as const, titleBarOverlay: titleBarOverlay(false) }
      : {}),
    autoHideMenuBar: true,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, "preload.js"),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      spellcheck: false,
    },
  });

  attachWindowStateTracker(win, statePath);

  if (state.isMaximized) {
    win.maximize();
  }

  win.once("ready-to-show", () => {
    if (!win.isDestroyed()) {
      win.show();
      win.focus();
    }
  });

  win.webContents.setWindowOpenHandler(({ url }) => {
    if (url.startsWith("http://") || url.startsWith("https://")) {
      void shell.openExternal(url);
    }
    return { action: "deny" };
  });

  win.webContents.on("will-navigate", (event, url) => {
    if (isAllowedNavigationUrl(url)) {
      return;
    }
    event.preventDefault();
    if (url.startsWith("http://") || url.startsWith("https://")) {
      void shell.openExternal(url);
    }
  });

  win.on("close", () => {
    void syncCloseToTraySetting();
  });

  win.on("closed", () => {
    if (mainWindow === win) {
      mainWindow = null;
    }
  });

  mainWindow = win;
  return win;
}

async function loadAppIntoWindow(win: BrowserWindow): Promise<void> {
  if (win.isDestroyed()) {
    return;
  }

  const startResult = await ensureDaemonStarted({ preferDev: DEV_MODE });
  trayController?.setDaemonOnline(startResult.started || startResult.alreadyRunning);

  if (startResult.started || startResult.alreadyRunning) {
    await syncCloseToTraySetting();
    activeAppUrl = await resolveTargetUrl();
    if (!win.isDestroyed()) {
      try {
        await win.loadURL(activeAppUrl);
      } catch (err) {
        if (!win.isDestroyed()) {
          const message = err instanceof Error ? err.message : String(err);
          await win.loadURL(buildOfflinePageDataUrl(message));
        }
      }
    }
    return;
  }

  if (DEV_MODE && (await isHttpUrlReachable(VITE_DEV_URL, 600))) {
    activeAppUrl = VITE_DEV_URL;
    if (!win.isDestroyed()) {
      await win.loadURL(activeAppUrl);
    }
    return;
  }

  activeAppUrl = DAEMON_URL;
  if (!win.isDestroyed()) {
    const message =
      startResult.error ??
      `Unable to reach ${DAEMON_URL}/api/health. Ensure @tavcode/daemon is built and running.`;
    await win.loadURL(buildOfflinePageDataUrl(message));
  }
}

function showMainWindow(): void {
  if (mainWindow && !mainWindow.isDestroyed()) {
    if (mainWindow.isMinimized()) {
      mainWindow.restore();
    }
    mainWindow.show();
    mainWindow.focus();
    return;
  }

  const win = createMainWindow();
  void loadAppIntoWindow(win);
}

function stopHealthMonitor(): void {
  if (healthMonitorTimer) {
    clearInterval(healthMonitorTimer);
    healthMonitorTimer = null;
  }
}

function startHealthMonitor(): void {
  stopHealthMonitor();
  healthMonitorTimer = setInterval(() => {
    void (async () => {
      const online = await checkHealth(DAEMON_URL, 1200);
      trayController?.setDaemonOnline(online);
      if (online) {
        await syncCloseToTraySetting();
      }
    })();
  }, 15_000);
  healthMonitorTimer.unref?.();
}

function quitUiOnly(): void {
  isQuitting = true;
  stopHealthMonitor();
  trayController?.destroy();
  trayController = null;
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.close();
  }
  app.quit();
}

async function quitAndStopDaemon(): Promise<void> {
  if (isQuitting) {
    return;
  }
  isQuitting = true;
  stopHealthMonitor();
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.hide();
  }
  const result = await stopDaemon();
  if (!result.stopped) {
    isQuitting = false;
    startHealthMonitor();
    mainWindow?.show();
    dialog.showErrorBox("未能停止 tavcode", result.error ?? "請稍後重試");
    return;
  }
  trayController?.destroy();
  trayController = null;
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.close();
  }
  app.quit();
}

function configureAppMenu(): void {
  if (process.platform === "darwin") {
    Menu.setApplicationMenu(
      Menu.buildFromTemplate([
        { role: "appMenu" },
        { role: "editMenu" },
        { role: "windowMenu" },
      ]),
    );
    return;
  }
  Menu.setApplicationMenu(null);
}

const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  app.quit();
} else {
  app.on("second-instance", (_event, argv) => {
    if (argv.includes("--background")) {
      return;
    }
    showMainWindow();
  });

  if (process.platform === "win32") {
    app.setAppUserModelId("dev.tav.tavcode");
  }

  app.on("before-quit", () => {
    isQuitting = true;
    stopHealthMonitor();
    trayController?.destroy();
    trayController = null;
  });

  app.on("window-all-closed", () => {
    // Keep Electron alive in the system tray when closeToTray is enabled.
    if (isQuitting || !closeToTrayEnabled) {
      app.quit();
    }
  });

  app.on("activate", () => {
    showMainWindow();
  });

  void app.whenReady().then(async () => {
    configureDaemonPidFile(app.getPath("userData"));
    configureAppMenu();

    const updates = desktopUpdates();
    const quitWithUpdates = async () => {
      if (!(await updates.installOnExit())) await quitAndStopDaemon();
    };
    registerIpcHandlers({
      update: updates.action,
      notificationIcon: resolveAppIconPath(),
      getDaemonUrl: () => DAEMON_URL,
      getAllowedOrigins,
      getMainWindow: () => mainWindow,
      showMainWindow,
      onAutoStartChanged: () => trayController?.refreshMenu(),
      onQuitAll: quitWithUpdates,
    });

    trayController = createAppTray({
      daemonUrl: DAEMON_URL,
      onShowWindow: showMainWindow,
      onQuitUiOnly: quitUiOnly,
      onQuitAndStopDaemon: () => {
        void quitWithUpdates();
      },
    });

    startHealthMonitor();

    if (START_IN_BACKGROUND) {
      const startResult = await ensureDaemonStarted({ preferDev: DEV_MODE });
      trayController?.setDaemonOnline(startResult.started || startResult.alreadyRunning);
      if (startResult.started || startResult.alreadyRunning) {
        await syncCloseToTraySetting();
      }
      return;
    }

    const win = createMainWindow();
    await loadAppIntoWindow(win);
  });
}
