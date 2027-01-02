//! Object-safe host boundary for `opencode-feature-pet`.

use opencode_kernel::AppEnv;
use rune::WakeKey;

use crate::mind::Mood;
use crate::stage::{PetMode, PetState};

/// Stable keyed wake token for Clawd animation frames inside a main window.
pub const PET_WAKE_KEY: WakeKey = WakeKey::new(0x5045_545f_5741_4b45);

/// Object-safe host interface implemented by `apps/desktop` (`App`).
///
/// The feature crate reads conversation execution mood and typing activity exclusively through
/// this trait without reaching into the connection layer or session transport.
pub trait PetHost: AppEnv {
    fn pet_state(&self) -> &PetState;
    fn pet_state_mut(&mut self) -> &mut PetState;

    /// Configured pet mode from Settings › Appearance.
    fn pet_mode(&self) -> PetMode;

    /// Whether this window is a main application window (false for Settings / auxiliary / headless).
    fn pet_is_main_window(&self) -> bool;

    /// Whether an in-app conversation or draft composer is currently visible in this window.
    fn pet_can_show_in_app(&self) -> bool;

    /// Active conversation id (`None` on a new-session draft).
    fn pet_active_subject(&self) -> Option<&str>;

    /// Execution mood of the active conversation in this window.
    fn pet_active_mood(&self) -> Mood;

    /// Aggregated execution mood across all conversations (most urgent first), for Desktop mode.
    fn pet_overall_mood(&self) -> Mood;

    /// Monotonic counter / text length that changes whenever the user types in the composer.
    fn pet_typing_activity(&self) -> usize;

    /// Whether the viewport is narrow/phone-sized (enables side perches and smaller sprite scale).
    fn pet_narrow(&self) -> bool;

    /// Whether this window currently has OS focus (resting animations pause while unfocused).
    fn pet_window_focused(&self) -> bool;

    /// Reads persisted pet placement (`opencode.global.dat` / `"rune.pet"`).
    fn pet_storage_read(&self) -> Option<serde_json::Value>;

    /// Writes persisted pet placement (`opencode.global.dat` / `"rune.pet"`).
    fn pet_storage_write(&mut self, value: &serde_json::Value);

    /// Brings the main application window to the front (double-tap or waiting tap on Desktop pet).
    fn pet_show_main_window(&mut self);

    /// Connected displays captured at launch, used for initial Desktop pet window placement.
    #[cfg(not(target_arch = "wasm32"))]
    fn pet_displays(&self) -> Vec<rune::Display> {
        Vec::new()
    }
}

const _: Option<&dyn PetHost> = None;
