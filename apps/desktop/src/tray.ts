import zlib from "node:zlib";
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

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(buffer: Buffer): number {
  let c = 0xffffffff;
  for (let i = 0; i < buffer.length; i += 1) {
    c = CRC_TABLE[(c ^ buffer[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(type, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function encodeRgbaToPngDataUrl(width: number, height: number, rgba: Uint8Array): string {
  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y += 1) {
    raw[y * (stride + 1)] = 0;
    Buffer.from(rgba.buffer, rgba.byteOffset + y * stride, stride).copy(
      raw,
      y * (stride + 1) + 1,
    );
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const idat = zlib.deflateSync(raw, { level: 9 });
  const png = Buffer.concat([
    signature,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
  return `data:image/png;base64,${png.toString("base64")}`;
}

function blendPixel(
  buf: Uint8Array,
  size: number,
  x: number,
  y: number,
  r: number,
  g: number,
  b: number,
  a: number,
): void {
  if (x < 0 || y < 0 || x >= size || y >= size || a <= 0) {
    return;
  }
  const idx = (y * size + x) * 4;
  const srcA = Math.min(1, Math.max(0, a));
  const dstA = buf[idx + 3] / 255;
  const outA = srcA + dstA * (1 - srcA);
  if (outA <= 0) {
    return;
  }
  buf[idx] = Math.round((r * srcA + buf[idx] * dstA * (1 - srcA)) / outA);
  buf[idx + 1] = Math.round((g * srcA + buf[idx + 1] * dstA * (1 - srcA)) / outA);
  buf[idx + 2] = Math.round((b * srcA + buf[idx + 2] * dstA * (1 - srcA)) / outA);
  buf[idx + 3] = Math.round(outA * 255);
}

function signedDistToRoundedBox(
  px: number,
  py: number,
  cx: number,
  cy: number,
  halfW: number,
  halfH: number,
  radius: number,
): number {
  const dx = Math.abs(px - cx) - halfW + radius;
  const dy = Math.abs(py - cy) - halfH + radius;
  const outside = Math.hypot(Math.max(dx, 0), Math.max(dy, 0));
  const inside = Math.min(Math.max(dx, dy), 0);
  return outside + inside - radius;
}

function distToSegment(
  px: number,
  py: number,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
): number {
  const vx = x2 - x1;
  const vy = y2 - y1;
  const wx = px - x1;
  const wy = py - y1;
  const lenSq = vx * vx + vy * vy;
  const t = lenSq === 0 ? 0 : Math.max(0, Math.min(1, (wx * vx + wy * vy) / lenSq));
  return Math.hypot(px - (x1 + t * vx), py - (y1 + t * vy));
}

function createTrayIconDataUrl(online: boolean): string {
  const size = 32;
  const buf = new Uint8Array(size * size * 4);
  const cx = 15.5;
  const cy = 15.5;

  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const px = x + 0.5;
      const py = y + 0.5;

      // Obsidian rounded squircle body
      const d = signedDistToRoundedBox(px, py, cx, cy, 14.0, 14.0, 7.0);
      if (d <= 1.0) {
        const alpha = Math.max(0, Math.min(1, 0.7 - d));
        blendPixel(buf, size, x, y, 17, 18, 22, alpha);
      }
      // Subtle border ring
      if (d >= -1.6 && d <= 0.6) {
        const ringAlpha = 1 - Math.abs(d + 0.5) / 1.1;
        blendPixel(buf, size, x, y, 86, 92, 108, ringAlpha * 0.85);
      }

      // Crisp prompt chevron ">"
      const dTop = distToSegment(px, py, 9.5, 10.5, 16.5, 16.0);
      const dBot = distToSegment(px, py, 16.5, 16.0, 9.5, 21.5);
      const dChev = Math.min(dTop, dBot);
      if (dChev <= 2.2) {
        const a = Math.max(0, Math.min(1, 1.85 - dChev));
        blendPixel(buf, size, x, y, 244, 245, 247, a);
      }

      // Minimal cursor bar "_"
      const dBar = distToSegment(px, py, 18.2, 21.5, 23.0, 21.5);
      if (dBar <= 2.0) {
        const a = Math.max(0, Math.min(1, 1.65 - dBar));
        blendPixel(buf, size, x, y, 244, 245, 247, a);
      }

      // Status dot (emerald when daemon online, amber when offline/starting)
      const dDot = Math.hypot(px - 23.5, py - 9.0) - 3.0;
      if (dDot <= 1.0) {
        const a = Math.max(0, Math.min(1, 0.75 - dDot));
        if (online) {
          blendPixel(buf, size, x, y, 52, 211, 153, a);
        } else {
          blendPixel(buf, size, x, y, 245, 158, 11, a);
        }
      }
    }
  }

  return encodeRgbaToPngDataUrl(size, size, buf);
}

let activeTray: Tray | null = null;

export function createAppTray(options: TrayOptions): TrayController {
  if (activeTray && !activeTray.isDestroyed()) {
    activeTray.destroy();
  }

  let daemonOnline = true;
  const onlineImage = nativeImage.createFromDataURL(createTrayIconDataUrl(true));
  const offlineImage = nativeImage.createFromDataURL(createTrayIconDataUrl(false));

  const tray = new Tray(onlineImage);
  activeTray = tray;

  const updateTooltip = () => {
    if (tray.isDestroyed()) {
      return;
    }
    tray.setToolTip(
      daemonOnline ? "tavcode (daemon running)" : "tavcode (daemon offline)",
    );
  };

  const refreshMenu = () => {
    if (tray.isDestroyed()) {
      return;
    }
    const autoStartEnabled = getAutoStart();
    const menu = Menu.buildFromTemplate([
      {
        label: "Show tavcode",
        click: () => options.onShowWindow(),
      },
      {
        label: `Open in Browser (${options.daemonUrl})`,
        click: () => {
          void shell.openExternal(options.daemonUrl);
        },
      },
      { type: "separator" },
      {
        label: "Auto-start at Login",
        type: "checkbox",
        checked: autoStartEnabled,
        click: (menuItem) => {
          setAutoStart(Boolean(menuItem.checked));
          refreshMenu();
        },
      },
      { type: "separator" },
      {
        label: "Quit UI (Keep Daemon Running)",
        click: () => options.onQuitUiOnly(),
      },
      {
        label: "Quit & Stop Daemon",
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
        tray.setImage(online ? onlineImage : offlineImage);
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
