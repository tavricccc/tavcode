#!/usr/bin/env node
/**
 * Local mock headless-Chromium CLI for testing html_preview.rs without launching
 * any unauthorized system browser. Reads the generated preview.html, validates
 * injected theme CSS & probe script, outputs realistic --dump-dom with
 * <meta id="tavcode-preview-meta">, and writes a valid 1x1 PNG for --screenshot.
 */
import fs from "node:fs";

const args = process.argv.slice(2);
if (args.includes("--no-sandbox")) {
  process.stderr.write("Forbidden flag --no-sandbox detected\n");
  process.exit(2);
}
const isDumpDom = args.includes("--dump-dom");
const shotArg = args.find((a) => a.startsWith("--screenshot="));
const fileUrl = args.find((a) => a.startsWith("file:///"));

if (!fileUrl) {
  process.exit(1);
}
const htmlPath = fileUrl.replace(/^file:\/\/\//, "");
const html = fs.readFileSync(htmlPath, "utf8");
if (!html.includes("Content-Security-Policy")) {
  process.stderr.write("Missing CSP meta tag\n");
  process.exit(3);
}

if (isDumpDom) {
  // Verify theme base CSS and probe script were injected
  const hasTheme = html.includes("data-tavcode-base");
  const hasProbe = html.includes("data-tavcode-probe");
  const heightMatch = html.match(/height:\s*(\d+)px/i);
  const measuredHeight = heightMatch ? Number(heightMatch[1]) + 16 : 200;
  const logs = [];
  for (const m of html.matchAll(/console\.(log|warn|error)\(\s*["']([^"']+)["']\s*\)/g)) {
    logs.push(`${m[1]}: ${m[2]}`);
  }
  const metaJson = JSON.stringify({
    height: hasTheme && hasProbe ? measuredHeight : 0,
    console: logs,
  }).replace(/"/g, "&quot;");
  process.stdout.write(`<html><head><meta id="tavcode-preview-meta" content="${metaJson}"></head><body>ok</body></html>\n`);
  process.exit(0);
}

if (shotArg) {
  const pngPath = shotArg.slice("--screenshot=".length);
  // Minimal valid 1x1 PNG
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
    "base64",
  );
  fs.writeFileSync(pngPath, png);
  process.exit(0);
}
