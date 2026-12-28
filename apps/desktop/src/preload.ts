import { contextBridge, ipcRenderer } from "electron";

export interface TavcodeDesktopApi {
  readonly isElectron: true;
  setDark(dark: boolean): Promise<void>;
  getDaemonUrl(): Promise<string>;
  openExternalEditor(dirPath: string, editor?: string): Promise<void>;
  openFile(file: string, cwd: string): Promise<void>;
  openFolder(dirPath: string, cwd?: string): Promise<void>;
  revealFile(file: string, cwd: string): Promise<void>;
  pickDirectory(): Promise<string | null>;
  launchLoginTerminal(
    command: string,
    args: string[],
    env: Record<string, string>,
  ): Promise<void>;
  update(action?: "check" | "install" | boolean): Promise<import("@tavcode/shared").UpdateState>;
  getAutoStart(): Promise<boolean>;
  setAutoStart(enabled: boolean): Promise<boolean>;
  showNotification(title: string, body: string): Promise<void>;
  quitAll(): Promise<void>;
}

// Keep preload self-contained (no relative runtime imports) so sandbox: true works cleanly.
const desktopApi: TavcodeDesktopApi = {
  isElectron: true,
  setDark: (dark) => ipcRenderer.invoke("tavcode:dark", dark),
  getDaemonUrl: () => ipcRenderer.invoke("tavcode:get-daemon-url"),
  openExternalEditor: (dirPath, editor) =>
    ipcRenderer.invoke("tavcode:open-external-editor", dirPath, editor),
  openFile: (file, cwd) => ipcRenderer.invoke("tavcode:open-file", file, cwd),
  openFolder: (dirPath, cwd) => ipcRenderer.invoke("tavcode:open-folder", dirPath, cwd),
  revealFile: (file, cwd) => ipcRenderer.invoke("tavcode:reveal-file", file, cwd),
  pickDirectory: () => ipcRenderer.invoke("tavcode:pick-directory"),
  launchLoginTerminal: (command, args, env) =>
    ipcRenderer.invoke("tavcode:launch-login-terminal", command, args, env),
  update: action => ipcRenderer.invoke("tavcode:update", action),
  getAutoStart: () => ipcRenderer.invoke("tavcode:get-auto-start"),
  setAutoStart: (enabled) => ipcRenderer.invoke("tavcode:set-auto-start", enabled),
  showNotification: (title, body) =>
    ipcRenderer.invoke("tavcode:show-notification", title, body),
  quitAll: () => ipcRenderer.invoke("tavcode:quit-all"),
};

contextBridge.exposeInMainWorld("tavcodeDesktop", desktopApi);
