//! Bundled local office-engine lookup and integrity verification.
//!
//! Resolves the `opencode-office-engine` sidecar binary from beside the app executable (or from
//! an explicit local `file:` path set via `OPENCODE_OFFICE_ENGINE_SOURCE`) and verifies it
//! against `OPENCODE_OFFICE_ENGINE_TRUST` (`sha256:...`, `local`, or `publisher:...`) before
//! launching. Never contacts any remote host.

#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Component, Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use net_trust::sidecar::SidecarTrust as Trust;
#[cfg(not(target_arch = "wasm32"))]
use net_trust::sidecar::{is_plain_file, is_reparse_or_symlink, local_file_url_path};
#[cfg(not(target_arch = "wasm32"))]
use rune_sha::Sha256;

#[cfg(not(target_arch = "wasm32"))]
use super::installer::{
    Distrust, ENGINE_BIN_REL, ENGINE_BUNDLE_NAME, Fault, Installed, dev_override,
};

#[cfg(target_os = "macos")]
const DEFAULT_SOURCE: &str = "file:OpenCode Office Engine.app/Contents/MacOS/opencode-office-engine";
#[cfg(windows)]
const DEFAULT_SOURCE: &str = "file:OpenCode Office Engine/opencode-office-engine.exe";
#[cfg(not(any(windows, target_os = "macos")))]
const DEFAULT_SOURCE: &str = "file:OpenCode Office Engine/opencode-office-engine";

/// Local `file:` path to the bundled office engine, resolved relative to the app executable's
/// directory unless absolute (`OPENCODE_OFFICE_ENGINE_SOURCE`, set when the app is built).
pub const SOURCE: &str = match option_env!("OPENCODE_OFFICE_ENGINE_SOURCE") {
    Some(s) => s,
    None => DEFAULT_SOURCE,
};

/// Integrity rule for the bundled office engine (`OPENCODE_OFFICE_ENGINE_TRUST`, set at build time):
/// - `sha256:<hex>[,<hex>...]`: the engine binary's SHA-256 must match one of these digests.
/// - `publisher:<name>`: the engine binary/bundle is signed by `<name>`.
/// - `local`: any plain local binary at the configured `file:` path (dev builds).
pub const TRUST: &str = match option_env!("OPENCODE_OFFICE_ENGINE_TRUST") {
    Some(t) => t,
    None => DEV_TRUST,
};

#[cfg(debug_assertions)]
const DEV_TRUST: &str = "local";
#[cfg(not(debug_assertions))]
const DEV_TRUST: &str = "";

fn inputs() -> (String, String) {
    #[cfg(not(target_arch = "wasm32"))]
    let runtime = net_trust::sidecar::debug_env_string;
    #[cfg(target_arch = "wasm32")]
    let runtime = |_: &str| None::<String>;
    (
        runtime("OPENCODE_OFFICE_ENGINE_SOURCE").unwrap_or_else(|| SOURCE.to_owned()),
        runtime("OPENCODE_OFFICE_ENGINE_TRUST").unwrap_or_else(|| TRUST.to_owned()),
    )
}

/// Whether this build has both a local `file:` source and a valid trust rule configured.
pub fn configured() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (source, trust) = inputs();
        is_file_source(source.trim()) && Trust::parse(&trust).is_some()
    }
}

/// The configured local source path (for diagnostics and `--office-check`).
pub fn source_url() -> String {
    inputs().0
}

#[cfg(not(target_arch = "wasm32"))]
fn is_file_source(source: &str) -> bool {
    source.len() > 5 && source.as_bytes()[..5].eq_ignore_ascii_case(b"file:")
}

/// Resolves a `file:` source against `exe_dir`. Rejects any non-`file:` URL and rejects parent
/// directory traversal (`..`) in relative paths.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_source_path(source: &str, exe_dir: Option<&Path>) -> Result<PathBuf, Fault> {
    let source = source.trim();
    if source.is_empty() {
        return Err(Fault::NotBundled);
    }
    if !is_file_source(source) {
        return Err(Fault::Untrusted(Distrust::Rule));
    }
    let after_scheme = &source[5..];
    if after_scheme.starts_with("//") || after_scheme.starts_with('/') {
        let abs = local_file_url_path(source).ok_or(Fault::Untrusted(Distrust::Rule))?;
        if abs.as_os_str().is_empty() {
            return Err(Fault::NotBundled);
        }
        return Ok(abs);
    }
    let rel = Path::new(after_scheme);
    if rel.as_os_str().is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir))
    {
        return Err(Fault::Untrusted(Distrust::Rule));
    }
    let base = exe_dir.ok_or(Fault::NotBundled)?;
    Ok(base.join(rel))
}

#[cfg(not(target_arch = "wasm32"))]
fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Resolves the bundled engine binary path without hashing (fast presence check).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn bundled_bin() -> Option<PathBuf> {
    let (source, _) = inputs();
    let exe_dir = current_exe_dir();
    let path = resolve_source_path(&source, exe_dir.as_deref()).ok()?;
    is_plain_file(&path).then_some(path)
}

/// Resolves the bundled engine binary and verifies it against the configured trust rule.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_and_verify() -> Result<Installed, Fault> {
    if let Some(bin) = dev_override("OPENCODE_OFFICE_ENGINE_BIN")
        .map(PathBuf::from)
        .filter(|p| is_plain_file(p))
    {
        return Ok(Installed { bin });
    }
    let (source, trust_raw) = inputs();
    let exe_dir = current_exe_dir();
    resolve_and_verify_with(&source, &trust_raw, exe_dir.as_deref())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_and_verify_with(
    source: &str,
    trust_raw: &str,
    exe_dir: Option<&Path>,
) -> Result<Installed, Fault> {
    let trust = Trust::parse(trust_raw).ok_or(Fault::Untrusted(Distrust::Rule))?;
    let bin = resolve_source_path(source, exe_dir)?;
    verify_binary(&bin, &trust)?;
    Ok(Installed { bin })
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_binary(bin: &Path, trust: &Trust) -> Result<(), Fault> {
    if is_reparse_or_symlink(bin) {
        return Err(Fault::Untrusted(Distrust::Rule));
    }
    if let Some(parent) = bin.parent()
        && is_reparse_or_symlink(parent)
    {
        return Err(Fault::Untrusted(Distrust::Rule));
    }
    if !bin.is_file() {
        return Err(Fault::NotBundled);
    }
    match trust {
        Trust::Local => Ok(()),
        Trust::Sha256(allowed) => {
            let digest = file_sha256(bin)?;
            if allowed.iter().any(|h| h == &digest) {
                Ok(())
            } else {
                Err(Fault::Corrupt)
            }
        }
        Trust::Publisher(_) => {
            let bundle = bundle_dir_for(bin);
            super::trust::verify_bundle(trust, bundle)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn bundle_dir_for(bin: &Path) -> &Path {
    // Walk up past `ENGINE_BIN_REL` components to the bundle folder when present.
    let rel_depth = Path::new(ENGINE_BIN_REL).components().count();
    let mut cur = bin;
    for _ in 0..rel_depth {
        let Some(parent) = cur.parent() else { break };
        cur = parent;
    }
    if cur.file_name().and_then(|n| n.to_str()) == Some(ENGINE_BUNDLE_NAME) {
        cur
    } else {
        bin.parent().unwrap_or(bin)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file_sha256(path: &Path) -> Result<String, Fault> {
    let mut file = File::open(path).map_err(|_| Fault::NotBundled)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| Fault::Launch(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(rune_sha::hex_lower(&hasher.finalize()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::expect_used)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tavcode-office-test-{label}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn rejects_remote_http_and_https_sources() {
        let dir = Path::new("C:/app");
        assert_eq!(
            resolve_source_path("https://opencode.ai/update/api/latest/office-engine/opencode", Some(dir)),
            Err(Fault::Untrusted(Distrust::Rule))
        );
        assert_eq!(
            resolve_source_path("http://127.0.0.1:47982/index.json", Some(dir)),
            Err(Fault::Untrusted(Distrust::Rule))
        );
        assert_eq!(resolve_source_path("", Some(dir)), Err(Fault::NotBundled));
    }

    #[test]
    fn rejects_path_traversal_in_relative_file_source() {
        let dir = Path::new("C:/app");
        assert_eq!(
            resolve_source_path("file:../other/opencode-office-engine.exe", Some(dir)),
            Err(Fault::Untrusted(Distrust::Rule))
        );
        assert_eq!(
            resolve_source_path("file:OpenCode Office Engine/../../evil.exe", Some(dir)),
            Err(Fault::Untrusted(Distrust::Rule))
        );
    }

    #[test]
    fn resolves_relative_file_source_beside_exe_dir() {
        let base = PathBuf::from("C:/tavcode");
        let resolved = resolve_source_path("file:OpenCode Office Engine/opencode-office-engine.exe", Some(&base))
            .expect("relative file source should resolve");
        assert_eq!(resolved, base.join("OpenCode Office Engine/opencode-office-engine.exe"));
        assert_eq!(resolve_source_path("file:OpenCode Office Engine/opencode-office-engine.exe", None), Err(Fault::NotBundled));
    }

    #[test]
    fn verifies_sha256_integrity_match_and_mismatch() {
        let root = temp_dir("sha256");
        let bundle = root.join("OpenCode Office Engine");
        std::fs::create_dir_all(&bundle).expect("create bundle dir");
        let bin = bundle.join("opencode-office-engine.exe");
        let payload = b"fake-office-engine-binary-bytes";
        std::fs::write(&bin, payload).expect("write fake binary");

        let expected = rune_sha::hex_lower(&Sha256::digest(payload));
        let trust_ok = format!("sha256:{expected}");
        let found = resolve_and_verify_with(
            "file:OpenCode Office Engine/opencode-office-engine.exe",
            &trust_ok,
            Some(&root),
        )
        .expect("matching sha256 must pass");
        assert_eq!(found.bin, bin);

        let wrong_hash = "0".repeat(64);
        let err = resolve_and_verify_with(
            "file:OpenCode Office Engine/opencode-office-engine.exe",
            &format!("sha256:{wrong_hash}"),
            Some(&root),
        )
        .expect_err("mismatched sha256 must fail");
        assert_eq!(err, Fault::Corrupt);

        let untrusted = resolve_and_verify_with(
            "file:OpenCode Office Engine/opencode-office-engine.exe",
            "",
            Some(&root),
        )
        .expect_err("empty trust rule must fail closed");
        assert_eq!(untrusted, Fault::Untrusted(Distrust::Rule));

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn local_trust_accepts_present_binary_and_reports_missing() {
        let root = temp_dir("local");
        let err = resolve_and_verify_with(
            "file:OpenCode Office Engine/opencode-office-engine.exe",
            "local",
            Some(&root),
        )
        .expect_err("missing binary must return NotBundled");
        assert_eq!(err, Fault::NotBundled);

        let bundle = root.join("OpenCode Office Engine");
        std::fs::create_dir_all(&bundle).expect("create bundle dir");
        let bin = bundle.join("opencode-office-engine.exe");
        std::fs::write(&bin, b"ok").expect("write binary");

        let found = resolve_and_verify_with(
            "file:OpenCode Office Engine/opencode-office-engine.exe",
            "local",
            Some(&root),
        )
        .expect("local trust must accept plain file");
        assert_eq!(found.bin, bin);

        std::fs::remove_dir_all(&root).ok();
    }
}
