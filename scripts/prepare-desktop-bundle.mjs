import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { build as esbuild } from "esbuild";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const desktopDir = path.join(rootDir, "apps", "desktop");
const bundleDaemonDir = path.join(desktopDir, "bundle", "daemon");
const buildResDir = path.join(desktopDir, "build");

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function generateIconPng(size = 256) {
  const raw = Buffer.alloc((size * 4 + 1) * size);
  const r = size * 0.24;
  for (let y = 0; y < size; y += 1) {
    const rowStart = y * (size * 4 + 1);
    raw[rowStart] = 0;
    for (let x = 0; x < size; x += 1) {
      const idx = rowStart + 1 + x * 4;
      // Rounded square mask
      const dx = Math.max(r - x, 0, x - (size - 1 - r));
      const dy = Math.max(r - y, 0, y - (size - 1 - r));
      const dist = Math.hypot(dx, dy);
      if (dist > r) {
        raw[idx] = 0;
        raw[idx + 1] = 0;
        raw[idx + 2] = 0;
        raw[idx + 3] = 0;
        continue;
      }
      const t = (x + y) / (size * 2);
      // Indigo-violet gradient matching tavcode theme
      let cr = Math.round(99 + (124 - 99) * t);
      let cg = Math.round(102 + (58 - 102) * t);
      let cb = Math.round(241 + (237 - 241) * t);

      // Crisp white "T" monogram in center
      const nx = x / size;
      const ny = y / size;
      const inTopBar = ny >= 0.27 && ny <= 0.38 && nx >= 0.24 && nx <= 0.76;
      const inStem = ny >= 0.38 && ny <= 0.76 && nx >= 0.44 && nx <= 0.56;
      if (inTopBar || inStem) {
        cr = 255;
        cg = 255;
        cb = 255;
      }
      raw[idx] = cr;
      raw[idx + 1] = cg;
      raw[idx + 2] = cb;
      raw[idx + 3] = 255;
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function pngToIco(pngBuf) {
  // Single 256x256 PNG entry inside ICO container (supported by Vista+ / Windows 10/11 & NSIS)
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // ICO
  header.writeUInt16LE(1, 4); // 1 image

  const entry = Buffer.alloc(16);
  entry[0] = 0; // 256px
  entry[1] = 0; // 256px
  entry[2] = 0;
  entry[3] = 0;
  entry.writeUInt16LE(1, 4);
  entry.writeUInt16LE(32, 6);
  entry.writeUInt32LE(pngBuf.length, 8);
  entry.writeUInt32LE(22, 12); // offset

  return Buffer.concat([header, entry, pngBuf]);
}

async function main() {
  fs.mkdirSync(bundleDaemonDir, { recursive: true });
  fs.mkdirSync(buildResDir, { recursive: true });

  const png = generateIconPng(256);
  fs.writeFileSync(path.join(buildResDir, "icon.png"), png);
  fs.writeFileSync(path.join(buildResDir, "icon.ico"), pngToIco(png));

  await esbuild({
    entryPoints: [path.join(rootDir, "apps", "daemon", "src", "index.ts")],
    outfile: path.join(bundleDaemonDir, "index.cjs"),
    bundle: true,
    platform: "node",
    target: "node22",
    format: "cjs",
    minify: true,
    sourcemap: false,
    external: ["node:*", "sqlite"],
  });

  const sizeKb = Math.round(fs.statSync(path.join(bundleDaemonDir, "index.cjs")).size / 1024);
  console.log(`[package-win] bundled daemon/index.cjs (${sizeKb} KB) and generated icon.ico`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
