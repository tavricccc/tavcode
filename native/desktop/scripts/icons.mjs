// Writes assets/icons/<name>.svg for every lucide icon the web app imports, so both apps draw the same shapes.
// Usage: node scripts/icons.mjs [extra-icon ...]
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const out = join(root, "native/client-ui/assets/icons");
const icons = join(dirname(createRequire(join(root, "apps/web/package.json")).resolve("lucide-react/package.json")), "dist/esm/icons");
const names = new Set(process.argv.slice(2));
const walk = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]));
const index = readFileSync(join(icons, "../lucide-react.js"), "utf8");

for (const file of walk(join(root, "apps/web/src")).filter((f) => f.endsWith(".tsx"))) {
  for (const [, list] of readFileSync(file, "utf8").matchAll(/import\s*\{([^}]*)\}\s*from\s*"lucide-react"/g)) {
    for (const item of list.split(",")) {
      const name = item.trim().split(/\s+as\s+/)[0];
      if (!name || name.startsWith("type ")) continue;
      const source = index.match(new RegExp(`\\bdefault as ${name}\\b[^}]*\\} from './icons/([\\w-]+)\\.js'`));
      if (source) names.add(source[1]);
      else if (name !== "LucideIcon") throw new Error(`No lucide source for ${name}`);
    }
  }
}
for (const name of names) {
  const { __iconNode } = await import(pathToFileURL(join(icons, `${name}.js`)));
  const body = __iconNode
    .map(([tag, attrs]) => `<${tag} ${Object.entries(attrs).filter(([k]) => k !== "key").map(([k, v]) => `${k}="${v}"`).join(" ")}/>`)
    .join("");
  writeFileSync(join(out, `${name}.svg`), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">${body}</svg>\n`);
}
console.log([...names].sort().join(" "));
