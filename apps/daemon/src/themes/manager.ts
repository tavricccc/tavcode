import fs from "node:fs";
import path from "node:path";
import type { ThemeJsonV1 } from "@tavcode/shared";

export interface ThemeRecord {
  id: string;
  source: "user" | "t3theme" | "imported";
  filePath: string;
  theme: ThemeJsonV1;
}

const DEFAULT_T3THEME_DIR = "C:\\Users\\tav\\projects\\t3theme\\themes";

export function isValidThemeJsonV1(value: unknown): value is ThemeJsonV1 {
  if (!value || typeof value !== "object") return false;
  const obj = value as Record<string, unknown>;
  if (obj.version !== 1) return false;
  if (typeof obj.name !== "string" || !obj.name.trim()) return false;
  if (obj.appearance !== "light" && obj.appearance !== "dark") return false;
  if (!obj.colors || typeof obj.colors !== "object") return false;
  return true;
}

function slugifyThemeId(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "") || "custom-theme";
}

export class ThemeManager {
  constructor(
    private readonly themesDir: string,
    private readonly extraDirs: string[] = [DEFAULT_T3THEME_DIR],
  ) {}

  list(): ThemeRecord[] {
    const byId = new Map<string, ThemeRecord>();

    // Auto-discover external dirs first (user themes override same id)
    for (const dir of this.extraDirs) {
      this.scanDir(dir, "t3theme", byId);
    }
    this.scanDir(this.themesDir, "user", byId);

    return Array.from(byId.values()).sort((a, b) => a.theme.name.localeCompare(b.theme.name));
  }

  get(id: string): ThemeRecord | null {
    return this.list().find((t) => t.id === id) ?? null;
  }

  importTheme(input: unknown, idOverride?: string): ThemeRecord {
    if (!isValidThemeJsonV1(input)) {
      throw new Error("Invalid Theme JSON v1: requires version=1, name, appearance ('light'|'dark'), and colors object");
    }
    const id = slugifyThemeId(idOverride || input.name);
    fs.mkdirSync(this.themesDir, { recursive: true });
    const filePath = path.join(this.themesDir, `${id}.json`);
    fs.writeFileSync(filePath, JSON.stringify(input, null, 2), "utf8");
    return {
      id,
      source: "imported",
      filePath,
      theme: input,
    };
  }

  private scanDir(dir: string, source: "user" | "t3theme", target: Map<string, ThemeRecord>): void {
    try {
      if (!dir || !fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) return;
      const files = fs.readdirSync(dir);
      for (const file of files) {
        if (!file.toLowerCase().endsWith(".json")) continue;
        const full = path.join(dir, file);
        try {
          const raw = fs.readFileSync(full, "utf8");
          const parsed = JSON.parse(raw) as unknown;
          if (!isValidThemeJsonV1(parsed)) continue;
          const id = path.basename(file, path.extname(file)).toLowerCase();
          target.set(id, { id, source, filePath: full, theme: parsed });
        } catch {
          // skip unreadable or invalid theme JSON
        }
      }
    } catch {
      // skip inaccessible directory
    }
  }
}
