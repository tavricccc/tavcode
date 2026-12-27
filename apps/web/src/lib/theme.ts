import type { ThemeJsonV1 } from "@tavcode/shared";

export interface StoredTheme {
  id: string;
  theme: ThemeJsonV1;
  builtin?: boolean;
}

const STYLE_TAG_ID = "tavcode-theme-css";
const LOCAL_THEMES_KEY = "tavcode.localThemes.v1";

/** Exact camelCase -> CSS custom property mapping for T3 Theme JSON v1. */
const TOKEN_MAP: Record<string, string[]> = {
  canvas: ["--canvas", "--background"],
  chrome: ["--chrome"],
  toolbar: ["--toolbar"],
  sidebar: ["--sidebar"],
  sidebarForeground: ["--sidebar-foreground"],
  sidebarMutedForeground: ["--sidebar-muted-foreground"],
  sidebarControlSurface: ["--sidebar-control-surface"],
  sidebarRowHover: ["--sidebar-row-hover"],
  sidebarRowActive: ["--sidebar-row-active"],
  sidebarRowSelected: ["--sidebar-row-selected"],
  sidebarBorder: ["--sidebar-border"],
  surface: ["--surface", "--card"],
  surfaceRaised: ["--surface-raised"],
  surfaceOverlay: ["--surface-overlay", "--popover"],
  text: ["--text", "--foreground", "--card-foreground", "--popover-foreground"],
  textMuted: ["--text-muted", "--muted-foreground"],
  placeholder: ["--placeholder"],
  secondary: ["--secondary"],
  secondaryForeground: ["--secondary-foreground"],
  muted: ["--muted"],
  mutedForeground: ["--muted-foreground"],
  border: ["--border"],
  input: ["--input"],
  focus: ["--focus", "--ring"],
  accent: ["--accent", "--primary"],
  accentForeground: ["--accent-foreground", "--primary-foreground"],
  accentSurface: ["--accent-surface"],
  accentSurfaceForeground: ["--accent-surface-foreground"],
  messageSurface: ["--message-surface"],
  messageForeground: ["--message-foreground"],
  codeBackground: ["--code-background"],
  codeForeground: ["--code-foreground"],
  error: ["--error", "--destructive"],
  warning: ["--warning"],
  terminalBackground: ["--terminal-background"],
  terminalForeground: ["--terminal-foreground"],
  terminalCursor: ["--terminal-cursor"],
  terminalSelection: ["--terminal-selection"],
};

export const BUILTIN_DEFAULT_THEME: StoredTheme = {
  id: "default",
  builtin: true,
  theme: {
    version: 1,
    name: "tavcode Default",
    appearance: "light",
    canvas: "#FFFFFF",
    accent: "#6750A4",
    colors: {
      canvas: "#FFFFFF",
      chrome: "#EEECF2",
      toolbar: "#FFFFFF",
      sidebar: "#F1F1F5",
      sidebarForeground: "#393642",
      sidebarMutedForeground: "#615D6B",
      sidebarControlSurface: "#E9E7EE",
      sidebarRowHover: "#EAE8EF",
      sidebarRowActive: "#E3DCF2",
      sidebarRowSelected: "#E3DCF2",
      sidebarBorder: "#E2E8F0",
      surface: "#FFFFFF",
      surfaceRaised: "#FFFFFF",
      surfaceOverlay: "#F5F4F8",
      text: "#222126",
      textMuted: "#605C68",
      placeholder: "#615D6B",
      secondary: "#E9E7EE",
      secondaryForeground: "#393642",
      muted: "#F5F4F8",
      mutedForeground: "#605C68",
      border: "#E8E6EE",
      input: "#D4D1DB",
      focus: "#6750A4",
      accent: "#6750A4",
      accentForeground: "#FFFFFF",
      accentSurface: "#E3DCF2",
      accentSurfaceForeground: "#302440",
      messageSurface: "#EEECF2",
      messageForeground: "#222126",
      codeBackground: "#EDEBF1",
      codeForeground: "#36343C",
      error: "#DC2626",
      warning: "#D97706",
      terminalBackground: "#F7F9FC",
      terminalForeground: "#36343C",
      terminalCursor: "#6750A4",
      terminalSelection: "#C9DAF8",
    },
    variants: {
      dark: {
        canvas: "#19181E",
        chrome: "#19181E",
        toolbar: "#19181E",
        sidebar: "#141319",
        sidebarForeground: "#E4E4E7",
        sidebarMutedForeground: "#ADAAB8",
        sidebarControlSurface: "#15151A",
        sidebarRowHover: "#17171C",
        sidebarRowActive: "#3B3250",
        sidebarRowSelected: "#3B3250",
        sidebarBorder: "#1E1E24",
        surface: "#121216",
        surfaceRaised: "#17171C",
        surfaceOverlay: "#26242F",
        text: "#ECECEF",
        textMuted: "#ADAAB8",
        placeholder: "#6E6E78",
        secondary: "#1C1C23",
        secondaryForeground: "#E4E4E7",
        muted: "#222129",
        mutedForeground: "#ADAAB8",
        border: "#22222A",
        input: "#272730",
        focus: "#B49AEF",
        accent: "#B49AEF",
        accentForeground: "#211831",
        accentSurface: "#3C3256",
        accentSurfaceForeground: "#E9DFFF",
        messageSurface: "#282532",
        messageForeground: "#ECECEF",
        codeBackground: "#0A0A0D",
        codeForeground: "#D4D4DA",
        error: "#F87171",
        warning: "#FBBF24",
        terminalBackground: "#09090B",
        terminalForeground: "#D4D4DA",
        terminalCursor: "#B49AEF",
        terminalSelection: "#1F3357",
      },
    },
    css: "",
  },
};

export function resolveAppearance(mode: "light" | "dark" | "system"): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    return "dark";
  }
  return "light";
}

function buildTokenDeclarations(tokens: Record<string, string>): string {
  const lines: string[] = [];
  for (const [key, value] of Object.entries(tokens)) {
    if (!value || typeof value !== "string") continue;
    const cssVars = TOKEN_MAP[key];
    if (cssVars) {
      for (const cssVar of cssVars) {
        lines.push(`${cssVar}: ${value};`);
      }
    } else if (key.startsWith("--")) {
      lines.push(`${key}: ${value};`);
    } else {
      const kebab = key.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
      lines.push(`--${kebab}: ${value};`);
    }
  }
  return lines.join("\n");
}

/** Applies a ThemeJsonV1 and appearance mode onto documentElement and #tavcode-theme-css. */
export function applyTheme(theme: ThemeJsonV1, mode: "light" | "dark" | "system"): "light" | "dark" {
  const resolved = resolveAppearance(mode);
  const root = document.documentElement;
  root.classList.toggle("dark", resolved === "dark");
  root.dataset.theme = theme.name.toLowerCase().replace(/\s+/g, "-");
  root.style.colorScheme = resolved;
  window.tavcodeDesktop?.setDark(resolved==="dark");

  const lightTokens =
    theme.appearance === "dark" && theme.variants?.light
      ? { ...theme.colors, ...theme.variants.light }
      : { ...theme.colors };

  const darkTokens =
    theme.appearance === "dark"
      ? { ...theme.colors, ...(theme.variants?.dark ?? {}) }
      : { ...theme.colors, ...(theme.variants?.dark ?? {}) };

  // Themes may omit muted surfaces or provide only a partial dark variant.
  if(theme!==BUILTIN_DEFAULT_THEME.theme){
    for(const tokens of [lightTokens,darkTokens]){
      tokens.muted??=tokens.surfaceRaised??tokens.surface??tokens.canvas;
      tokens.secondary??=tokens.sidebarRowHover??tokens.muted;
      tokens.secondaryForeground??=tokens.text;
    }
  }
  const cssBlocks: string[] = [];
  cssBlocks.push(`:root {\n${buildTokenDeclarations(lightTokens)}\n}`);
  if (Object.keys(darkTokens).length > 0) {
    cssBlocks.push(`:root.dark {\n${buildTokenDeclarations(darkTokens)}\n}`);
  }
  if (theme.css) {
    cssBlocks.push(theme.css);
  }

  let styleEl = document.getElementById(STYLE_TAG_ID) as HTMLStyleElement | null;
  if (!styleEl) {
    styleEl = document.createElement("style");
    styleEl.id = STYLE_TAG_ID;
    document.head.appendChild(styleEl);
  }
  styleEl.textContent = cssBlocks.join("\n\n");

  const metaTheme = document.querySelector('meta[name="theme-color"]:not([media])') as HTMLMetaElement | null;
  const activeBg = (resolved === "dark" ? darkTokens.canvas : lightTokens.canvas) ?? "#FFFFFF";
  if (metaTheme) {
    metaTheme.content = activeBg;
  }

  return resolved;
}

export function slugifyThemeId(name: string): string {
  return (
    name
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "-")
      .replace(/^-+|-+$/g, "") || `theme-${Date.now()}`
  );
}

export function parseImportedTheme(filename: string, raw: string): { id: string; theme: ThemeJsonV1 } {
  const lower = filename.toLowerCase();
  if (lower.endsWith(".css")) {
    const baseName = filename.replace(/\.css$/i, "");
    const theme: ThemeJsonV1 = {
      ...BUILTIN_DEFAULT_THEME.theme,
      name: baseName,
      css: raw,
    };
    return { id: slugifyThemeId(baseName), theme };
  }

  const parsed = JSON.parse(raw) as Partial<ThemeJsonV1>;
  if (!parsed || typeof parsed !== "object" || typeof parsed.name !== "string") {
    throw new Error("無效的主題 JSON 格式：缺少 name 欄位");
  }
  if (!parsed.colors || typeof parsed.colors !== "object") {
    throw new Error("無效的主題 JSON 格式：缺少 colors 欄位");
  }
  const theme: ThemeJsonV1 = {
    version: 1,
    name: parsed.name,
    appearance: parsed.appearance === "dark" ? "dark" : "light",
    canvas: parsed.canvas,
    accent: parsed.accent,
    colors: parsed.colors,
    variants: parsed.variants,
    css: typeof parsed.css === "string" ? parsed.css : "",
  };
  return { id: slugifyThemeId(parsed.name), theme };
}

export function loadLocalThemes(): StoredTheme[] {
  try {
    const raw = localStorage.getItem(LOCAL_THEMES_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

export function saveLocalTheme(entry: StoredTheme): StoredTheme[] {
  const existing = loadLocalThemes().filter((item) => item.id !== entry.id);
  const next = [...existing, entry];
  try {
    localStorage.setItem(LOCAL_THEMES_KEY, JSON.stringify(next));
  } catch {
    // ignore storage quota errors
  }
  return next;
}

export function removeLocalTheme(id: string): StoredTheme[] {
  const next = loadLocalThemes().filter((item) => item.id !== id);
  try {
    localStorage.setItem(LOCAL_THEMES_KEY, JSON.stringify(next));
  } catch {
    // ignore
  }
  return next;
}

export function mergeThemeLists(remoteThemes: StoredTheme[], localThemes: StoredTheme[]): StoredTheme[] {
  const map = new Map<string, StoredTheme>();
  map.set(BUILTIN_DEFAULT_THEME.id, BUILTIN_DEFAULT_THEME);
  for (const t of remoteThemes) {
    if (t?.id && t?.theme) map.set(t.id, t);
  }
  for (const t of localThemes) {
    if (t?.id && t?.theme && !map.has(t.id)) map.set(t.id, t);
  }
  return Array.from(map.values());
}

/** Normalize daemon GET /api/themes response regardless of wrapper shape. */
export function normalizeDaemonThemes(data: unknown): StoredTheme[] {
  const list = Array.isArray(data)
    ? data
    : data && typeof data === "object" && Array.isArray((data as { themes?: unknown[] }).themes)
      ? (data as { themes: unknown[] }).themes
      : [];

  const result: StoredTheme[] = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    if (rec.theme && typeof rec.theme === "object" && typeof rec.id === "string") {
      result.push({
        id: rec.id,
        theme: rec.theme as ThemeJsonV1,
        builtin: Boolean(rec.builtin),
      });
    } else if (typeof rec.name === "string" && rec.colors && typeof rec.colors === "object") {
      const id = typeof rec.id === "string" ? rec.id : slugifyThemeId(rec.name);
      result.push({
        id,
        theme: rec as unknown as ThemeJsonV1,
      });
    }
  }
  return result;
}
