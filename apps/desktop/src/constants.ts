import path from "node:path";

/** Matches DEFAULT_DAEMON_PORT in @tavcode/shared. */
export const DEFAULT_DAEMON_PORT = 4380;

const parsedPort = Number.parseInt(process.env.TAVCODE_DAEMON_PORT ?? "", 10);
export const DAEMON_PORT =
  Number.isInteger(parsedPort) && parsedPort > 0 && parsedPort <= 65535
    ? parsedPort
    : DEFAULT_DAEMON_PORT;

export const DAEMON_HOST = "127.0.0.1";
export const DAEMON_URL = (
  process.env.TAVCODE_DAEMON_URL?.trim() || `http://${DAEMON_HOST}:${DAEMON_PORT}`
).replace(/\/+$/, "");

export const VITE_DEV_URL = (
  process.env.TAVCODE_VITE_URL?.trim() || "http://127.0.0.1:5173"
).replace(/\/+$/, "");

export const REPO_ROOT = path.resolve(__dirname, "../../..");
export const DAEMON_APP_DIR = path.join(REPO_ROOT, "apps", "daemon");

export const WINDOW_MIN_WIDTH = 980;
export const WINDOW_MIN_HEIGHT = 640;
export const WINDOW_DEFAULT_WIDTH = 1280;
export const WINDOW_DEFAULT_HEIGHT = 820;

export const IPC_CHANNELS = {
  getDaemonUrl: "tavcode:get-daemon-url",
  openExternalEditor: "tavcode:open-external-editor",
  openFile: "tavcode:open-file",
  openFolder: "tavcode:open-folder",
  revealFile: "tavcode:reveal-file",
  pickDirectory: "tavcode:pick-directory",
  launchLoginTerminal: "tavcode:launch-login-terminal",
  getAutoStart: "tavcode:get-auto-start",
  setAutoStart: "tavcode:set-auto-start",
  showNotification: "tavcode:show-notification",
  quitAll: "tavcode:quit-all",
  setDark: "tavcode:dark",
} as const;

/** Native window buttons drawn over the app's own 40px header row. */
export const titleBarOverlay = (dark: boolean) => ({
  color: "#00000000",
  symbolColor: dark ? "#eeeaf5" : "#433f50",
  height: 40,
});
