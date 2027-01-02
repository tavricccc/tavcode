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
      canvas: "#212123",
      chrome: "#212123",
      toolbar: "#212123",
      sidebar: "#19191B",
      sidebarForeground: "#E4E4E7",
      sidebarMutedForeground: "#B0AFB6",
      sidebarControlSurface: "#222224",
      sidebarRowHover: "#252528",
      sidebarRowActive: "#3B3250",
      sidebarRowSelected: "#3B3250",
      sidebarBorder: "#2D2D30",
      surface: "#262629",
      surfaceRaised: "#2C2C2F",
      surfaceOverlay: "#2E2E32",
      text: "#ECECEF",
      textMuted: "#B0AFB6",
      placeholder: "#96969E",
      secondary: "#323236",
      secondaryForeground: "#E4E4E7",
      muted: "#2A2A2D",
      mutedForeground: "#B0AFB6",
      border: "#37373B",
      input: "#4A4A50",
      focus: "#B49AEF",
      accent: "#B49AEF",
      accentForeground: "#211831",
      accentSurface: "#3C3256",
      accentSurfaceForeground: "#E9DFFF",
      messageSurface: "#2F2F33",
      messageForeground: "#ECECEF",
      codeBackground: "#18181A",
      codeForeground: "#D4D4DA",
      error: "#F87171",
      warning: "#FBBF24",
      terminalBackground: "#18181A",
      terminalForeground: "#D4D4DA",
      terminalCursor: "#B49AEF",
      terminalSelection: "#1F3357",
    },
  },
  css: "",
};

const STATUS = /^(error|warning)$/;
const ACCENTED = /accent|focus|rowActive|rowSelected|terminalCursor|terminalSelection/i;

/** Same lightness and strength as the original violet, so contrast carries over to every hue. */
function expressivePalette(id: string, name: string, hue: number): ThemePalette {
  const recolor = (tokens: Record<string, string>, applies: (key: string) => boolean) =>
    Object.fromEntries(Object.entries(tokens).map(([key, value]) => [key, applies(key) ? withHue(value, hue) : value]));
  const colors = recolor(EXPRESSIVE.colors, (key) => !STATUS.test(key));
  // Dark surfaces stay neutral grey in every palette.
  const dark = recolor(EXPRESSIVE.variants!.dark!, (key) => ACCENTED.test(key));
  return {
    id: `default/${id}`,
    name,
    theme: {
      ...EXPRESSIVE,
      accent: colors.accent,
      colors,
      variants: { dark },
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
