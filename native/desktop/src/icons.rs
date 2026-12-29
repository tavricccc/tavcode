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

pub fn composer_mascot_image(dark: bool) -> std::sync::Arc<gpui::Image> {
    use std::sync::{Arc, OnceLock};
    static LIGHT: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    static DARK: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    if dark {
        DARK.get_or_init(|| {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                icon_bytes("icons/mascot-dark.svg").unwrap_or_default().to_vec(),
            ))
        })
        .clone()
    } else {
        LIGHT
            .get_or_init(|| {
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Svg,
                    icon_bytes("icons/mascot-light.svg").unwrap_or_default().to_vec(),
                ))
            })
            .clone()
    }
}
