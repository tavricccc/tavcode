//! Clawd, a small companion that shows what the agents are doing.
//!
//! Lives on top of the active conversation or draft composer (`PetMode::InApp`, default), or in a
//! transparent, always-on-top, non-focus-stealing floating window (`PetMode::Desktop`).

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
pub mod desktop;
pub mod host;
pub mod mind;
pub mod scenes;
pub mod stage;
pub mod view;

pub use host::{PET_WAKE_KEY, PetHost};
pub use mind::{Body, Job, Mind, Mood, Shown};
pub use scenes::{Act, Scene, Scenes, unit, unit_fit};
pub use stage::{
    BODY, CANVAS_ROOM, DragOutcome, MARGIN, PetMode, PetPreferences, PetState, Place, Point2,
    REACH, Rect, SLOP, SNAP, Spot, Stage, UNIT, UNIT_PHONE, curve, dropped, is_far,
    supports_desktop_pet, target,
};
pub use view::{in_app_layer, poll};
