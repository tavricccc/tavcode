//! Attachments the daemon keeps. A prompt only names them, and their bytes are read when a
//! picture is drawn.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use twox_hash::XxHash3_64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub thread: String,
    pub event: String,
    pub path: String,
}

static SOURCES: LazyLock<Mutex<HashMap<String, Source>>> = LazyLock::new(Default::default);

/// The `media:` reference the timeline resolves later. The same file always has the same one.
pub(super) fn reference(thread: &str, event: &str, path: &str) -> String {
    let key = format!("{thread}\0{event}\0{path}");
    let hash: String = (0..4).map(|seed| format!("{:016x}", XxHash3_64::oneshot_with_seed(seed, key.as_bytes()))).collect();
    let uri = format!("media:{hash}");
    let source = Source { thread: thread.into(), event: event.into(), path: path.into() };
    SOURCES.lock().unwrap_or_else(PoisonError::into_inner).insert(hash, source);
    uri
}

pub(super) fn source(hash: &str) -> Option<Source> {
    SOURCES.lock().unwrap_or_else(PoisonError::into_inner).get(hash).cloned()
}

#[test]
fn a_reference_leads_back_to_its_file() {
    let uri = reference("t", "e", "a.png");
    assert_eq!(uri, reference("t", "e", "a.png"));
    assert_ne!(uri, reference("t", "e", "b.png"));
    let hash = crate::model::media_hash(&uri).unwrap();
    assert_eq!(source(hash), Some(Source { thread: "t".into(), event: "e".into(), path: "a.png".into() }));
}
