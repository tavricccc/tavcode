import { extractFile, listPackage, statFile } from "@electron/asar";
import assert from "node:assert/strict";

const [installed, staged] = process.argv.slice(2);
const SHARED = /^node_modules[\\/]@tavcode[\\/]shared[\\/]/;
function runtimeFiles(archive) {
  const files = listPackage(archive).map(name => name.slice(1))
    .filter(name => !name.endsWith(".ts") && !statFile(archive, name).files).sort();
  // The daemon and web bundles inline this package. Its copy here only matters if the
  // desktop code loads it, which type-only imports do not.
  const loaded = files.some(name => /^dist[\\/].*\.js$/.test(name) &&
    /(?:from|import|require)\s*\(?\s*["']@tavcode\/shared/.test(extractFile(archive, name).toString("utf8")));
  return loaded ? files : files.filter(name => !SHARED.test(name));
}
const IGNORED_PKG_FIELDS = new Set(["license", "description", "readme", "repository", "homepage", "keywords"]);
function normalizePackageJson(buf) {
  const parsed = JSON.parse(buf.toString("utf8"));
  for (const key of IGNORED_PKG_FIELDS) delete parsed[key];
  return JSON.stringify(parsed);
}

const files = runtimeFiles(staged);
assert.deepEqual(runtimeFiles(installed), files, "Desktop runtime file list changed");
for (const name of files) {
  const a = extractFile(installed, name);
  const b = extractFile(staged, name);
  if (a.equals(b)) continue;
  if (name.endsWith("package.json") && normalizePackageJson(a) === normalizePackageJson(b)) continue;
  assert.fail("Desktop runtime changed: " + name);
}
