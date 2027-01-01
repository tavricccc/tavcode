//! Design tokens: the values every screen shares.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::borrow::Cow;
use std::sync::Arc;

/// Declares a struct read from a bundle file. `[min, max]` limits a number, a list of numbers or
/// the length of a list.
macro_rules! model {
    ($($(#[$meta:meta])* $vis:vis struct $name:ident { $($(#[$field_meta:meta])* pub $field:ident: $ty:ty $([$min:literal, $max:literal])?,)* })*) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, serde::Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        $vis struct $name {
            $($(#[$field_meta])* $(#[schemars(range(min = $min, max = $max))])? pub $field: $ty,)*
        }
    )*};
}
pub(crate) use model;

/// `#RRGGBB` or `#RRGGBBAA`, kept as `0xRRGGBBAA` so it can go straight into `gpui::rgba`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        match hex.len() {
            6 => Some(Self(value << 8 | 0xFF)),
            8 => Some(Self(value)),
            _ => None,
        }
    }

    /// Without the alpha channel, for `gpui::rgb`.
    pub fn rgb(self) -> u32 {
        self.0 >> 8
    }

    pub fn alpha(self) -> f32 {
        (self.0 & 0xFF) as f32 / 255.0
    }

    /// Turns the hue in OKLCH and keeps lightness and, as far as sRGB allows, chroma.
    /// The same rule as `apps/web/src/lib/color.ts`.
    pub fn with_hue(self, degrees: f64) -> Self {
        let to_linear = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let to_gamma = |c: f64| if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        let channel = |shift: u32| to_linear(((self.0 >> shift) & 0xFF) as f64 / 255.0);
        let (r, g, b) = (channel(24), channel(16), channel(8));

        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let lightness = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
        let mut chroma = (1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s)
            .hypot(0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s);

        let (sin, cos) = degrees.to_radians().sin_cos();
        let rotated = |chroma: f64| -> [f64; 3] {
            let (a, b) = (chroma * cos, chroma * sin);
            let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
            let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
            let s = (lightness - 0.0894841775 * a - 1.291485548 * b).powi(3);
            [
                4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
            ]
        };
        let mut out = rotated(chroma);
        while chroma > 0.001 && out.iter().any(|c| !(-0.0005..=1.0005).contains(c)) {
            chroma *= 0.97;
            out = rotated(chroma);
        }
        let [r, g, b] = out.map(|c| (to_gamma(c.clamp(0.0, 1.0)) * 255.0).round() as u32);
        Self(r << 24 | g << 16 | b << 8 | self.0 & 0xFF)
    }
}

impl std::fmt::Debug for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:08X}", self.0)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom(format!("invalid color {text}")))
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{self:?}"))
    }
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "format": "color",
            "pattern": "^#([0-9A-Fa-f]{6}|[0-9A-Fa-f]{8})$",
        })
    }
}

macro_rules! palette {
    ($($field:ident $token:ident),* $(,)?) => {
        /// One complete set of theme colors. The names match the T3 Theme JSON v1 keys.
        #[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct Palette { $(pub $field: Color,)* }

        /// The name of a theme color, for places that pick one.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
        #[serde(rename_all = "camelCase")]
        #[schemars(extend("x-noun" = "顏色"))]
        pub enum ColorToken { $($token,)* }

        impl Palette {
            pub fn get(&self, token: ColorToken) -> Color {
                match token { $(ColorToken::$token => self.$field,)* }
            }

            fn get_mut(&mut self, token: ColorToken) -> &mut Color {
                match token { $(ColorToken::$token => &mut self.$field,)* }
            }
        }
    };
}

palette! {
    canvas Canvas, chrome Chrome, toolbar Toolbar,
    sidebar Sidebar, sidebar_foreground SidebarForeground,
    sidebar_muted_foreground SidebarMutedForeground, sidebar_control_surface SidebarControlSurface,
    sidebar_row_hover SidebarRowHover, sidebar_row_active SidebarRowActive, sidebar_border SidebarBorder,
    surface Surface, surface_raised SurfaceRaised, surface_overlay SurfaceOverlay,
    text Text, text_muted TextMuted, placeholder Placeholder,
    secondary Secondary, secondary_foreground SecondaryForeground, muted Muted,
    border Border, input Input, focus Focus,
    accent Accent, accent_foreground AccentForeground,
    accent_surface AccentSurface, accent_surface_foreground AccentSurfaceForeground,
    message_surface MessageSurface, message_foreground MessageForeground,
    code_background CodeBackground, code_foreground CodeForeground,
    error Error, warning Warning, success Success,
}

/// One value for the light theme and one for the dark theme.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByMode<T> {
    pub light: T,
    pub dark: T,
}

impl<T> ByMode<T> {
    pub fn get(&self, dark: bool) -> &T {
        if dark { &self.dark } else { &self.light }
    }
}

model! {
    /// A built-in color scheme: the base palette, optionally turned to another hue.
    pub struct Scheme {
        pub id: Arc<str>,
        pub name: Arc<str>,
        /// OKLCH hue in degrees. Left out for the base palette.
        #[serde(default)]
        pub hue: Option<f64> [0.0, 360.0],
        /// The dot shown in the color picker.
        pub swatch: ByMode<Color>,
    }

    /// A built-in theme with its own colors, offered next to the default one and its schemes.
    pub struct BuiltinTheme {
        /// Holds a slash, which the ID of an imported theme never does.
        #[schemars(regex(pattern = "^builtin/[a-z0-9-]+$"))]
        pub id: Arc<str>,
        pub name: Arc<str>,
        pub style: ThemeStyle,
        pub palette: ByMode<Palette>,
    }

    /// What a theme decides beside its colors. The default is the look of Material 3 Expressive.
    pub struct ThemeStyle {
        /// Multiplies the corner radii.
        pub round: f32 [0.0, 2.0],
        /// Multiplies the opacity of shadows.
        pub shadow_strength: f32 [0.0, 1.0],
        /// Small corners, circles, straight lines and a plain spinner instead of pills, scallops, waves
        /// and the morphing loader.
        pub plain_shapes: bool,
        /// Draws the message box as a line around the page color instead of a filled box.
        pub outlined_composer: bool,
    }

    pub struct DriverColors {
        pub claude: ByMode<Color>,
        pub codex: ByMode<Color>,
        pub antigravity: ByMode<Color>,
    }

    /// How strongly elements react to the pointer.
    pub struct Interaction {
        /// Opacity of the text color laid over a hovered row or button.
        pub hover_overlay: f32 [0.0, 1.0],
        /// The same for a pressed row.
        pub pressed_overlay: f32 [0.0, 1.0],
        /// Opacity of a pressed icon button.
        pub pressed_opacity: f32 [0.1, 1.0],
        /// Opacity of a hovered filled button.
        pub filled_hover_opacity: f32 [0.1, 1.0],
        pub filled_pressed_opacity: f32 [0.1, 1.0],
        pub disabled_opacity: f32 [0.1, 1.0],
        /// Background strength of a status color, such as the red behind an error chip.
        pub status_background: f32 [0.0, 1.0],
        pub muted_background: f32 [0.0, 1.0],
        /// Unfilled part of a progress bar.
        pub track: f32 [0.0, 1.0],
    }

    pub(crate) struct ColorsFile {
        pub base: ByMode<Palette>,
        /// Colors that follow the hue of the chosen scheme.
        pub tinted: ByMode<Vec<ColorToken>>,
        #[schemars(length(min = 1, max = 24))]
        pub schemes: Vec<Scheme>,
        #[schemars(length(max = 24))]
        pub themes: Vec<BuiltinTheme>,
        pub backdrop: ByMode<Color>,
        /// The window's minimise, maximise and close symbols.
        pub caption: ByMode<Color>,
        /// Chart colors, most used first.
        pub series: ByMode<Vec<Color>>,
        pub drivers: DriverColors,
        pub interaction: Interaction,
    }
}

impl Default for ThemeStyle {
    fn default() -> Self {
        Self { round: 1.0, shadow_strength: 1.0, plain_shapes: false, outlined_composer: false }
    }
}

/// Colors with every scheme already worked out.
#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    palettes: Vec<ByMode<Palette>>,
    pub schemes: Vec<Scheme>,
    pub themes: Vec<BuiltinTheme>,
    pub backdrop: ByMode<Color>,
    pub caption: ByMode<Color>,
    pub series: ByMode<Vec<Color>>,
    pub drivers: DriverColors,
    pub interaction: Interaction,
}

impl Colors {
    /// The built-in theme such as `builtin/clean`. The default theme and its schemes are not among them.
    pub fn theme(&self, id: &str) -> Option<&BuiltinTheme> {
        self.themes.iter().find(|t| &*t.id == id)
    }

    /// The style of a built-in theme; the default one for everything else.
    pub fn style(&self, id: &str) -> ThemeStyle {
        self.theme(id).map(|t| t.style.clone()).unwrap_or_default()
    }

    /// The palette of a built-in theme or of a scheme such as `default/blue`; the first scheme when `id` is unknown.
    pub fn palette(&self, id: &str, dark: bool) -> &Palette {
        if let Some(theme) = self.theme(id) {
            return theme.palette.get(dark);
        }
        let at = self.schemes.iter().position(|s| &*s.id == id).unwrap_or(0);
        self.palettes[at].get(dark)
    }
}

impl From<ColorsFile> for Colors {
    fn from(file: ColorsFile) -> Self {
        let tint = |dark: bool, hue: Option<f64>| {
            let mut palette = file.base.get(dark).clone();
            for token in hue.is_some().then(|| file.tinted.get(dark)).into_iter().flatten() {
                let color = palette.get_mut(*token);
                *color = color.with_hue(hue.unwrap_or_default());
            }
            palette
        };
        let palettes =
            file.schemes.iter().map(|s| ByMode { light: tint(false, s.hue), dark: tint(true, s.hue) }).collect();
        Self {
            palettes,
            schemes: file.schemes,
            themes: file.themes,
            backdrop: file.backdrop,
            caption: file.caption,
            series: file.series,
            drivers: file.drivers,
            interaction: file.interaction,
        }
    }
}

/// A set of values with fixed names, and an enum to pick one by name.
macro_rules! scale {
    ($(#[$meta:meta])* $scale:ident / $token:ident as $noun:literal: $ty:ty, # $limit:tt { $($field:ident $variant:ident),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $scale { $(# $limit pub $field: $ty,)* }

        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
        #[serde(rename_all = "camelCase")]
        #[schemars(extend("x-noun" = $noun))]
        pub enum $token { $($variant,)* }

        impl $scale {
            pub fn get(&self, token: $token) -> &$ty {
                match token { $($token::$variant => &self.$field,)* }
            }
        }
    };
}

scale!(
    /// Gaps and padding, in pixels.
    Spacing / SpacingToken as "間距": f32, #[schemars(range(min = 0.0, max = 96.0))] {
        none None, xxs Xxs, xs Xs, sm Sm, md Md, lg Lg, xl Xl, xxl Xxl,
    }
);

scale!(
    /// Corner radii in pixels, before the user's roundness setting is applied.
    Radius / RadiusToken as "圓角": f32, #[schemars(range(min = 0.0, max = 999.0))] {
        none None, xs Xs, sm Sm, md Md, lg Lg, xl Xl, xxl Xxl, full Full,
    }
);

model! {
    pub struct TextStyle {
        pub size: f32 [8.0, 64.0],
        /// Multiple of the size.
        pub line_height: f32 [1.0, 3.0],
        pub weight: u16 [100, 900],
    }

    pub struct Typography {
        pub styles: TextStyles,
    }

    pub struct Shadow {
        pub color: Color,
        pub x: f32 [-100.0, 100.0],
        pub y: f32 [-100.0, 100.0],
        pub blur: f32 [0.0, 200.0],
        pub spread: f32 [-100.0, 100.0],
    }
}

scale!(
    TextStyles / TextStyleToken as "文字樣式": TextStyle, #[schemars()] {
        caption Caption, label Label, detail Detail, body Body, body_large BodyLarge,
        title Title, headline Headline, display Display,
    }
);

scale!(
    /// Shadow stacks, drawn in order.
    Shadows / ShadowToken as "陰影": Vec<Shadow>, #[schemars(length(max = 4))] {
        popup Popup, find_bar FindBar, floating_card FloatingCard, menu Menu, dialog Dialog, alert Alert,
    }
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-noun" = "動畫曲線"))]
pub enum Easing {
    Linear,
    EaseInCubic,
    EaseOutCubic,
    EaseInOutCubic,
    EaseOutQuint,
}

impl Easing {
    /// Maps progress from 0 to 1.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        match self {
            Self::Linear => t,
            Self::EaseInCubic => t * t * t,
            Self::EaseOutCubic => 1.0 - inv * inv * inv,
            Self::EaseInOutCubic if t < 0.5 => 4.0 * t * t * t,
            Self::EaseInOutCubic => 1.0 - 4.0 * inv * inv * inv,
            Self::EaseOutQuint => 1.0 - inv.powi(5),
        }
    }
}

model! {
    /// Something that fades in while it moves into place.
    pub struct Entrance {
        /// Milliseconds.
        pub duration: u32 [0, 3000],
        pub easing: Easing,
        /// Opacity of the first frame.
        pub from_opacity: f32 [0.0, 1.0],
        /// Pixels away from the final position in the first frame; negative starts above.
        pub offset: f32 [-200.0, 200.0],
    }

    /// Something that repeats for as long as it is visible. Milliseconds per round.
    pub struct Loops {
        pub stop_button_spin: u32 [200, 60000],
    }

    pub struct Motion {
        pub modal: Entrance,
        pub disclosure: Entrance,
        pub context_card: Entrance,
        pub toast: Entrance,
        pub stream_notice: Entrance,
        pub title_change: Entrance,
        pub loops: Loops,
    }

    /// Window widths where the layout changes, in pixels.
    pub struct Breakpoints {
        /// Narrower than this is a phone layout with one page at a time.
        pub medium: f32 [320.0, 2000.0],
        pub expanded: f32 [320.0, 3000.0],
        pub wide: f32 [320.0, 4000.0],
    }
}

impl Entrance {
    /// Opacity and offset at `progress` (0 to 1).
    pub fn at(&self, progress: f32) -> (f32, f32) {
        let p = self.easing.apply(progress);
        (self.from_opacity + (1.0 - self.from_opacity) * p, self.offset * (1.0 - p))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SizeClass {
    Compact,
    Medium,
    Expanded,
    Wide,
}

impl Breakpoints {
    pub fn size_class(&self, width: f32) -> SizeClass {
        match width {
            w if w < self.medium => SizeClass::Compact,
            w if w < self.expanded => SizeClass::Medium,
            w if w < self.wide => SizeClass::Expanded,
            _ => SizeClass::Wide,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    pub colors: Colors,
    pub typography: Typography,
    pub spacing: Spacing,
    pub radius: Radius,
    pub shadows: Shadows,
    pub motion: Motion,
    pub breakpoints: Breakpoints,
}
