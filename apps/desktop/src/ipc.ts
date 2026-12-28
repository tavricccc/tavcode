import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import {
  BrowserWindow,
  Notification,
  dialog,
  ipcMain,
  shell,
  type IpcMainInvokeEvent,
} from "electron";
import { getAutoStart, setAutoStart } from "./autoStart";
import { IPC_CHANNELS, titleBarOverlay } from "./constants";

export interface IpcHandlerContext {
  notificationIcon?: string;
  getDaemonUrl: () => string;
  getAllowedOrigins: () => string[];
  getMainWindow: () => BrowserWindow | null;
  showMainWindow: () => void;
  onAutoStartChanged: () => void;
  update: (action: unknown) => Promise<import("@tavcode/shared").UpdateState>;
  onQuitAll: () => Promise<void>;
}

function assertTrustedSender(
  event: IpcMainInvokeEvent,
  ctx: IpcHandlerContext,
): void {
  const frame = event.senderFrame;
  const win = ctx.getMainWindow();
  if (!frame || !win || win.isDestroyed() || event.sender !== win.webContents ||
      frame !== event.sender.mainFrame) throw new Error("Unauthorized IPC frame");
  try {
    const origin = new URL(frame.url).origin;
    if (origin !== "null" && ctx.getAllowedOrigins().includes(origin)) {
      return;
    }
  } catch {
    // Reject malformed URLs below.
  }
  throw new Error("Unauthorized IPC sender");
}

function assertNonEmptyString(value: unknown, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new Error(`Invalid ${field}: expected a non-empty string.`);
  }
  if (value.includes("\0")) {
    throw new Error(`Invalid ${field}: null byte is not allowed.`);
  }
  return value;
}

const BLOCKED_OPEN_EXTENSIONS = new Set([
  ".exe", ".msi", ".msp", ".bat", ".cmd", ".com", ".scr", ".pif",
  ".ps1", ".psm1", ".psd1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh",
  ".hta", ".cpl", ".msc", ".reg", ".inf", ".lnk", ".url",
  ".sh", ".bash", ".zsh", ".command", ".app", ".pkg", ".dmg", ".appimage",
]);

function assertSafeLocalPathInput(value: unknown, field: string): string {
  const text = assertNonEmptyString(value, field);
  if (/^(?:\\\\|\/\/)/.test(text.trim())) {
    throw new Error(`Invalid ${field}: UNC paths are not allowed.`);
  }
  return text;
}

function hasUnsafeShellChars(value: string): boolean {
  return /[\r\n"&|<>^%]/.test(value);
}

function quoteCmdArg(value: string): string {
  return `"${value.replace(/"/g, '""')}"`;
}

function findWindowsEditorExecutable(editor: string): string | null {
  const localAppData = process.env.LOCALAPPDATA ?? "";
  const programFiles = process.env.ProgramFiles ?? "C:\\Program Files";
  const key = editor.toLowerCase();

  const knownPaths: Record<string, string[]> = {
    "code-insiders": [
      path.join(localAppData, "Programs", "Microsoft VS Code Insiders", "Code - Insiders.exe"),
      path.join(programFiles, "Microsoft VS Code Insiders", "Code - Insiders.exe"),
    ],
    code: [
      path.join(localAppData, "Programs", "Microsoft VS Code", "Code.exe"),
      path.join(programFiles, "Microsoft VS Code", "Code.exe"),
    ],
    cursor: [
      path.join(localAppData, "Programs", "cursor", "Cursor.exe"),
      path.join(localAppData, "Programs", "Cursor", "Cursor.exe"),
    ],
    windsurf: [
      path.join(localAppData, "Programs", "Windsurf", "Windsurf.exe"),
    ],
    zed: [
      path.join(localAppData, "Programs", "Zed", "Zed.exe"),
    ],
    antigravity: [
      path.join(localAppData, "Programs", "Antigravity", "Antigravity.exe"),
    ],
  };

  for (const candidate of knownPaths[key] ?? []) {
    if (candidate && fs.existsSync(candidate)) {
      return candidate;
    }
  }
  return null;
}

function spawnDetachedQuiet(command: string, args: string[], verbatim = false): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      detached: true,
      stdio: "ignore",
      windowsHide: true,
      shell: false,
      windowsVerbatimArguments: verbatim,
    });
    child.once("error", (err) => reject(err));
    child.once("spawn", () => {
      child.unref();
      resolve();
    });
  });
}

async function openExternalEditor(dirPath: string, editor?: string): Promise<void> {
  const targetDir = path.resolve(assertNonEmptyString(dirPath, "dirPath"));
  const requested = (typeof editor === "string" && editor.trim() ? editor.trim() : "code-insiders");
  if (hasUnsafeShellChars(requested) || requested.includes("\0")) {
    throw new Error("Invalid editor command.");
  }

  if (process.platform === "win32") {
    const directExe = findWindowsEditorExecutable(requested);
    if (directExe) {
      await spawnDetachedQuiet(directExe, [targetDir]);
      return;
    }
    if (requested.toLowerCase().endsWith(".exe") && fs.existsSync(requested)) {
      await spawnDetachedQuiet(requested, [targetDir]);
      return;
    }

    // Fallback for CLI shims (.cmd) on PATH without using shell: true.
    if (hasUnsafeShellChars(targetDir)) {
      throw new Error("Directory path contains unsupported shell characters.");
    }
    const comspec = process.env.COMSPEC || "cmd.exe";
    await spawnDetachedQuiet(
      comspec,
      ["/d", "/s", "/c", `"${quoteCmdArg(requested)} ${quoteCmdArg(targetDir)}"`],
      true,
    );
    return;
  }

  if (process.platform === "darwin" && requested === "code-insiders") {
    try {
      await spawnDetachedQuiet("code-insiders", [targetDir]);
      return;
    } catch {
      await spawnDetachedQuiet("open", ["-a", "Visual Studio Code - Insiders", targetDir]);
      return;
    }
  }

  await spawnDetachedQuiet(requested, [targetDir]);
}

function psSingleQuote(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

function shSingleQuote(value: string): string {
  return `'${value.replace(/'/g, `'\\''`)}'`;
}

async function launchLoginTerminal(
  command: string,
  args: unknown,
  env: unknown,
): Promise<void> {
  const cmd = assertNonEmptyString(command, "command").trim();
  if (/[\r\n]/.test(cmd)) {
    throw new Error("Invalid command: newlines are not allowed.");
  }

  const safeArgs: string[] = Array.isArray(args)
    ? args.map((item, idx) => {
        if (typeof item !== "string" || item.includes("\0") || /[\r\n]/.test(item)) {
          throw new Error(`Invalid args[${idx}]: expected a single-line string.`);
        }
        return item;
      })
    : [];

  const safeEnv: Record<string, string> = {};
  if (env && typeof env === "object" && !Array.isArray(env)) {
    for (const [k, v] of Object.entries(env as Record<string, unknown>)) {
      if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
        throw new Error(`Invalid env key: ${k}`);
      }
      if (typeof v !== "string" || v.includes("\0")) {
        throw new Error(`Invalid env value for ${k}`);
      }
      safeEnv[k] = v;
    }
  }

  const nonce = crypto.randomBytes(6).toString("hex");

  if (process.platform === "win32") {
    const scriptPath = path.join(os.tmpdir(), `tavcode-login-${nonce}.ps1`);
    const lines: string[] = [
      "Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue",
      "$Host.UI.RawUI.WindowTitle = 'tavcode Login'",
    ];
    for (const [key, value] of Object.entries(safeEnv)) {
      lines.push(`$env:${key} = ${psSingleQuote(value)}`);
    }
    const callExpr = [cmd, ...safeArgs].map(psSingleQuote).join(" ");
    lines.push(
      `Write-Host 'Running login command:' -ForegroundColor Cyan`,
      `Write-Host ${psSingleQuote([cmd, ...safeArgs].join(" "))} -ForegroundColor DarkGray`,
      `Write-Host ''`,
      `& ${callExpr}`,
    );
    // UTF-8 BOM ensures Windows PowerShell 5.1 parses non-ASCII paths properly.
    fs.writeFileSync(scriptPath, `\uFEFF${lines.join("\r\n")}\r\n`, "utf8");

    const comspec = process.env.COMSPEC || "cmd.exe";
    const startLine = `start "tavcode Login" powershell.exe -NoExit -ExecutionPolicy Bypass -File ${quoteCmdArg(scriptPath)}`;
    await spawnDetachedQuiet(comspec, ["/d", "/s", "/c", `"${startLine}"`], true);
    return;
  }

  if (process.platform === "darwin") {
    const scriptPath = path.join(os.tmpdir(), `tavcode-login-${nonce}.command`);
    const lines: string[] = [
      "#!/bin/sh",
      'rm -f "$0"',
    ];
    for (const [key, value] of Object.entries(safeEnv)) {
      lines.push(`export ${key}=${shSingleQuote(value)}`);
    }
    lines.push(`exec ${[cmd, ...safeArgs].map(shSingleQuote).join(" ")}`);
    fs.writeFileSync(scriptPath, `${lines.join("\n")}\n`, { encoding: "utf8", mode: 0o700 });
    await spawnDetachedQuiet("open", ["-a", "Terminal", scriptPath]);
    return;
  }

  const scriptPath = path.join(os.tmpdir(), `tavcode-login-${nonce}.sh`);
  const lines: string[] = [
    "#!/bin/sh",
    'rm -f "$0"',
  ];
  for (const [key, value] of Object.entries(safeEnv)) {
    lines.push(`export ${key}=${shSingleQuote(value)}`);
  }
  lines.push(`${[cmd, ...safeArgs].map(shSingleQuote).join(" ")}`);
  lines.push('echo ""');
  lines.push('read -r -p "Press Enter to close..." _');
  fs.writeFileSync(scriptPath, `${lines.join("\n")}\n`, { encoding: "utf8", mode: 0o700 });

  const candidates: Array<[string, string[]]> = [
    ["x-terminal-emulator", ["-e", scriptPath]],
    ["gnome-terminal", ["--", scriptPath]],
    ["konsole", ["-e", scriptPath]],
    ["xterm", ["-e", scriptPath]],
  ];
  let lastError: unknown;
  for (const [term, termArgs] of candidates) {
    try {
      await spawnDetachedQuiet(term, termArgs);
      return;
    } catch (err) {
      lastError = err;
    }
  }
  throw lastError instanceof Error
    ? lastError
    : new Error("No supported terminal emulator found.");
}

export function registerIpcHandlers(ctx: IpcHandlerContext): void {
  const handle = <T>(
    channel: string,
    fn: (event: IpcMainInvokeEvent, ...args: unknown[]) => T | Promise<T>,
  ) => {
    ipcMain.removeHandler(channel);
    ipcMain.handle(channel, (event, ...args) => {
      assertTrustedSender(event, ctx);
      return fn(event, ...args);
    });
  };

  handle(IPC_CHANNELS.setDark, (_event, dark) => {
    if (process.platform !== "win32") return;
    ctx.getMainWindow()?.setTitleBarOverlay(titleBarOverlay(Boolean(dark)));
  });
  handle(IPC_CHANNELS.getDaemonUrl, () => ctx.getDaemonUrl());

  handle(IPC_CHANNELS.openExternalEditor, (_event, dirPath, editor) =>
    openExternalEditor(
      dirPath as string,
      typeof editor === "string" ? editor : undefined,
    ),
  );

  handle(IPC_CHANNELS.openFile, async (_event, file, cwd) => {
    const safeFile = assertSafeLocalPathInput(file, "file");
    const safeCwd = assertSafeLocalPathInput(cwd, "cwd");
    const resolved = path.resolve(safeCwd, safeFile);
    const stat = await fs.promises.stat(resolved);
    if (!stat.isFile()) {
      throw new Error("此路徑不是檔案，無法以系統程式開啟。");
    }
    const ext = path.extname(resolved).toLowerCase();
    if (BLOCKED_OPEN_EXTENSIONS.has(ext)) {
      throw new Error("基於安全考量，不支援直接執行此類型檔案，請改用「在檔案總管中顯示」。");
    }
    const errorMessage = await shell.openPath(resolved);
    if (errorMessage) {
      throw new Error(errorMessage);
    }
  });

  handle(IPC_CHANNELS.revealFile, async (_event, file, cwd) => {
    const resolved = path.resolve(
      assertSafeLocalPathInput(cwd, "cwd"),
      assertSafeLocalPathInput(file, "file"),
    );
    await fs.promises.access(resolved);
    shell.showItemInFolder(resolved);
  });

  handle(IPC_CHANNELS.openFolder, async (_event, dirPath, cwd) => {
    const safeDir = assertSafeLocalPathInput(dirPath, "dirPath");
    const resolved = typeof cwd === "string" && cwd.trim()
      ? path.resolve(assertSafeLocalPathInput(cwd, "cwd"), safeDir)
      : path.resolve(safeDir);
    const stat = await fs.promises.stat(resolved);
    if (!stat.isDirectory()) {
      throw new Error("此路徑不是資料夾。");
    }
    const errorMessage = await shell.openPath(resolved);
    if (errorMessage) {
      throw new Error(errorMessage);
    }
  });

  handle(IPC_CHANNELS.pickDirectory, async () => {
    const win = ctx.getMainWindow();
    const options: Electron.OpenDialogOptions = {
      properties: ["openDirectory", "createDirectory"],
    };
    const result = win
      ? await dialog.showOpenDialog(win, options)
      : await dialog.showOpenDialog(options);
    if (result.canceled || result.filePaths.length === 0) {
      return null;
    }
    return result.filePaths[0];
  });

  handle(IPC_CHANNELS.launchLoginTerminal, (_event, command, args, env) =>
    launchLoginTerminal(command as string, args, env),
  );

  handle(IPC_CHANNELS.getAutoStart, () => getAutoStart());

  handle(IPC_CHANNELS.setAutoStart, (_event, enabled) => {
    const next = setAutoStart(Boolean(enabled));
    ctx.onAutoStartChanged();
    return next;
  });

  handle(IPC_CHANNELS.showNotification, (_event, title, body) => {
    if (!Notification.isSupported()) {
      return;
    }
    const characters = Array.from(typeof title === "string" ? title.replace(/\s+/g, " ").trim() : "");
    const safeTitle = characters.length > 22 ? characters.slice(0, 21).join("") + "…" : characters.join("") || "tavcode";
    const safeBody = typeof body === "string" ? body : "";
    const notification = new Notification({
      ...(process.platform === "win32" ? {} : { icon: ctx.notificationIcon }),
      title: safeTitle,
      body: safeBody,
    });
    notification.on("click", () => {
      ctx.showMainWindow();
    });
    notification.show();
  });

  handle("tavcode:update", (_event, action) => ctx.update(action));

  handle(IPC_CHANNELS.quitAll, async () => {
    await ctx.onQuitAll();
  });
}
