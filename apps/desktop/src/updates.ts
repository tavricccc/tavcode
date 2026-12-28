import fs from "node:fs";
import path from "node:path";
import { app, Notification } from "electron";
import { autoUpdater } from "electron-updater";
import { DAEMON_URL } from "./constants";
import { getHealth, waitUntilStopped } from "./daemonManager";

import type { UpdateState } from "@tavcode/shared";

export function desktopUpdates(platform = process.platform) {
  const enabled = app.isPackaged && platform === "win32";
  const pref = path.join(app.getPath("userData"), "manual-updates");
  const state: UpdateState = {
    version: app.getVersion(), automatic: !fs.existsSync(pref),
    stage: enabled ? "idle" : "disabled",
  };
  function failed(error: unknown) {
    console.error("Desktop update failed", error);
    state.stage = "error";
    state.message = (error as NodeJS.ErrnoException)?.code === "ERR_UPDATER_CHANNEL_FILE_NOT_FOUND"
      ? "發布頁尚未提供更新清單" : "更新失敗，請確認網路後重試";
  }
  async function check() {
    if (!enabled || !["idle","current","error"].includes(state.stage)) return;
    state.stage = "checking";
    state.message = undefined;
    state.percent = 0;
    try {
      const result = await autoUpdater.checkForUpdates();
      if (!result) throw Error("Updater unavailable");
      await result.downloadPromise;
    } catch (err) { failed(err); }
  }
  if (enabled) {
    autoUpdater.autoDownload = true;
    autoUpdater.autoInstallOnAppQuit = false;
    autoUpdater.on("error", failed);
    autoUpdater.on("update-not-available", () => { state.stage = "current"; });
    autoUpdater.on("update-available", info => { state.stage = "downloading"; state.next = info.version; });
    autoUpdater.on("download-progress", info => { state.percent = Math.round(info.percent); });
    autoUpdater.on("update-downloaded", info => {
      state.stage = "ready";
      state.next = info.version;
      if (Notification.isSupported()) new Notification({
        title: "tavcode " + info.version + " 已下載",
        body: "可在設定中重新啟動並安裝更新",
      }).show();
    });
    const scheduled = () => { if (state.automatic) void check(); };
    setTimeout(scheduled, 15000).unref();
    setInterval(scheduled, 6 * 3600000).unref();
  }

  async function install(restart: boolean) {
    if (state.stage !== "ready") return false;
    state.stage = "installing";
    state.message = undefined;
    try {
      // Only the local bundled daemon may be stopped for a desktop update.
      if (!/^http:\/\/(127\.0\.0\.1|localhost):\d+$/.test(DAEMON_URL)) throw Error("請在本機服務更新");
      const health = await getHealth();
      if (!health?.supportsIdleShutdown) throw Error("請先重新啟動本機背景服務，再安裝更新");
      const res = await fetch(DAEMON_URL + "/api/shutdown?forUpdate=1", {
        method: "POST", redirect: "error", signal: AbortSignal.timeout(5000),
      });
      if (res.status === 409) throw Error("仍有工作進行中，請等完成後再安裝");
      if (!res.ok || !(await res.json() as {ok?: boolean}).ok || !(await waitUntilStopped(15000))) {
        throw Error("背景服務尚未停止，請稍後重試");
      }
      autoUpdater.quitAndInstall(true, restart);
      return true;
    } catch (err) {
      state.stage = "ready";
      state.message = err instanceof Error ? err.message : "無法安裝更新";
      return false;
    }
  }
  return {
    async action(action: unknown) {
      if (action === "check") void check();
      if (action === "install") await install(true);
      if (enabled && typeof action === "boolean") {
        if (action) fs.rmSync(pref, { force: true });
        else fs.writeFileSync(pref, "");
        state.automatic = action;
        if (action) void check();
      }
      return state;
    },
    async installOnExit() {
      if (state.stage === "installing") return true;
      if (!state.automatic || state.stage !== "ready") return false;
      if (!await install(false) && Notification.isSupported()) {
        new Notification({ title: "tavcode 已暫緩結束與更新", body: state.message ?? "請稍後重試" }).show();
      }
      return true;
    },
  };
}
