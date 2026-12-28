import assert from "node:assert/strict";
import test from "node:test";
import { BUILTIN_THEMES } from "./src/lib/builtinThemes.ts";
import { mergeThemeLists, parseImportedTheme, resolveTheme } from "./src/lib/theme.ts";

const luminance = (hex) => {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

test("every built-in theme and palette stays readable in light and dark", () => {
  const pairs = [
    ["text", "canvas"], ["textMuted", "canvas"], ["textMuted", "muted"], ["accent", "canvas"],
    ["accentForeground", "accent"], ["accentSurfaceForeground", "accentSurface"],
    ["messageForeground", "messageSurface"], ["sidebarForeground", "sidebar"], ["sidebarMutedForeground", "sidebar"],
  ];
  for (const { id, theme } of BUILTIN_THEMES.flatMap((t) => t.palettes ?? [t])) {
    for (const [mode, tokens] of [["light", theme.colors], ["dark", { ...theme.colors, ...theme.variants.dark }]]) {
      for (const value of Object.values(tokens)) assert.match(value, /^#[0-9A-F]{6}$/);
      for (const [front, back] of pairs) {
        const ratio = contrast(tokens[front], tokens[back]);
        assert.ok(ratio >= 4.5, `${id} ${mode}: ${front} on ${back} is ${ratio.toFixed(2)}`);
      }
    }
  }
});

test("palettes resolve by id and unknown ids fall back to the default theme", () => {
  const themes = mergeThemeLists([], []);
  assert.equal(themes[0].theme.name, "Material Design 3 Expressive");
  const blue = resolveTheme(themes, "default/blue");
  assert.equal(blue.id, "default/blue");
  assert.notEqual(blue.theme.colors.accent, themes[0].theme.colors.accent);
  assert.equal(blue.theme.colors.error, themes[0].theme.colors.error);
  assert.equal(resolveTheme(themes, "removed-theme").id, "default");
});

test("imported themes keep a supported backdrop only", () => {
  const load = (backdrop) => parseImportedTheme("x.json", JSON.stringify({ name: "X", colors: {}, backdrop })).theme.backdrop;
  assert.equal(load("grid"), "grid");
  assert.equal(load("unknown"), undefined);
});
