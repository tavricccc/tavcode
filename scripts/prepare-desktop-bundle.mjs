import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { build as esbuild } from "esbuild";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const desktopDir = path.join(rootDir, "apps", "desktop");
const bundleDaemonDir = path.join(desktopDir, "bundle", "daemon");

async function main() {
  fs.mkdirSync(bundleDaemonDir, { recursive: true });

  fs.copyFileSync(path.join(rootDir, "apps/daemon/src/bashScript.cjs"), path.join(bundleDaemonDir, "bashScript.cjs"));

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
  console.log(`[package-win] bundled daemon/index.cjs (${sizeKb} KB)`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
