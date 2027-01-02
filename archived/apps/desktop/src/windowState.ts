import fs from "node:fs";
import path from "node:path";
import { BrowserWindow, screen } from "electron";
import {
  WINDOW_DEFAULT_HEIGHT,
  WINDOW_DEFAULT_WIDTH,
  WINDOW_MIN_HEIGHT,
  WINDOW_MIN_WIDTH,
} from "./constants";

export interface WindowState {
  x?: number;
  y?: number;
  width: number;
  height: number;
  isMaximized: boolean;
}

const DEFAULT_STATE: WindowState = {
  width: WINDOW_DEFAULT_WIDTH,
  height: WINDOW_DEFAULT_HEIGHT,
  isMaximized: false,
};

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function isVisibleOnAnyDisplay(state: WindowState): boolean {
  if (!isFiniteNumber(state.x) || !isFiniteNumber(state.y)) {
    return true;
  }
  const displays = screen.getAllDisplays();
  if (displays.length === 0) {
    return true;
  }
  const minOverlap = 80;
  return displays.some((display) => {
    const area = display.workArea;
    const overlapX =
      Math.min(state.x! + state.width, area.x + area.width) -
      Math.max(state.x!, area.x);
    const overlapY =
      Math.min(state.y! + state.height, area.y + area.height) -
      Math.max(state.y!, area.y);
    return overlapX >= minOverlap && overlapY >= minOverlap;
  });
}

export function loadWindowState(statePath: string): WindowState {
  try {
    if (!fs.existsSync(statePath)) {
      return { ...DEFAULT_STATE };
    }
    const raw = JSON.parse(fs.readFileSync(statePath, "utf8")) as Record<string, unknown>;
    const width = isFiniteNumber(raw.width)
      ? Math.max(WINDOW_MIN_WIDTH, Math.round(raw.width))
      : WINDOW_DEFAULT_WIDTH;
    const height = isFiniteNumber(raw.height)
      ? Math.max(WINDOW_MIN_HEIGHT, Math.round(raw.height))
      : WINDOW_DEFAULT_HEIGHT;
    const state: WindowState = {
      width,
      height,
      isMaximized: Boolean(raw.isMaximized),
      x: isFiniteNumber(raw.x) ? Math.round(raw.x) : undefined,
      y: isFiniteNumber(raw.y) ? Math.round(raw.y) : undefined,
    };
    if (!isVisibleOnAnyDisplay(state)) {
      state.x = undefined;
      state.y = undefined;
    }
    return state;
  } catch {
    return { ...DEFAULT_STATE };
  }
}

export function saveWindowState(statePath: string, win: BrowserWindow): void {
  if (win.isDestroyed()) {
    return;
  }
  try {
    const isMaximized = win.isMaximized();
    const bounds = isMaximized ? win.getNormalBounds() : win.getBounds();
    const payload: WindowState = {
      x: bounds.x,
      y: bounds.y,
      width: Math.max(WINDOW_MIN_WIDTH, bounds.width),
      height: Math.max(WINDOW_MIN_HEIGHT, bounds.height),
      isMaximized,
    };
    fs.mkdirSync(path.dirname(statePath), { recursive: true });
    fs.writeFileSync(statePath, JSON.stringify(payload, null, 2), "utf8");
  } catch {
    // Non-fatal: window bounds persistence should never block closing.
  }
}

export function attachWindowStateTracker(
  win: BrowserWindow,
  statePath: string,
): void {
  let saveTimer: NodeJS.Timeout | null = null;
  const scheduleSave = () => {
    if (saveTimer) {
      clearTimeout(saveTimer);
    }
    saveTimer = setTimeout(() => {
      saveTimer = null;
      saveWindowState(statePath, win);
    }, 250);
  };

  win.on("resize", scheduleSave);
  win.on("move", scheduleSave);
  win.on("maximize", scheduleSave);
  win.on("unmaximize", scheduleSave);
  win.on("close", () => {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    saveWindowState(statePath, win);
  });
}
