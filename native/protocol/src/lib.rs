//! What the daemon and its clients share: the data they send each other, and how they read the file
//! paths an agent writes.

pub mod file_paths;
pub mod project_paths;
mod types;

pub use types::*;

pub const DEFAULT_DAEMON_PORT: u16 = 4380;
