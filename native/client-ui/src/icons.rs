//! Embedded crisp SVG asset source for GPUI native vector rendering.
//! Includes brand logo, provider marks (Claude, OpenAI/Codex, Antigravity),
//! and Lucide-style UI icons rendered directly on the GPU.

use crate::protocol::DriverKind;
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

// Table of every file in assets/icons, written by build.rs.
include!(concat!(env!("OUT_DIR"), "/icon_table.rs"));

fn icon_bytes(path: &str) -> Option<&'static [u8]> {
    let name = path.strip_prefix("icons/")?;
    ICONS.binary_search_by_key(&name, |(n, _)| n).ok().map(|i| ICONS[i].1)
}

pub struct TavcodeAssets;

impl AssetSource for TavcodeAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[test]
fn file_icons_exist() {
    use crate::file_icons::file_icon;
    for name in ["a.png", "a.MD", "a.json", "a.csv", "a.zip", "a.mp3", "a.mp4", "a.ps1", ".env", "a.rs", "Makefile"] {
        assert!(icon_bytes(&format!("icons/{}.svg", file_icon(name))).is_some(), "{name}");
    }
    assert_eq!(file_icon("Makefile"), "file");
}

/// Provider logos. Monochrome marks use `currentColor`, so dark mode swaps in `#fff`.
pub fn driver_mark_image(driver: DriverKind, dark: bool) -> std::sync::Arc<gpui::Image> {
    use std::sync::LazyLock;
    macro_rules! mark {
        ($file:literal) => {
            include_bytes!(concat!("../assets/marks/", $file))
        };
    }
    fn svg(bytes: Vec<u8>) -> std::sync::Arc<gpui::Image> {
        std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, bytes))
    }
    fn mono_pair(bytes: &[u8]) -> [std::sync::Arc<gpui::Image>; 2] {
        [
            svg(bytes.to_vec()),
            svg(String::from_utf8_lossy(bytes).replace("currentColor", "#fff").into_bytes()),
        ]
    }
    static CLAUDE: LazyLock<std::sync::Arc<gpui::Image>> =
        LazyLock::new(|| svg(mark!("claude-color.svg").to_vec()));
    static ANTIGRAVITY: LazyLock<std::sync::Arc<gpui::Image>> =
        LazyLock::new(|| svg(mark!("antigravity-color.svg").to_vec()));
    static OPENAI: LazyLock<[std::sync::Arc<gpui::Image>; 2]> =
        LazyLock::new(|| mono_pair(mark!("openai.svg")));
    static OPENCODE: LazyLock<[std::sync::Arc<gpui::Image>; 2]> =
        LazyLock::new(|| mono_pair(mark!("opencode.svg")));
    static PI: LazyLock<[std::sync::Arc<gpui::Image>; 2]> =
        LazyLock::new(|| mono_pair(mark!("pi.svg")));
    static GROK: LazyLock<[std::sync::Arc<gpui::Image>; 2]> =
        LazyLock::new(|| mono_pair(mark!("grok.svg")));

    let idx = usize::from(dark);
    match driver {
        DriverKind::Claude => CLAUDE.clone(),
        DriverKind::Antigravity => ANTIGRAVITY.clone(),
        DriverKind::Codex => OPENAI[idx].clone(),
        DriverKind::Opencode => OPENCODE[idx].clone(),
        DriverKind::Pi => PI[idx].clone(),
        DriverKind::Grok => GROK[idx].clone(),
    }
}

pub fn brand_logo_image() -> std::sync::Arc<gpui::Image> {
    use std::sync::{Arc, OnceLock};
    static IMG: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    IMG.get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Svg,
            icon_bytes("icons/tavcode.svg").unwrap_or_default().to_vec(),
        ))
    })
    .clone()
}
