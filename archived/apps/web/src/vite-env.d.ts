/// <reference types="vite/client" />

interface Window {
  tavcodeDesktop?: {
    pickDirectory(): Promise<string | null>;
    openFile(file: string, cwd: string): Promise<void>;
    openFolder(dir: string, cwd?: string): Promise<void>;
    revealFile(file: string, cwd: string): Promise<void>;
    openExternalEditor(dir: string, editor?: string): Promise<void>;
    setAutoStart(enabled: boolean): Promise<boolean>;
    update(action?: "check" | "install" | boolean): Promise<import("@tavcode/shared").UpdateState>;
    getAutoStart(): Promise<boolean>;
    setDark(dark: boolean): void;
    showNotification(title: string, body: string): Promise<void>;
  };
}
