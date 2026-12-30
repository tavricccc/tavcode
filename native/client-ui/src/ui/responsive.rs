//! Four-tier responsive layout system (Compact / Medium / Expanded / Wide)
//! plus dev viewport preview presets for testing phone and iPad layouts cleanly.

/// Four responsive layout classes shared across iPhone, iPad, and desktop windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewportClass {
    /// `< 600px` (iPhone portrait / narrow split): single pane, overlay sidebar & drawer, full-screen modals.
    Compact,
    /// `600px..840px` (iPad portrait / medium split): single pane, overlay sidebar, 44px touch targets.
    Medium,
    /// `840px..1180px` (iPad landscape / compact desktop): collapsible persistent sidebar, up to 2 panes.
    Expanded,
    /// `>= 1180px` (desktop / iPad Pro landscape): persistent sidebar, up to 4 panes, side-by-side drawer.
    Wide,
}

/// Layout metrics and structural behavior derived from a [`ViewportClass`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResponsiveSpec {
    pub class: ViewportClass,
    pub sidebar_overlay: bool,
    pub drawer_overlay: bool,
    pub full_screen_modal: bool,
    pub max_panes: usize,
    pub min_touch_target: f32,
    pub content_horizontal_padding: f32,
    pub sidebar_width: f32,
}

impl ViewportClass {
    pub fn from_width(width: f32) -> Self {
        if width < 600.0 {
            Self::Compact
        } else if width < 840.0 {
            Self::Medium
        } else if width < 1180.0 {
            Self::Expanded
        } else {
            Self::Wide
        }
    }

    pub fn spec(self) -> ResponsiveSpec {
        match self {
            Self::Compact => ResponsiveSpec {
                class: self,
                sidebar_overlay: true,
                drawer_overlay: true,
                full_screen_modal: true,
                max_panes: 1,
                min_touch_target: 44.0,
                content_horizontal_padding: 12.0,
                sidebar_width: 280.0,
            },
            Self::Medium => ResponsiveSpec {
                class: self,
                sidebar_overlay: true,
                drawer_overlay: true,
                full_screen_modal: false,
                max_panes: 1,
                min_touch_target: 44.0,
                content_horizontal_padding: 18.0,
                sidebar_width: 288.0,
            },
            Self::Expanded => ResponsiveSpec {
                class: self,
                sidebar_overlay: false,
                drawer_overlay: false,
                full_screen_modal: false,
                max_panes: 2,
                min_touch_target: 36.0,
                content_horizontal_padding: 24.0,
                sidebar_width: 260.0,
            },
            Self::Wide => ResponsiveSpec {
                class: self,
                sidebar_overlay: false,
                drawer_overlay: false,
                full_screen_modal: false,
                max_panes: 4,
                min_touch_target: 30.0,
                content_horizontal_padding: 27.0,
                sidebar_width: 268.0,
            },
        }
    }

    pub fn size_class(self) -> tavcode_ui_bundle::SizeClass {
        use tavcode_ui_bundle::SizeClass;
        match self {
            Self::Compact => SizeClass::Compact,
            Self::Medium => SizeClass::Medium,
            Self::Expanded => SizeClass::Expanded,
            Self::Wide => SizeClass::Wide,
        }
    }

    pub fn is_mobile(self) -> bool {
        matches!(self, Self::Compact | Self::Medium)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Medium => "Medium",
            Self::Expanded => "Expanded",
            Self::Wide => "Wide",
        }
    }
}

/// Optional viewport preview override for developing & verifying phone/iPad layouts
/// inside the desktop app without opening separate windows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DevViewportPreset {
    #[default]
    Native,
    IPhone17,
    IPadPortrait,
    IPadLandscape,
    Desktop,
}

impl DevViewportPreset {
    pub const ALL: [Self; 5] = [
        Self::Native,
        Self::IPhone17,
        Self::IPadPortrait,
        Self::IPadLandscape,
        Self::Desktop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "原生視窗",
            Self::IPhone17 => "iPhone (393×852)",
            Self::IPadPortrait => "iPad 直向 (820×1180)",
            Self::IPadLandscape => "iPad 橫向 (1180×820)",
            Self::Desktop => "桌面 (1360×900)",
        }
    }

    /// Returns `(width, height)` in logical pixels when a preview preset is active.
    pub fn dimensions(self) -> Option<(f32, f32)> {
        match self {
            Self::Native => None,
            Self::IPhone17 => Some((393.0, 852.0)),
            Self::IPadPortrait => Some((820.0, 1180.0)),
            Self::IPadLandscape => Some((1180.0, 820.0)),
            Self::Desktop => Some((1360.0, 900.0)),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Native => Self::IPhone17,
            Self::IPhone17 => Self::IPadPortrait,
            Self::IPadPortrait => Self::IPadLandscape,
            Self::IPadLandscape => Self::Desktop,
            Self::Desktop => Self::Native,
        }
    }
}

/// Computes the effective layout width after applying any active dev viewport preview preset.
pub fn effective_viewport_width(window_width: f32, preset: DevViewportPreset) -> f32 {
    match preset.dimensions() {
        Some((w, _)) => w.min(window_width.max(320.0)),
        None => window_width,
    }
}

/// Computes the effective [`ResponsiveSpec`] for a window width and optional dev preview preset.
pub fn resolve_responsive(window_width: f32, preset: DevViewportPreset) -> ResponsiveSpec {
    let width = effective_viewport_width(window_width, preset);
    ViewportClass::from_width(width).spec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_four_responsive_tiers() {
        assert_eq!(ViewportClass::from_width(393.0), ViewportClass::Compact);
        assert_eq!(ViewportClass::from_width(599.0), ViewportClass::Compact);
        assert_eq!(ViewportClass::from_width(600.0), ViewportClass::Medium);
        assert_eq!(ViewportClass::from_width(820.0), ViewportClass::Medium);
        assert_eq!(ViewportClass::from_width(840.0), ViewportClass::Expanded);
        assert_eq!(ViewportClass::from_width(1100.0), ViewportClass::Expanded);
        assert_eq!(ViewportClass::from_width(1180.0), ViewportClass::Wide);
        assert_eq!(ViewportClass::from_width(1440.0), ViewportClass::Wide);
    }

    #[test]
    fn compact_and_medium_use_overlay_navigation_and_touch_targets() {
        let compact = ViewportClass::Compact.spec();
        assert!(compact.sidebar_overlay);
        assert!(compact.drawer_overlay);
        assert!(compact.full_screen_modal);
        assert_eq!(compact.max_panes, 1);
        assert!(compact.min_touch_target >= 44.0);

        let medium = ViewportClass::Medium.spec();
        assert!(medium.sidebar_overlay);
        assert!(!medium.full_screen_modal);
        assert_eq!(medium.max_panes, 1);
        assert!(medium.min_touch_target >= 44.0);

        let expanded = ViewportClass::Expanded.spec();
        assert!(!expanded.sidebar_overlay);
        assert_eq!(expanded.max_panes, 2);

        let wide = ViewportClass::Wide.spec();
        assert!(!wide.sidebar_overlay);
        assert_eq!(wide.max_panes, 4);
    }

    #[test]
    fn dev_viewport_presets_override_effective_layout_class() {
        assert_eq!(
            resolve_responsive(1440.0, DevViewportPreset::IPhone17).class,
            ViewportClass::Compact
        );
        assert_eq!(
            resolve_responsive(1440.0, DevViewportPreset::IPadPortrait).class,
            ViewportClass::Medium
        );
        assert_eq!(
            resolve_responsive(1440.0, DevViewportPreset::IPadLandscape).class,
            ViewportClass::Wide
        );
        assert_eq!(
            resolve_responsive(1440.0, DevViewportPreset::Native).class,
            ViewportClass::Wide
        );
    }
}
