// Adds Lucide icons to assets/icons, in the version the others come from.
// Usage: node scripts/icons.mjs <icon-name> ...
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const LUCIDE = "0.475.0";
const out = join(dirname(fileURLToPath(import.meta.url)), "../../client-ui/assets/icons");
const names = process.argv.slice(2);
if (!names.length) throw new Error("Usage: node scripts/icons.mjs <icon-name> ...");

await Promise.all(names.map(async (name) => {
  const response = await fetch(`https://raw.githubusercontent.com/lucide-icons/lucide/${LUCIDE}/icons/${name}.svg`);
  if (!response.ok) throw new Error(`No Lucide icon ${name} (${response.status})`);
  const source = await response.text();
  const body = [...source.slice(source.indexOf(">") + 1).matchAll(/<(\w+ [^>]*?)\s*\/>/g)].map(([, shape]) => `<${shape}/>`).join("");
  writeFileSync(join(out, `${name}.svg`), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${body}</svg>\n`);
}));
