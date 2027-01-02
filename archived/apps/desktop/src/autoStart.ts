import path from "node:path";
import { app } from "electron";

function buildLoginArgs(): string[] {
  if (process.defaultApp && process.argv.length >= 2) {
    return [path.resolve(process.argv[1]), "--background"];
  }
  return ["--background"];
}

function isSupportedPlatform(): boolean {
  return process.platform === "win32" || process.platform === "darwin";
}

export function getAutoStart(): boolean {
  if (!isSupportedPlatform()) {
    return false;
  }
  try {
    const settings = app.getLoginItemSettings({
      path: process.execPath,
      args: buildLoginArgs(),
    });
    return Boolean(settings.openAtLogin);
  } catch {
    return false;
  }
}

export function setAutoStart(enabled: boolean): boolean {
  if (!isSupportedPlatform()) {
    return false;
  }
  try {
    app.setLoginItemSettings({
      openAtLogin: Boolean(enabled),
      path: process.execPath,
      args: buildLoginArgs(),
    });
    return getAutoStart();
  } catch {
    return false;
  }
}
