use objc2::MainThreadOnly;
use objc2_ui_kit::{
    UIImpactFeedbackGenerator, UIImpactFeedbackStyle, UINotificationFeedbackGenerator,
    UINotificationFeedbackType, UISelectionFeedbackGenerator,
};

use crate::{Result, presentation::main_thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Haptic {
    Light,
    Medium,
    Heavy,
    Soft,
    Rigid,
    Selection,
    Success,
    Warning,
    Error,
}

/// Does nothing on iPad and other devices without a haptic engine.
pub fn play(haptic: Haptic) -> Result<()> {
    let mtm = main_thread()?;
    #[allow(deprecated)] // The view-based initializers need iOS 17.5.
    let impact = |style| {
        UIImpactFeedbackGenerator::initWithStyle(UIImpactFeedbackGenerator::alloc(mtm), style)
            .impactOccurred()
    };
    let notify = |kind| UINotificationFeedbackGenerator::new(mtm).notificationOccurred(kind);
    match haptic {
        Haptic::Light => impact(UIImpactFeedbackStyle::Light),
        Haptic::Medium => impact(UIImpactFeedbackStyle::Medium),
        Haptic::Heavy => impact(UIImpactFeedbackStyle::Heavy),
        Haptic::Soft => impact(UIImpactFeedbackStyle::Soft),
        Haptic::Rigid => impact(UIImpactFeedbackStyle::Rigid),
        Haptic::Selection => UISelectionFeedbackGenerator::new(mtm).selectionChanged(),
        Haptic::Success => notify(UINotificationFeedbackType::Success),
        Haptic::Warning => notify(UINotificationFeedbackType::Warning),
        Haptic::Error => notify(UINotificationFeedbackType::Error),
    }
    Ok(())
}
