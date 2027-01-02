use crate::components::{Components, Responsive};
use crate::layouts::Layouts;
use crate::text::Strings;
use crate::tokens::{ColorsFile, Tokens};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::LazyLock;

/// Everything is decoded once, so drawing never touches JSON.
#[derive(Debug)]
pub struct Design {
    pub tokens: Tokens,
    pub components: Components,
    pub layouts: Layouts,
    pub text: Strings,
}

/// The interface compiled into the program.
pub fn design() -> &'static Design {
    static DESIGN: LazyLock<Design> = LazyLock::new(load);
    &DESIGN
}

macro_rules! file {
    ($path:literal) => {
        read($path, include_str!(concat!("../", $path)))
    };
}

macro_rules! responsive {
    ($path:literal) => {
        responsive($path, file!($path))
    };
}

fn load() -> Design {
    Design {
        tokens: Tokens {
            colors: read::<ColorsFile>("tokens/colors.json", include_str!("../tokens/colors.json")).into(),
            typography: file!("tokens/typography.json"),
            spacing: file!("tokens/spacing.json"),
            radius: file!("tokens/radius.json"),
            shadows: file!("tokens/shadows.json"),
            motion: file!("tokens/motion.json"),
            breakpoints: file!("tokens/breakpoints.json"),
        },
        components: Components {
            composer: responsive!("components/composer.json"),
            header: responsive!("components/header.json"),
            sidebar: responsive!("components/sidebar.json"),
            menu: responsive!("components/menu.json"),
            model_picker: responsive!("components/model-picker.json"),
            controls: responsive!("components/controls.json"),
            settings: responsive!("components/settings.json"),
            workspace: responsive!("components/workspace.json"),
            phone: file!("components/phone.json"),
        },
        layouts: Layouts {
            composer: file!("layouts/composer.json"),
            header: file!("layouts/header.json"),
            sidebar: file!("layouts/sidebar.json"),
            menus: file!("layouts/menus.json"),
        },
        text: file!("locales/zh-TW.json"),
    }
}

/// The files are part of the program, so a mistake in one is a bug. The tests of this crate read
/// them all.
fn read<T: DeserializeOwned>(path: &str, text: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn decode<T: DeserializeOwned>(path: &str, value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// `compact` lists only what differs from `regular`.
fn responsive<T: DeserializeOwned>(path: &str, file: Responsive<Value>) -> Responsive<T> {
    let mut compact = file.regular.clone();
    merge(&mut compact, file.compact);
    Responsive { regular: decode(path, file.regular), compact: decode(path, compact) }
}

fn merge(base: &mut Value, changes: Value) {
    match (base, changes) {
        (Value::Object(base), Value::Object(changes)) => {
            for (key, value) in changes {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, changes) => *base = changes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;

    #[test]
    fn the_files_are_complete_and_make_sense() {
        let ui = design();
        let light = ui.tokens.colors.palette("default", false);
        assert_eq!((light.accent.rgb(), light.sidebar.rgb(), light.text.rgb()), (0x6750A4, 0xF1F1F5, 0x222126));
        let b = &ui.tokens.breakpoints;
        assert!(b.medium < b.expanded && b.expanded < b.wide);
        assert_eq!(b.size_class(390.0), SizeClass::Compact);
        for s in [&ui.components.sidebar.regular, &ui.components.sidebar.compact] {
            assert!(s.min_width <= s.width && s.width <= s.max_width);
        }
    }

    #[test]
    fn schemes_turn_the_accent_and_keep_the_grays() {
        let colors = &design().tokens.colors;
        let light = colors.palette("default", false);
        for scheme in &colors.schemes {
            assert_eq!(scheme.swatch.dark, colors.palette(&scheme.id, true).accent, "{}", scheme.id);
            assert_eq!(&*scheme.id == "default", colors.palette(&scheme.id, false).accent == light.accent);
        }
        let (dark, blue) = (colors.palette("default", true), colors.palette("default/blue", true));
        assert_eq!((dark.canvas, dark.accent == blue.accent), (blue.canvas, false));
    }

    #[test]
    fn a_built_in_theme_brings_its_own_colors_and_style() {
        let colors = &design().tokens.colors;
        let clean = colors.theme("builtin/clean").unwrap();
        for dark in [false, true] {
            assert_eq!(colors.palette("builtin/clean", dark), clean.palette.get(dark));
            assert_ne!(colors.palette("builtin/clean", dark), colors.palette("default", dark));
        }
        assert!(clean.style.plain_shapes && clean.style.outlined_composer && clean.style.shadow_strength < 1.0);
        // A theme this version does not know falls back to the default one.
        assert_eq!(colors.palette("builtin/unknown", false), colors.palette("default", false));
        for id in ["default", "default/blue", "builtin/unknown"] {
            assert_eq!(colors.style(id), ThemeStyle::default());
        }
    }

    #[test]
    fn compact_values_start_from_the_regular_ones() {
        let file = Responsive {
            regular: serde_json::json!({ "a": 1, "b": { "c": 2, "d": 3 } }),
            compact: serde_json::json!({ "b": { "d": 4 } }),
        };
        let merged: Responsive<Value> = responsive("test", file);
        assert_eq!(merged.compact, serde_json::json!({ "a": 1, "b": { "c": 2, "d": 4 } }));
        assert_eq!(merged.regular["b"]["d"], 3);
    }

    #[test]
    fn easing_starts_and_ends_where_it_should() {
        use Easing::*;
        for easing in [Linear, EaseInCubic, EaseOutCubic, EaseInOutCubic, EaseOutQuint] {
            assert_eq!((easing.apply(0.0), easing.apply(1.0)), (0.0, 1.0), "{easing:?}");
            assert!((easing.apply(0.4999) - easing.apply(0.5001)).abs() < 0.01, "{easing:?}");
        }
    }
}
