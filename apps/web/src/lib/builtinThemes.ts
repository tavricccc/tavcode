import type { ThemeJsonV1 } from "@tavcode/shared";
import type { StoredTheme, ThemePalette } from "./theme";
import { withHue } from "./color.ts";

const EXPRESSIVE: ThemeJsonV1 = {
  version: 1,
  name: "Material Design 3 Expressive",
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
};

/** Same lightness and strength as the original violet, so contrast carries over to every hue. */
function expressivePalette(id: string, name: string, hue: number): ThemePalette {
  const recolor = (tokens: Record<string, string>) =>
    Object.fromEntries(
      Object.entries(tokens).map(([key, value]) => [
        key,
        key === "error" || key === "warning" ? value : withHue(value, hue),
      ]),
    );
  const colors = recolor(EXPRESSIVE.colors);
  return {
    id: `default/${id}`,
    name,
    theme: {
      ...EXPRESSIVE,
      accent: colors.accent,
      colors,
      variants: { dark: recolor(EXPRESSIVE.variants!.dark!) },
    },
  };
}

export const BUILTIN_DEFAULT_THEME: StoredTheme = {
  id: "default",
  builtin: true,
  theme: EXPRESSIVE,
  palettes: [
    { id: "default", name: "紫", theme: EXPRESSIVE },
    expressivePalette("blue", "藍", 255),
    expressivePalette("green", "綠", 150),
    expressivePalette("orange", "橙", 55),
    expressivePalette("rose", "玫瑰", 5),
  ],
};

interface Scheme {
  canvas: string;
  sidebar: string;
  /** Cards, message bubbles and the composer. */
  panel: string;
  hover: string;
  line: string;
  input: string;
  text: string;
  textMuted: string;
  accent: string;
  onAccent: string;
  accentSurface: string;
  onAccentSurface: string;
  error: string;
  warning: string;
}

function schemeTokens(s: Scheme): Record<string, string> {
  return {
    canvas: s.canvas,
    chrome: s.canvas,
    toolbar: s.canvas,
    sidebar: s.sidebar,
    sidebarForeground: s.text,
    sidebarMutedForeground: s.textMuted,
    sidebarControlSurface: s.panel,
    sidebarRowHover: s.hover,
    sidebarRowActive: s.accentSurface,
    sidebarRowSelected: s.accentSurface,
    sidebarBorder: s.line,
    surface: s.canvas,
    surfaceRaised: s.canvas,
    surfaceOverlay: s.panel,
    text: s.text,
    textMuted: s.textMuted,
    placeholder: s.textMuted,
    secondary: s.hover,
    secondaryForeground: s.text,
    muted: s.panel,
    mutedForeground: s.textMuted,
    border: s.line,
    input: s.input,
    focus: s.accent,
    accent: s.accent,
    accentForeground: s.onAccent,
    accentSurface: s.accentSurface,
    accentSurfaceForeground: s.onAccentSurface,
    messageSurface: s.panel,
    messageForeground: s.text,
    codeBackground: s.panel,
    codeForeground: s.text,
    error: s.error,
    warning: s.warning,
    terminalBackground: s.sidebar,
    terminalForeground: s.text,
    terminalCursor: s.accent,
    terminalSelection: s.accentSurface,
  };
}

/** Replaces the expressive shapes (mascot, scalloped send button, morphing loader) with plain ones. */
const PLAIN_SHAPES = `
:root [data-chat-composer-form]::before,
:root [data-chat-composer-form]::after { display: none; }
:root .desk .controls .send { clip-path: none; border-radius: var(--pill); }
:root .desk .controls .send[data-stop-button]::before { clip-path: none; border-radius: var(--pill); animation: none; }
:root .md3e-loader-shape {
  clip-path: none;
  background: none;
  border: 1.5px solid color-mix(in srgb, currentColor 24%, transparent);
  border-top-color: currentColor;
  border-radius: 50%;
}
@media (prefers-reduced-motion: no-preference) {
  :root .md3e-loader-shape { animation: plain-spin 0.8s linear infinite; }
}
@keyframes plain-spin { to { transform: rotate(360deg); } }
`;

/** Panes meet at a hairline instead of a rounded sheet over the sidebar. */
const FLAT_PANES = `
:root .with-side main { border-radius: 0; border-left: 1px solid var(--border); }
`;

function plainTheme(
  id: string,
  name: string,
  corners: { round: number; pill: string },
  light: Scheme,
  dark: Scheme,
  extra: Pick<ThemeJsonV1, "css" | "backdrop"> = {},
): StoredTheme {
  return {
    id,
    builtin: true,
    theme: {
      version: 1,
      name,
      appearance: "light",
      canvas: light.canvas,
      accent: light.accent,
      colors: schemeTokens(light),
      variants: { dark: schemeTokens(dark) },
      backdrop: extra.backdrop,
      css: `:root { --round: ${corners.round}; --pill: ${corners.pill}; }${PLAIN_SHAPES}${extra.css ?? ""}`,
    },
  };
}

const GRID = plainTheme(
  "builtin-grid",
  "Grid",
  { round: 0.3, pill: "6px" },
  {
    canvas: "#F8FAFC", sidebar: "#EFF3F7", panel: "#EBF0F5", hover: "#E2E9F0", line: "#D9E1EA", input: "#B9C6D3",
    text: "#111A24", textMuted: "#52606E",
    accent: "#0A6C94", onAccent: "#FFFFFF", accentSurface: "#D3E7F0", onAccentSurface: "#0A3D54",
    error: "#C92A2A", warning: "#B45309",
  },
  {
    canvas: "#0B0F14", sidebar: "#080B0F", panel: "#131A22", hover: "#18212B", line: "#1D2732", input: "#33424F",
    text: "#E3EAF1", textMuted: "#93A2B1",
    accent: "#62C6EE", onAccent: "#04202D", accentSurface: "#12303F", onAccentSurface: "#BFE7F8",
    error: "#F87171", warning: "#FBBF24",
  },
  { css: FLAT_PANES, backdrop: "grid" },
);

const PAPER = plainTheme(
  "builtin-paper",
  "Paper",
  { round: 0.6, pill: "12px" },
  {
    canvas: "#FBFAF7", sidebar: "#F3F1EB", panel: "#F0EDE6", hover: "#E8E4DA", line: "#E2DDD2", input: "#C6BEAF",
    text: "#24211C", textMuted: "#665F54",
    accent: "#3F5F4A", onAccent: "#FFFFFF", accentSurface: "#DAE5D9", onAccentSurface: "#203628",
    error: "#B3372B", warning: "#A65B12",
  },
  {
    canvas: "#1B1A17", sidebar: "#161512", panel: "#25231F", hover: "#2B2924", line: "#302D27", input: "#4A453C",
    text: "#EBE7DE", textMuted: "#A9A294",
    accent: "#A3C4A8", onAccent: "#16241A", accentSurface: "#2F3D32", onAccentSurface: "#D5E6D6",
    error: "#F08A7C", warning: "#E9B864",
  },
);

const MONO = plainTheme(
  "builtin-mono",
  "Mono",
  { round: 0.45, pill: "8px" },
  {
    canvas: "#FFFFFF", sidebar: "#F8F8F8", panel: "#F3F3F3", hover: "#EBEBEB", line: "#E4E4E4", input: "#C4C4C4",
    text: "#0A0A0A", textMuted: "#5C5C5C",
    accent: "#0A0A0A", onAccent: "#FFFFFF", accentSurface: "#E2E2E2", onAccentSurface: "#0A0A0A",
    error: "#C92A2A", warning: "#B45309",
  },
  {
    canvas: "#000000", sidebar: "#0A0A0A", panel: "#141414", hover: "#1C1C1C", line: "#242424", input: "#404040",
    text: "#EDEDED", textMuted: "#9A9A9A",
    accent: "#EDEDED", onAccent: "#0A0A0A", accentSurface: "#2A2A2A", onAccentSurface: "#FFFFFF",
    error: "#F87171", warning: "#FBBF24",
  },
  { css: FLAT_PANES },
);

export const BUILTIN_THEMES: StoredTheme[] = [BUILTIN_DEFAULT_THEME, GRID, PAPER, MONO];
