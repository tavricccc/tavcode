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

use std::sync::{OnceLock, RwLock};

static DYNAMIC_UI: OnceLock<RwLock<Option<crate::dynamic_ui::DynamicUi>>> = OnceLock::new();

pub struct TavcodeAssets;

impl TavcodeAssets {
    /// Attaches the active dynamic UI runtime so bundle icons/images override embedded ones.
    pub fn attach_dynamic_ui(ui: crate::dynamic_ui::DynamicUi) {
        let cell = DYNAMIC_UI.get_or_init(|| RwLock::new(None));
        if let Ok(mut guard) = cell.write() {
            *guard = Some(ui);
        }
    }
}

/// The path to draw `icons/<name>.svg` with. It changes with the content, so the drawing GPUI
/// cached before an update is never shown again.
pub fn svg_path(path: &str) -> SharedString {
    let guard = DYNAMIC_UI.get().and_then(|cell| cell.read().ok());
    let name = path.strip_prefix("icons/").and_then(|name| name.strip_suffix(".svg"));
    match guard.as_ref().and_then(|ui| ui.as_ref()).zip(name).and_then(|(ui, name)| ui.snapshot().icon(name)) {
        Some(keyed) => SharedString::from(keyed),
        None => SharedString::from(path.to_owned()),
    }
}

impl AssetSource for TavcodeAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(cell) = DYNAMIC_UI.get() {
            if let Ok(guard) = cell.read() {
                if let Some(ui) = guard.as_ref() {
                    if let Some(bytes) = ui.asset(path) {
                        return Ok(Some(bytes));
                    }
                }
            }
        }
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

pub fn driver_icon_path(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Claude => "icons/claude.svg",
        DriverKind::Codex => "icons/codex.svg",
        DriverKind::Antigravity => "icons/antigravity.svg",
    }
}

pub fn driver_icon_color(driver: DriverKind, dark: bool) -> gpui::Rgba {
    match driver {
        DriverKind::Claude => gpui::rgb(0xD97757),
        DriverKind::Codex => if dark { gpui::rgb(0xECECEF) } else { gpui::rgb(0x222126) },
        DriverKind::Antigravity => gpui::rgb(0x3186FF),
    }
}

/// The original multi-colour provider logos. OpenAI's is black, so dark mode uses a white copy.
pub fn driver_mark_image(driver: DriverKind, dark: bool) -> std::sync::Arc<gpui::Image> {
    use std::sync::LazyLock;
    macro_rules! mark {
        ($file:literal) => {
            include_bytes!(concat!("../../../apps/web/src/marks/", $file)).to_vec()
        };
    }
    fn svg(bytes: Vec<u8>) -> std::sync::Arc<gpui::Image> {
        std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, bytes))
    }
    static CLAUDE: LazyLock<std::sync::Arc<gpui::Image>> = LazyLock::new(|| svg(mark!("claude-color.svg")));
    static ANTIGRAVITY: LazyLock<std::sync::Arc<gpui::Image>> = LazyLock::new(|| svg(mark!("antigravity-color.svg")));
    static OPENAI: LazyLock<std::sync::Arc<gpui::Image>> = LazyLock::new(|| svg(mark!("openai.svg")));
    static OPENAI_DARK: LazyLock<std::sync::Arc<gpui::Image>> = LazyLock::new(|| {
        svg(String::from_utf8_lossy(&mark!("openai.svg")).replace("currentColor", "#fff").into_bytes())
    });
    match (driver, dark) {
        (DriverKind::Claude, _) => CLAUDE.clone(),
        (DriverKind::Antigravity, _) => ANTIGRAVITY.clone(),
        (DriverKind::Codex, false) => OPENAI.clone(),
        (DriverKind::Codex, true) => OPENAI_DARK.clone(),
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
