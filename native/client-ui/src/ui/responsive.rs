//! What changes with the width of the window. Sizes come from the UI bundle; this only decides
//! which panels lie on top of the conversation.

use tavcode_ui_bundle::SizeClass;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResponsiveSpec {
    pub class: SizeClass,
    /// The conversation list and the side panel cover the conversation instead of sitting beside it.
    pub overlay: bool,
}

impl From<SizeClass> for ResponsiveSpec {
    fn from(class: SizeClass) -> Self {
        Self { class, overlay: matches!(class, SizeClass::Compact | SizeClass::Medium) }
    }
}

/// Window sizes to try the phone and tablet layouts with during development.
#[cfg(feature = "dev-client")]
pub const PREVIEW_SIZES: [(&str, f32, f32); 4] = [
    ("iPhone", 393.0, 852.0),
    ("iPad 直向", 820.0, 1180.0),
    ("iPad 橫向", 1180.0, 820.0),
    ("桌面", 1360.0, 900.0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_and_upright_tablets_cover_the_conversation() {
        let breakpoints = &tavcode_ui_bundle::UiSnapshot::builtin().tokens.breakpoints;
        let at = |width| ResponsiveSpec::from(breakpoints.size_class(width));
        assert_eq!((at(393.0).class, at(393.0).overlay), (SizeClass::Compact, true));
        assert_eq!((at(820.0).class, at(820.0).overlay), (SizeClass::Medium, true));
        assert_eq!((at(1100.0).class, at(1100.0).overlay), (SizeClass::Expanded, false));
        assert_eq!((at(1366.0).class, at(1366.0).overlay), (SizeClass::Wide, false));
    }
}
