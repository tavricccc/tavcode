//! Material Design 3 Expressive theme engine matching `apps/web/src/lib/builtinThemes.ts`
//! and `apps/web/src/lib/color.ts`, with T3 Theme JSON v1 compatibility.

use crate::protocol::ThemeJsonV1;
use gpui::{BoxShadow, Font, FontFallbacks, Hsla, Pixels, Rgba, point, px, rgb, rgba};
use std::borrow::Cow;
use std::sync::Arc;
use tavcode_ui_bundle::{ColorToken, ControlStyle, MenuStyle, Motion, SettingsStyle, ShadowToken, SizeClass, ThemeStyle, UiSnapshot};

pub const FONT_SANS: &str = "SweiInter";
pub const FONT_MONO: &str = "JetBrains Mono";

/// Primary sans-serif font matching `--font-sans` with Traditional Chinese fallbacks.
pub fn font_sans() -> Font {
    Font {
        family: FONT_SANS.into(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans TC".into(),
            "Microsoft JhengHei".into(),
            "Segoe UI".into(),
        ])),
        ..Default::default()
    }
}

/// Monospace font matching `--font-mono` with Traditional Chinese fallbacks.
pub fn font_mono() -> Font {
    Font {
        family: FONT_MONO.into(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Cascadia Code".into(),
            "Consolas".into(),
            "Noto Sans TC".into(),
            "Microsoft JhengHei".into(),
        ])),
        ..Default::default()
    }
}

/// The faces the web app ships. CSS maps 500 to Medium and everything heavier to the bold face (weight 600 here).
pub fn embedded_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/SweiInter-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/SweiInter-500.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/SweiInter-600.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-700.ttf")),
    ]
}

#[derive(Debug, Clone)]
pub struct ThemeTokens {
    pub id: String,
    pub dark: bool,
    pub canvas: Rgba,
    pub chrome: Rgba,
    pub toolbar: Rgba,
    pub sidebar: Rgba,
    pub sidebar_foreground: Rgba,
    pub sidebar_muted_foreground: Rgba,
    pub sidebar_control_surface: Rgba,
    pub sidebar_row_hover: Rgba,
    pub sidebar_row_active: Rgba,
    pub sidebar_border: Rgba,
    pub surface: Rgba,
    pub surface_raised: Rgba,
    pub surface_overlay: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub placeholder: Rgba,
    pub secondary: Rgba,
    pub secondary_foreground: Rgba,
    pub muted: Rgba,
    pub border: Rgba,
    pub input: Rgba,
    pub focus: Rgba,
    pub accent: Rgba,
    pub accent_foreground: Rgba,
    pub accent_surface: Rgba,
    pub accent_surface_foreground: Rgba,
    pub message_surface: Rgba,
    pub message_foreground: Rgba,
    pub code_background: Rgba,
    pub code_foreground: Rgba,
    pub error: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub style: ThemeStyle,
    /// Sizes, shadows and motion come from here, picked for `size`.
    pub ui: Arc<UiSnapshot>,
    pub size: SizeClass,
}

impl ThemeTokens {
    pub fn radius(&self, base_px: f32) -> f32 {
        (base_px * self.style.round).max(0.0)
    }

    /// Small rows, and links within a text.
    pub fn small_radius(&self) -> f32 {
        self.radius(self.ui.tokens.radius.sm)
    }

    /// Buttons and inputs.
    pub fn control_radius(&self) -> f32 {
        self.radius(self.ui.tokens.radius.md)
    }

    pub fn card_radius(&self) -> f32 {
        self.radius(self.ui.tokens.radius.lg)
    }

    /// Dialogs, floating panels and bottom sheets.
    pub fn panel_radius(&self) -> f32 {
        self.radius(self.ui.tokens.radius.xl)
    }

    /// Chips, segments and other controls `height` tall: pills, or small corners in a plain theme.
    pub fn pill_radius(&self, height: f32) -> f32 {
        if self.style.plain_shapes { self.radius(height * 0.4) } else { 9999.0 }
    }

    /// Corners of a surface `padding` inside one with the corners `outer`, so the gap keeps its width
    /// around the bend. Never below 4, unless the theme asks for square corners.
    pub fn nested_radius(&self, outer: f32, padding: f32) -> f32 {
        (outer - padding).max(outer.min(4.0))
    }

    /// A text size of the app: whole steps on a desktop, the exact size on a sharper phone screen.
    pub fn font(&self, base: f32) -> Pixels {
        px(if self.is_compact() { base } else { base.round() })
    }

    /// Whether measures of the phone layout apply.
    pub fn is_compact(&self) -> bool {
        self.size == SizeClass::Compact
    }

    pub fn hover_overlay(&self) -> Hsla {
        let mut c: Hsla = self.text.into();
        c.a = 0.06;
        c
    }

    /// The same under a finger or a held mouse button.
    pub fn press_overlay(&self) -> Hsla {
        let mut c: Hsla = self.text.into();
        c.a = 0.12;
        c
    }

    /// The colors and sizes compiled into the program, for screens shown before the app runs.
    pub fn builtin(theme_id: &str, dark: bool) -> Self {
        Self::from_bundle(UiSnapshot::builtin(), SizeClass::Wide, theme_id, dark)
    }

    pub fn from_bundle(ui: Arc<UiSnapshot>, size: SizeClass, theme_id: &str, dark: bool) -> Self {
        let palette = ui.tokens.colors.palette(theme_id, dark);
        Self {
            id: theme_id.to_string(),
            dark,
            canvas: rgba(palette.canvas.0),
            chrome: rgba(palette.chrome.0),
            toolbar: rgba(palette.toolbar.0),
            sidebar: rgba(palette.sidebar.0),
            sidebar_foreground: rgba(palette.sidebar_foreground.0),
            sidebar_muted_foreground: rgba(palette.sidebar_muted_foreground.0),
            sidebar_control_surface: rgba(palette.sidebar_control_surface.0),
            sidebar_row_hover: rgba(palette.sidebar_row_hover.0),
            sidebar_row_active: rgba(palette.sidebar_row_active.0),
            sidebar_border: rgba(palette.sidebar_border.0),
            surface: rgba(palette.surface.0),
            surface_raised: rgba(palette.surface_raised.0),
            surface_overlay: rgba(palette.surface_overlay.0),
            text: rgba(palette.text.0),
            text_muted: rgba(palette.text_muted.0),
            placeholder: rgba(palette.placeholder.0),
            secondary: rgba(palette.secondary.0),
            secondary_foreground: rgba(palette.secondary_foreground.0),
            muted: rgba(palette.muted.0),
            border: rgba(palette.border.0),
            input: rgba(palette.input.0),
            focus: rgba(palette.focus.0),
            accent: rgba(palette.accent.0),
            accent_foreground: rgba(palette.accent_foreground.0),
            accent_surface: rgba(palette.accent_surface.0),
            accent_surface_foreground: rgba(palette.accent_surface_foreground.0),
            message_surface: rgba(palette.message_surface.0),
            message_foreground: rgba(palette.message_foreground.0),
            code_background: rgba(palette.code_background.0),
            code_foreground: rgba(palette.code_foreground.0),
            error: rgba(palette.error.0),
            warning: rgba(palette.warning.0),
            success: rgba(palette.success.0),
            style: ui.tokens.colors.style(theme_id),
            size,
            ui,
        }
    }

    pub fn controls(&self) -> &ControlStyle {
        self.ui.components.controls.get(self.size)
    }

    pub fn dialog(&self) -> &SettingsStyle {
        self.ui.components.settings.get(self.size)
    }

    pub fn menu(&self) -> &MenuStyle {
        self.ui.components.menu.get(self.size)
    }

    pub fn motion(&self) -> &Motion {
        &self.ui.tokens.motion
    }

    pub fn shadow(&self, token: ShadowToken) -> Vec<BoxShadow> {
        let layers = self.ui.tokens.shadows.get(token).iter();
        layers
            .map(|s| BoxShadow {
                color: Hsla::from(rgba(s.color.0)).opacity(self.style.shadow_strength),
                offset: point(px(s.x), px(s.y)),
                blur_radius: px(s.blur),
                spread_radius: px(s.spread),
                inset: false,
            })
            .collect()
    }

    /// The color a bundle asked for by name, after any imported theme changed it.
    pub fn color(&self, token: ColorToken) -> Rgba {
        use ColorToken as C;
        match token {
            C::Canvas => self.canvas,
            C::Chrome => self.chrome,
            C::Toolbar => self.toolbar,
            C::Sidebar => self.sidebar,
            C::SidebarForeground => self.sidebar_foreground,
            C::SidebarMutedForeground => self.sidebar_muted_foreground,
            C::SidebarControlSurface => self.sidebar_control_surface,
            C::SidebarRowHover => self.sidebar_row_hover,
            C::SidebarRowActive => self.sidebar_row_active,
            C::SidebarBorder => self.sidebar_border,
            C::Surface => self.surface,
            C::SurfaceRaised => self.surface_raised,
            C::SurfaceOverlay => self.surface_overlay,
            C::Text => self.text,
            C::TextMuted => self.text_muted,
            C::Placeholder => self.placeholder,
            C::Secondary => self.secondary,
            C::SecondaryForeground => self.secondary_foreground,
            C::Muted => self.muted,
            C::Border => self.border,
            C::Input => self.input,
            C::Focus => self.focus,
            C::Accent => self.accent,
            C::AccentForeground => self.accent_foreground,
            C::AccentSurface => self.accent_surface,
            C::AccentSurfaceForeground => self.accent_surface_foreground,
            C::MessageSurface => self.message_surface,
            C::MessageForeground => self.message_foreground,
            C::CodeBackground => self.code_background,
            C::CodeForeground => self.code_foreground,
            C::Error => self.error,
            C::Warning => self.warning,
            C::Success => self.success,
        }
    }

    pub fn from_theme_json(id: &str, json: &ThemeJsonV1, dark: bool) -> Self {
        Self::from_theme_json_with_base(id, json, Self::builtin("default", dark))
    }

    pub fn from_theme_json_with_base(id: &str, json: &ThemeJsonV1, mut base: Self) -> Self {
        let dark = base.dark;
        base.id = id.to_string();
        if let Some(css) = &json.css {
            if let Some(r) = extract_css_number(css, "--round") {
                base.style.round = r.clamp(0.0, 2.0);
            }
        }
        let map = if dark {
            json.variants
                .as_ref()
                .and_then(|v| v.dark.as_ref())
                .unwrap_or(&json.colors)
        } else {
            json.variants
                .as_ref()
                .and_then(|v| v.light.as_ref())
                .unwrap_or(&json.colors)
        };

        let pick = |key: &str, fallback: Rgba| -> Rgba {
            map.get(key)
                .or_else(|| json.colors.get(key))
                .and_then(|hex| parse_hex_color(hex))
                .unwrap_or(fallback)
        };

        base.canvas = pick("canvas", base.canvas);
        base.chrome = pick("chrome", base.chrome);
        base.toolbar = pick("toolbar", base.toolbar);
        base.sidebar = pick("sidebar", base.sidebar);
        base.sidebar_foreground = pick("sidebarForeground", base.sidebar_foreground);
        base.sidebar_muted_foreground = pick("sidebarMutedForeground", base.sidebar_muted_foreground);
        base.sidebar_row_hover = pick("sidebarRowHover", base.sidebar_row_hover);
        base.sidebar_row_active = pick("sidebarRowActive", base.sidebar_row_active);
        base.sidebar_border = pick("sidebarBorder", base.sidebar_border);
        base.surface = pick("surface", base.surface);
        base.surface_raised = pick("surfaceRaised", base.surface_raised);
        base.surface_overlay = pick("surfaceOverlay", base.surface_overlay);
        base.text = pick("text", base.text);
        base.text_muted = pick("textMuted", base.text_muted);
        base.placeholder = pick("placeholder", base.placeholder);
        base.secondary = pick("secondary", base.secondary);
        base.secondary_foreground = pick("secondaryForeground", base.secondary_foreground);
        base.muted = pick("muted", base.muted);
        base.border = pick("border", base.border);
        base.input = pick("input", base.input);
        base.focus = pick("focus", base.focus);
        base.accent = pick("accent", base.accent);
        base.accent_foreground = pick("accentForeground", base.accent_foreground);
        base.accent_surface = pick("accentSurface", base.accent_surface);
        base.accent_surface_foreground = pick("accentSurfaceForeground", base.accent_surface_foreground);
        base.message_surface = pick("messageSurface", base.message_surface);
        base.message_foreground = pick("messageForeground", base.message_foreground);
        base.code_background = pick("codeBackground", base.code_background);
        base.code_foreground = pick("codeForeground", base.code_foreground);
        base.error = pick("error", base.error);
        base.warning = pick("warning", base.warning);
        base
    }
}

pub fn parse_hex_color(hex: &str) -> Option<Rgba> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        let v = u32::from_str_radix(s, 16).ok()?;
        return Some(rgb(v));
    }
    None
}

fn extract_css_number(css: &str, var_name: &str) -> Option<f32> {
    let idx = css.find(var_name)?;
    let after = &css[idx + var_name.len()..];
    let colon = after.find(':')?;
    let val_part = &after[colon + 1..];
    let end = val_part.find([';', '}']).unwrap_or(val_part.len());
    val_part[..end].trim().parse::<f32>().ok()
}

/// Badge background and text colour of a project (`monogramTone` in the web app).
pub fn monogram_tone(monogram: &str) -> (Rgba, Rgba) {
    const TONES: [(u32, u32); 6] = [
        (0x6366F1, 0x4F46E5),
        (0x10B981, 0x059669),
        (0x0EA5E9, 0x0284C7),
        (0xD97706, 0xB45309),
        (0xEC4899, 0xBE185D),
        (0x64748B, 0x475569),
    ];
    let hash = monogram.encode_utf16().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32));
    let (bg, fg) = TONES[hash as usize % TONES.len()];
    (rgba(bg << 8 | 0x24), rgb(fg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_theme_gives_up_pills_and_strong_shadows() {
        let (usual, clean) = (ThemeTokens::builtin("default", false), ThemeTokens::builtin("builtin/clean", false));
        assert!(usual.pill_radius(30.0) >= 15.0 && clean.pill_radius(30.0) < 15.0);
        assert!(clean.card_radius() < usual.card_radius());
        let strength = |t: &ThemeTokens| t.shadow(ShadowToken::Dialog)[0].color.a;
        assert!(strength(&clean) < strength(&usual));
    }
}
