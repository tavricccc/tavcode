//! The connection to the tavcode daemon: its conversations, events and answers in the terms of
//! this interface. Everything the app reads from or sends to a daemon goes through here.

mod catalog;
mod live;
mod media;
mod pending;
mod rows;
mod session;
mod tools;

#[cfg(test)]
mod tests;

pub use pending::SECRET_KIND;
