//! Dynamic interface bundles for tavcode: what they may contain, how they are checked, and how
//! they reach a running app. This crate does not depend on GPUI; the app turns the values of a
//! [`UiSnapshot`] into elements. `README.md` shows the calls an app makes.

mod components;
#[cfg(feature = "dev-client")]
pub mod dev;
mod error;
mod files;
mod json;
#[cfg(test)]
mod tests;
mod layouts;
mod manifest;
mod pack;
mod page;
mod runtime;
mod snapshot;
mod store;
mod text;
mod tokens;

pub use components::*;
pub use error::{Diagnostic, UiError};
pub use files::{BundleFiles, BundleMeta, RuntimeRange, SCHEMA_VERSION};
pub use layouts::*;
pub use manifest::{Manifest, ManifestFile, ReleaseKey, RuntimeInfo, TrustedKey};
pub use pack::pack;
pub use page::*;
pub use runtime::{DevStatus, Fetcher, UiConfig, UiRuntime, UiSource, UiState, UpdateCheck};
pub use snapshot::{UiSnapshot, schemas};
pub use text::*;
pub use tokens::*;

/// Public keys official bundles are signed with, as printed by `tavcode-ui keygen`. Add the new
/// key here and ship it in an app release before signing with it alone.
const RELEASE_KEYS: &[&str] = &[];

pub fn release_keys() -> Vec<TrustedKey> {
    RELEASE_KEYS.iter().copied()
        .chain(option_env!("TAVCODE_UI_RELEASE_KEYS").unwrap_or("").split_whitespace())
        .filter_map(|key| match TrustedKey::from_hex(key) {
            Ok(key) => Some(key),
            Err(error) => {
                eprintln!("忽略無效的介面公鑰：{error}");
                None
            }
        })
        .collect()
}
