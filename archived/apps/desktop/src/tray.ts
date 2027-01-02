import fs from "node:fs";
import path from "node:path";
import { Menu, Tray, nativeImage, shell } from "electron";
import { getAutoStart, setAutoStart } from "./autoStart";

export interface TrayController {
  refreshMenu: () => void;
  setDaemonOnline: (online: boolean) => void;
  destroy: () => void;
}

export interface TrayOptions {
  daemonUrl: string;
  onShowWindow: () => void;
  onQuitUiOnly: () => void;
  onQuitAndStopDaemon: () => void;
}

function loadTrayImage(): Electron.NativeImage {
  const candidates = [
    path.join(process.resourcesPath, "build", "icon.ico"),
    path.join(process.resourcesPath, "build", "icon.png"),
    path.resolve(__dirname, "..", "build", "icon.ico"),
    path.resolve(__dirname, "..", "build", "icon.png"),
  ];
  for (const file of candidates) {
    if (!fs.existsSync(file)) continue;
    const img = nativeImage.createFromPath(file);
    if (!img.isEmpty()) {
      return process.platform === "win32" ? img : img.resize({ width: 18, height: 18 });
    }
  }
  return nativeImage.createEmpty();
}

let activeTray: Tray | null = null;

export function createAppTray(options: TrayOptions): TrayController {
  if (activeTray && !activeTray.isDestroyed()) {
    activeTray.destroy();
  }

  let daemonOnline = true;
  const trayImage = loadTrayImage();

  const tray = new Tray(trayImage);
  activeTray = tray;

  const updateTooltip = () => {
    if (tray.isDestroyed()) {
      return;
    }
    tray.setToolTip(
      daemonOnline ? "tavcode (背景服務執行中)" : "tavcode (背景服務離線)",
    );
  };

  const refreshMenu = () => {
    if (tray.isDestroyed()) {
      return;
    }
    const autoStartEnabled = getAutoStart();
    const menu = Menu.buildFromTemplate([
      {
        label: "顯示 tavcode",
        click: () => options.onShowWindow(),
      },
      {
        label: `在瀏覽器開啟 (${options.daemonUrl})`,
        click: () => {
          void shell.openExternal(options.daemonUrl);
        },
      },
      { type: "separator" },
      {
        label: "登入時自動啟動",
        type: "checkbox",
        checked: autoStartEnabled,
        click: (menuItem) => {
          setAutoStart(Boolean(menuItem.checked));
          refreshMenu();
        },
      },
      { type: "separator" },
      {
        label: "關閉介面，保留背景服務",
        click: () => options.onQuitUiOnly(),
      },
      {
        label: "結束並停止背景服務",
        click: () => options.onQuitAndStopDaemon(),
      },
    ]);
    tray.setContextMenu(menu);
  };

  tray.on("click", () => {
    options.onShowWindow();
  });
  tray.on("double-click", () => {
    options.onShowWindow();
  });

  updateTooltip();
  refreshMenu();

  return {
    refreshMenu,
    setDaemonOnline(online: boolean) {
      daemonOnline = online;
      if (!tray.isDestroyed()) {
        updateTooltip();
      }
    },
    destroy() {
      if (activeTray === tray && !tray.isDestroyed()) {
        tray.destroy();
      }
      if (activeTray === tray) {
        activeTray = null;
      }
    },
  };
}
