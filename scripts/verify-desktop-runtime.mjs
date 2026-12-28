import { extractFile, listPackage, statFile } from "@electron/asar";
import assert from "node:assert/strict";

const [installed, staged] = process.argv.slice(2);
function runtimeFiles(archive) {
  return listPackage(archive).map(name => name.slice(1))
    .filter(name => !name.endsWith(".ts") && !statFile(archive, name).files).sort();
}
const files = runtimeFiles(staged);
assert.deepEqual(runtimeFiles(installed), files, "Desktop runtime file list changed");
for (const name of files) {
  assert(extractFile(installed, name).equals(extractFile(staged, name)), "Desktop runtime changed: " + name);
}
