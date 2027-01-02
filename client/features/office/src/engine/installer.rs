//! Bundled office-engine metadata (`OFFICE_ENGINE_REVISION`, bundle layout) and failure types.

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use net_trust::sidecar::debug_env_os as dev_override;
#[cfg(not(target_arch = "wasm32"))]
use net_trust::sidecar::is_plain_file;

/// The office engine revision this build speaks to (read by `apps/office-engine/scripts/package-windows.ps1`).
pub const OFFICE_ENGINE_REVISION: u32 = 15;

pub const ENGINE_BUNDLE_NAME: &str = if cfg!(target_os = "macos") {
    "OpenCode Office Engine.app"
} else {
    "OpenCode Office Engine"
};
pub const ENGINE_BIN_REL: &str = if cfg!(target_os = "macos") {
    "Contents/MacOS/opencode-office-engine"
} else if cfg!(windows) {
    "opencode-office-engine.exe"
} else {
    "opencode-office-engine"
};

/// Retained as a no-op hook for desktop startup wiring; bundled engines live beside the app.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_home(_dirs: rune::dirs::AppDirs) {}

/// Why an engine binary isn't trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Distrust {
    Signer { file: String, signer: String },
    Unsigned { file: String },
    VerifyFailed { file: String, reason: String },
    Rule,
}

/// What went wrong locating, verifying, or running the bundled office engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    NotBundled,
    Corrupt,
    Untrusted(Distrust),
    Launch(String),
    ProtocolMismatch { expected: u32, got: u32 },
    Stopped { stderr: Option<String> },
}

impl Fault {
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Launch(_) | Self::Stopped { .. })
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotBundled => write!(f, "The Office viewer engine was not found beside the application."),
            Self::Corrupt => write!(f, "The Office viewer engine failed its SHA-256 integrity check."),
            Self::Untrusted(Distrust::Signer { file, signer }) => write!(f, "{file} is signed by unexpected publisher {signer}."),
            Self::Untrusted(Distrust::Unsigned { file }) => write!(f, "{file} has no valid code signature."),
            Self::Untrusted(Distrust::VerifyFailed { file, reason }) => write!(f, "{file} failed code signature verification: {reason}."),
            Self::Untrusted(Distrust::Rule) => write!(f, "The Office viewer engine isn't trusted by this build."),
            Self::Launch(why) => write!(f, "Couldn't start the Office engine: {why}"),
            Self::ProtocolMismatch { expected, got } => write!(f, "Office engine protocol mismatch (expected v{expected}, got v{got})."),
            Self::Stopped { stderr } => match stderr {
                Some(s) if !s.is_empty() => write!(f, "The Office engine stopped unexpectedly: {s}"),
                _ => write!(f, "The Office engine stopped unexpectedly."),
            },
        }
    }
}

/// A located office engine binary on disk.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct Installed {
    pub bin: PathBuf,
}

/// Fast presence check for the bundled office engine binary (without hashing).
#[cfg(not(target_arch = "wasm32"))]
pub fn installed() -> Option<Installed> {
    if let Some(bin) = dev_override("OPENCODE_OFFICE_ENGINE_BIN")
        .map(PathBuf::from)
        .filter(|p| is_plain_file(p))
    {
        return Some(Installed { bin });
    }
    super::source::bundled_bin().map(|bin| Installed { bin })
}
