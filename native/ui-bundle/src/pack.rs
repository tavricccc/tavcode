use crate::error::UiError;
use crate::files::{BundleFiles, sha256};
use crate::manifest::{Envelope, Manifest, ReleaseKey, RuntimeInfo};
use crate::snapshot::compile;
use std::path::Path;

/// Checks and signs a bundle, and writes the files a static web site needs: `manifest.json` and
/// `objects/`. `out` must not exist or be empty.
pub fn pack(files: &BundleFiles, keys: &[ReleaseKey], out: &Path) -> Result<Manifest, UiError> {
    if keys.is_empty() {
        return Err(UiError::Config("至少需要一把簽章金鑰".into()));
    }
    if out.exists() && std::fs::read_dir(out)?.next().is_some() {
        return Err(UiError::Config(format!("輸出資料夾 {} 不是空的", out.display())));
    }
    let (_, capabilities) = compile(files)?;
    let manifest = Manifest::describe(files, &capabilities);
    manifest.check(&RuntimeInfo::current())?;

    std::fs::create_dir_all(out.join("objects"))?;
    for bytes in files.files.values() {
        std::fs::write(out.join("objects").join(sha256(bytes)), bytes)?;
    }
    let envelope = Envelope::sign(&manifest, keys).to_bytes();
    // The same check every device makes.
    let trusted: Vec<_> = keys.iter().map(ReleaseKey::public).collect();
    Envelope::open(&envelope, &trusted)?;
    std::fs::write(out.join("manifest.json"), envelope)?;
    Ok(manifest)
}
