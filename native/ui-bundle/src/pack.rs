use crate::error::UiError;
use crate::files::{BundleFiles, sha256};
use crate::manifest::{Envelope, Manifest, ReleaseKey, RuntimeInfo, TrustedKey};
use crate::snapshot::compile;
use std::path::Path;

/// Checks and signs a bundle, and writes the files a static web site needs: `manifest.json` and
/// `objects/`. `out` must not exist or be empty.
pub fn pack(files: &BundleFiles, keys: &[ReleaseKey], out: &Path) -> Result<Manifest, UiError> {
    let trusted: Vec<_> = keys.iter().map(ReleaseKey::public).collect();
    assemble(files, &sign(files, keys)?, &trusted, out)
}

/// Checks and signs a bundle. The result is its `manifest.json`, the only file that needs a key.
pub fn sign(files: &BundleFiles, keys: &[ReleaseKey]) -> Result<Vec<u8>, UiError> {
    if keys.is_empty() {
        return Err(UiError::Config("至少需要一把簽章金鑰".into()));
    }
    Ok(Envelope::sign(&describe(files)?, keys).to_bytes())
}

/// Writes what [`pack`] does from a `manifest.json` signed elsewhere, so the computer that builds
/// the program needs no key. The signature has to be for exactly these files.
pub fn assemble(files: &BundleFiles, signed: &[u8], trusted: &[TrustedKey], out: &Path) -> Result<Manifest, UiError> {
    if out.exists() && std::fs::read_dir(out)?.next().is_some() {
        return Err(UiError::Config(format!("輸出資料夾 {} 不是空的", out.display())));
    }
    // The same check every device makes.
    let manifest = Envelope::open(signed, trusted)?;
    if manifest != describe(files)? {
        return Err(UiError::Config("簽章不是給目前的介面內容，請重新簽章".into()));
    }

    std::fs::create_dir_all(out.join("objects"))?;
    for bytes in files.files.values() {
        std::fs::write(out.join("objects").join(sha256(bytes)), bytes)?;
    }
    std::fs::write(out.join("manifest.json"), signed)?;
    Ok(manifest)
}

fn describe(files: &BundleFiles) -> Result<Manifest, UiError> {
    let (_, capabilities) = compile(files)?;
    let manifest = Manifest::describe(files, &capabilities);
    manifest.check(&RuntimeInfo::current())?;
    Ok(manifest)
}
