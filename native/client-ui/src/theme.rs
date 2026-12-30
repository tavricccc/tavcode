//! Material Design 3 Expressive theme engine matching `apps/web/src/lib/builtinThemes.ts`
//! and `apps/web/src/lib/color.ts`, with T3 Theme JSON v1 compatibility.

use crate::protocol::ThemeJsonV1;
use gpui::{Font, FontFallbacks, Hsla, Rgba, rgb, rgba};
use std::borrow::Cow;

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
    pub name: String,
    pub dark: bool,
    pub round: f32,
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
}

impl ThemeTokens {
    pub fn radius(&self, base_px: f32) -> f32 {
        (base_px * self.round).max(0.0)
    }

    pub fn hover_overlay(&self) -> Hsla {
        let mut c: Hsla = self.text.into();
        c.a = 0.06;
        c
    }

    pub fn builtin(theme_id: &str, dark: bool) -> Self {
        let (name, hue): (&str, Option<f64>) = match theme_id {
            "default/blue" => ("藍", Some(255.0)),
            "default/green" => ("綠", Some(150.0)),
            "default/orange" => ("橙", Some(55.0)),
            "default/rose" => ("玫瑰", Some(5.0)),
            _ => ("紫", None),
        };

        let shift = |hex: u32, apply: bool| -> Rgba {
            match hue {
                Some(h) if apply => rgb(with_hue_u32(hex, h)),
                _ => rgb(hex),
            }
        };

        if dark {
            Self {
                id: theme_id.to_string(),
                name: name.to_string(),
                dark: true,
                round: 1.0,
                canvas: rgb(0x212123),
                chrome: rgb(0x212123),
                toolbar: rgb(0x212123),
                sidebar: rgb(0x19191B),
                sidebar_foreground: rgb(0xE4E4E7),
                sidebar_muted_foreground: rgb(0xB0AFB6),
                sidebar_control_surface: rgb(0x222224),
                sidebar_row_hover: rgb(0x252528),
                sidebar_row_active: shift(0x3B3250, true),
                sidebar_border: rgb(0x2D2D30),
                surface: rgb(0x262629),
                surface_raised: rgb(0x2C2C2F),
                surface_overlay: rgb(0x2E2E32),
                text: rgb(0xECECEF),
                text_muted: rgb(0xB0AFB6),
                placeholder: rgb(0x96969E),
                secondary: rgb(0x323236),
                secondary_foreground: rgb(0xE4E4E7),
                muted: rgb(0x2A2A2D),
                border: rgb(0x37373B),
                input: rgb(0x4A4A50),
                focus: shift(0xB49AEF, true),
                accent: shift(0xB49AEF, true),
                accent_foreground: shift(0x211831, true),
                accent_surface: shift(0x3C3256, true),
                accent_surface_foreground: shift(0xE9DFFF, true),
                message_surface: rgb(0x2F2F33),
                message_foreground: rgb(0xECECEF),
                code_background: rgb(0x18181A),
                code_foreground: rgb(0xD4D4DA),
                error: rgb(0xF87171),
                warning: rgb(0xFBBF24),
                success: rgb(0x4ADE80),
            }
        } else {
            Self {
                id: theme_id.to_string(),
                name: name.to_string(),
                dark: false,
                round: 1.0,
                canvas: shift(0xFFFFFF, true),
                chrome: shift(0xEEECF2, true),
                toolbar: shift(0xFFFFFF, true),
                sidebar: shift(0xF1F1F5, true),
                sidebar_foreground: shift(0x393642, true),
                sidebar_muted_foreground: shift(0x615D6B, true),
                sidebar_control_surface: shift(0xE9E7EE, true),
                sidebar_row_hover: shift(0xEAE8EF, true),
                sidebar_row_active: shift(0xE3DCF2, true),
                sidebar_border: shift(0xE2E8F0, true),
                surface: shift(0xFFFFFF, true),
                surface_raised: shift(0xFFFFFF, true),
                surface_overlay: shift(0xF5F4F8, true),
                text: shift(0x222126, true),
                text_muted: shift(0x605C68, true),
                placeholder: shift(0x615D6B, true),
                secondary: shift(0xE9E7EE, true),
                secondary_foreground: shift(0x393642, true),
                muted: shift(0xF5F4F8, true),
                border: shift(0xE8E6EE, true),
                input: shift(0xD4D1DB, true),
                focus: shift(0x6750A4, true),
                accent: shift(0x6750A4, true),
                accent_foreground: rgb(0xFFFFFF),
                accent_surface: shift(0xE3DCF2, true),
                accent_surface_foreground: shift(0x302440, true),
                message_surface: shift(0xEEECF2, true),
                message_foreground: shift(0x222126, true),
                code_background: shift(0xEDEBF1, true),
                code_foreground: shift(0x36343C, true),
                error: rgb(0xDC2626),
                warning: rgb(0xD97706),
                success: rgb(0x16A34A),
            }
        }
    }

    /// Builds `ThemeTokens` from the active dynamic UI bundle's `Palette` for `(theme_id, dark)`.
    pub fn from_bundle_palette(
        theme_id: &str,
        dark: bool,
        palette: &tavcode_ui_bundle::Palette,
        name: Option<&str>,
    ) -> Self {
        let c = |color: tavcode_ui_bundle::Color| -> Rgba {
            if color.alpha() < 0.999 {
                rgba(color.0)
            } else {
                rgb(color.rgb())
            }
        };
        Self {
            id: theme_id.to_string(),
            name: name.unwrap_or("紫").to_string(),
            dark,
            round: 1.0,
            canvas: c(palette.canvas),
            chrome: c(palette.chrome),
            toolbar: c(palette.toolbar),
            sidebar: c(palette.sidebar),
            sidebar_foreground: c(palette.sidebar_foreground),
            sidebar_muted_foreground: c(palette.sidebar_muted_foreground),
            sidebar_control_surface: c(palette.sidebar_control_surface),
            sidebar_row_hover: c(palette.sidebar_row_hover),
            sidebar_row_active: c(palette.sidebar_row_active),
            sidebar_border: c(palette.sidebar_border),
            surface: c(palette.surface),
            surface_raised: c(palette.surface_raised),
            surface_overlay: c(palette.surface_overlay),
            text: c(palette.text),
            text_muted: c(palette.text_muted),
            placeholder: c(palette.placeholder),
            secondary: c(palette.secondary),
            secondary_foreground: c(palette.secondary_foreground),
            muted: c(palette.muted),
            border: c(palette.border),
            input: c(palette.input),
            focus: c(palette.focus),
            accent: c(palette.accent),
            accent_foreground: c(palette.accent_foreground),
            accent_surface: c(palette.accent_surface),
            accent_surface_foreground: c(palette.accent_surface_foreground),
            message_surface: c(palette.message_surface),
            message_foreground: c(palette.message_foreground),
            code_background: c(palette.code_background),
            code_foreground: c(palette.code_foreground),
            error: c(palette.error),
            warning: c(palette.warning),
            success: c(palette.success),
        }
    }

    /// The color a bundle asked for by name, after any imported theme changed it.
    pub fn color(&self, token: tavcode_ui_bundle::ColorToken) -> Rgba {
        use tavcode_ui_bundle::ColorToken as C;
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
        base.name = json.name.clone();
        if let Some(css) = &json.css {
            if let Some(r) = extract_css_number(css, "--round") {
                base.round = r.clamp(0.0, 2.0);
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

pub const BUILTIN_PALETTES: &[(&str, &str, u32)] = &[
    ("default", "紫", 0x6750A4),
    ("default/blue", "藍", 0x3D63A8),
    ("default/green", "綠", 0x2F7B55),
    ("default/orange", "橙", 0x9C5D23),
    ("default/rose", "玫瑰", 0xA64259),
];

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

/// Port of `apps/web/src/lib/color.ts` OKLCH hue shift.
pub fn with_hue_u32(hex: u32, hue_deg: f64) -> u32 {
    let to_linear = |c: f64| -> f64 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let to_gamma = |c: f64| -> f64 {
        if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    };
    let oklab_to_linear = |l_cap: f64, a: f64, b: f64| -> [f64; 3] {
        let l = (l_cap + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (l_cap - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (l_cap - 0.0894841775 * a - 1.291485548 * b).powi(3);
        [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
        ]
    };

    let r = to_linear(((hex >> 16) & 0xFF) as f64 / 255.0);
    let g = to_linear(((hex >> 8) & 0xFF) as f64 / 255.0);
    let b = to_linear((hex & 0xFF) as f64 / 255.0);

    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();

    let lightness = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let mut chroma = (1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s)
        .hypot(0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s);

    let angle = hue_deg * std::f64::consts::PI / 180.0;
    let mut out = oklab_to_linear(lightness, chroma * angle.cos(), chroma * angle.sin());
    while chroma > 0.001 && out.iter().any(|&c| c < -0.0005 || c > 1.0005) {
        chroma *= 0.97;
        out = oklab_to_linear(lightness, chroma * angle.cos(), chroma * angle.sin());
    }

    let r8 = (to_gamma(out[0].clamp(0.0, 1.0)) * 255.0).round() as u32;
    let g8 = (to_gamma(out[1].clamp(0.0, 1.0)) * 255.0).round() as u32;
    let b8 = (to_gamma(out[2].clamp(0.0, 1.0)) * 255.0).round() as u32;
    (r8 << 16) | (g8 << 8) | b8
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
