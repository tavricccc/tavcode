//! Live updates from a bundle folder on the development computer.
//!
//! Everything runs over one WebSocket. The device sends `hello`; the server answers with the
//! newest revision and again after every valid save. The device asks for the contents it is
//! missing by hash, receives each as one binary message, and reports how it went. Because the
//! server always sends the newest state first, a reconnecting device never replays old changes.

mod client;
#[cfg(feature = "cli")]
mod server;

pub use client::DevTarget;
#[cfg(feature = "cli")]
pub use server::{DevEvent, DevServer, ServerOptions};

use crate::error::Diagnostic;
use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

const PROTOCOL: u32 = 1;
/// Longer than this without a word means the other side is gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(40);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ToDevice {
    /// The newest valid bundle.
    Revision { revision: u64, manifest: Manifest },
    /// The files on disk are broken, so the revision stays. Empty once they are fixed.
    Problems { problems: Vec<Diagnostic> },
    /// The server will not talk to this device.
    Refused { reason: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ToServer {
    Hello { protocol: u32, name: String, runtime: semver::Version, pairing_code: Option<String> },
    Need { hashes: Vec<String> },
    Applied { revision: u64 },
    Failed { revision: u64, problems: Vec<Diagnostic> },
}

fn text<T: Serialize>(message: &T) -> tokio_tungstenite::tungstenite::Message {
    let text = serde_json::to_string(message).expect("messages are plain data");
    tokio_tungstenite::tungstenite::Message::text(text)
}

/// Room for the largest single file.
fn limits() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(20 << 20)).max_frame_size(Some(20 << 20))
}
