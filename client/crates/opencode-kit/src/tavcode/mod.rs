//! The connection to the tavcode daemon: its conversations, events and answers in the terms of
//! this interface. Everything the app reads from or sends to a daemon goes through here.

mod catalog;
pub mod link;
mod live;
mod media;
mod pending;
mod prompt;
mod rows;
mod session;
mod tools;

#[cfg(test)]
mod tests;

pub use link::{Link, ensure_local_daemon, stop_local_daemon};
pub use pending::SECRET_KIND;
