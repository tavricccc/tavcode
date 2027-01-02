//! Sizes, colors, motion, arrangement and fixed text of the interface, read from the JSON files of
//! this crate and compiled into the program. It does not depend on GPUI.

mod components;
mod layouts;
mod load;
mod text;
mod tokens;

pub use components::*;
pub use layouts::*;
pub use load::{Design, design};
pub use text::*;
pub use tokens::*;
