//! Installed bundles on disk.
//!
//! ```text
//! <data_dir>/state.json          which bundle is active, waiting or failed
//! <data_dir>/manifests/<n>.json  signed manifests by revision
//! <data_dir>/objects/<sha256>    file contents
//! ```
//!
//! Only `state.json` decides what is active, and it is replaced in one step, so an interrupted
//! update leaves the previous interface untouched.

use crate::error::UiError;
use crate::files::{BundleFiles, sha256};
use crate::manifest::{Envelope, Manifest, TrustedKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BundleRef {
    pub revision: u64,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Active {
    #[serde(flatten)]
    pub bundle: BundleRef,
    /// It has been on screen at least once.
    pub confirmed: bool,
    /// Starts since it became active, until it is confirmed.
    pub launches: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Failed {
    pub digest: String,
    /// Another runtime may well be able to show it.
    pub runtime: semver::Version,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    /// The newest release ever accepted. It only goes up, also when the device itself goes back
    /// to an older bundle, so a local rollback never opens the door to an old download.
    pub highest: Option<BundleRef>,
    pub active: Option<Active>,
    /// The last confirmed bundle before `active`.
    pub previous: Option<BundleRef>,
    /// Downloaded and checked, but not shown yet.
    pub pending: Option<BundleRef>,
    pub failed: Option<Failed>,
}

pub(crate) struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The saved state, and what went wrong if it could not be read.
    pub fn read_state(&self) -> (State, Option<UiError>) {
        match std::fs::read(self.dir.join("state.json")) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(state) => (state, None),
                Err(e) => (State::default(), Some(UiError::Config(format!("更新紀錄已損壞（{e}），改用內建介面")))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (State::default(), None),
            Err(e) => (State::default(), Some(e.into())),
        }
    }

    pub fn write_state(&self, state: &State) -> Result<(), UiError> {
        write_atomic(&self.dir.join("state.json"), &serde_json::to_vec_pretty(state).expect("state is plain data"))
    }

    pub fn write_manifest(&self, revision: u64, envelope: &[u8]) -> Result<(), UiError> {
        write_atomic(&self.manifest_path(revision), envelope)
    }

    /// Reads an installed bundle and checks it as if it had just been downloaded.
    pub fn load(&self, bundle: &BundleRef, trusted: &[TrustedKey]) -> Result<BundleFiles, UiError> {
        let manifest = Envelope::open(&std::fs::read(self.manifest_path(bundle.revision))?, trusted)?;
        if manifest.digest() != bundle.digest {
            return Err(UiError::Integrity("manifest.json".into()));
        }
        self.assemble(&manifest)
    }

    pub fn assemble(&self, manifest: &Manifest) -> Result<BundleFiles, UiError> {
        let read = |hash: &str, path: &str| self.object(hash).ok_or_else(|| UiError::Integrity(path.to_owned()));
        let files = manifest.files.iter().map(|f| Ok((f.path.clone(), read(&f.sha256, &f.path)?)));
        Ok(BundleFiles { meta: manifest.meta(), files: files.collect::<Result<_, UiError>>()? })
    }

    /// The content with this hash, if it is here and intact. A damaged copy is removed so that the
    /// next update downloads it again.
    pub fn object(&self, hash: &str) -> Option<Arc<[u8]>> {
        let path = self.object_path(hash);
        let bytes = std::fs::read(&path).ok()?;
        if sha256(&bytes) != hash {
            let _ = std::fs::remove_file(path);
            return None;
        }
        Some(bytes.into())
    }

    pub fn write_object(&self, hash: &str, bytes: &[u8]) -> Result<(), UiError> {
        write_atomic(&self.object_path(hash), bytes)
    }

    /// Deletes everything no remaining bundle needs. Failures only cost disk space.
    pub fn clean(&self, state: &State, trusted: &[TrustedKey]) {
        let kept: Vec<_> = [state.active.as_ref().map(|a| &a.bundle), state.previous.as_ref(), state.pending.as_ref()]
            .into_iter()
            .flatten()
            .collect();
        let mut names = BTreeSet::new();
        for bundle in kept {
            let path = self.manifest_path(bundle.revision);
            let manifest = std::fs::read(&path).map_err(UiError::from).and_then(|b| Envelope::open(&b, trusted));
            let Ok(manifest) = manifest else { return };
            names.extend(manifest.files.into_iter().map(|f| f.sha256));
            names.insert(format!("{}.json", bundle.revision));
        }
        for folder in ["objects", "manifests"] {
            for entry in std::fs::read_dir(self.dir.join(folder)).into_iter().flatten().flatten() {
                if !names.contains(&*entry.file_name().to_string_lossy()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    fn manifest_path(&self, revision: u64) -> PathBuf {
        self.dir.join("manifests").join(format!("{revision}.json"))
    }

    fn object_path(&self, hash: &str) -> PathBuf {
        self.dir.join("objects").join(hash)
    }
}

/// The file has either its old content or all of the new one, whenever the power goes out.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), UiError> {
    std::fs::create_dir_all(path.parent().expect("store paths have a folder"))?;
    let temporary = path.with_extension("new");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(())
}
