//! The signed description of a published bundle.

use crate::error::UiError;
use crate::files::{BundleFiles, BundleMeta, FileKind, MAX_TOTAL, RuntimeRange, SCHEMA_VERSION, classify, sha256};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) const MAX_ENVELOPE: u64 = 1 << 20;
/// Keeps a signature made for something else from being accepted here.
const SIGN_CONTEXT: &[u8] = b"tavcode-ui-bundle-v1\0";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub bundle_version: semver::Version,
    pub revision: u64,
    pub runtime: RuntimeRange,
    /// Filled in by the packer from what the files use.
    pub required_capabilities: BTreeSet<String>,
    pub files: Vec<ManifestFile>,
}

/// What this build of the app can show.
#[derive(Debug, Clone)]
pub struct RuntimeInfo {
    pub version: semver::Version,
    pub capabilities: BTreeSet<String>,
}

impl RuntimeInfo {
    /// The version is this crate's own: Windows and iOS builds with the same crate version show
    /// the same bundles, whatever their app versions are.
    pub fn current() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").parse().expect("the package version is valid"),
            capabilities: crate::snapshot::all_capabilities(),
        }
    }
}

impl Manifest {
    pub(crate) fn describe(files: &BundleFiles, capabilities: &BTreeSet<String>) -> Self {
        let BundleMeta { schema_version, bundle_version, revision, runtime } = files.meta.clone();
        let files = files.files.iter().map(|(path, bytes)| ManifestFile {
            path: path.clone(),
            sha256: sha256(bytes),
            size: bytes.len() as u64,
        });
        Self {
            schema_version,
            bundle_version,
            revision,
            runtime,
            required_capabilities: capabilities.clone(),
            files: files.collect(),
        }
    }

    pub(crate) fn meta(&self) -> BundleMeta {
        BundleMeta {
            schema_version: self.schema_version,
            bundle_version: self.bundle_version.clone(),
            revision: self.revision,
            runtime: self.runtime.clone(),
        }
    }

    pub(crate) fn to_text(&self) -> String {
        serde_json::to_string(self).expect("a manifest is plain data")
    }

    pub(crate) fn digest(&self) -> String {
        sha256(self.to_text().as_bytes())
    }

    pub(crate) fn parse(text: &str) -> Result<Self, UiError> {
        let broken = |e: serde_json::Error| UiError::Config(format!("更新清單格式錯誤（{e}）"));
        // Read the format first: a later one may well have fields this build does not know.
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Format {
            schema_version: u32,
        }
        let format: Format = serde_json::from_str(text).map_err(broken)?;
        if format.schema_version != SCHEMA_VERSION {
            let message = format!("格式版本是 {}，目前支援 {SCHEMA_VERSION}", format.schema_version);
            return Err(UiError::Incompatible(message));
        }
        serde_json::from_str(text).map_err(broken)
    }

    /// Checks everything that can be known before downloading.
    pub fn check(&self, runtime: &RuntimeInfo) -> Result<(), UiError> {
        let RuntimeRange { min, max_exclusive } = &self.runtime;
        if runtime.version < *min || runtime.version >= *max_exclusive {
            let message = format!("需要執行環境 {min} 以上、低於 {max_exclusive}，目前是 {}", runtime.version);
            return Err(UiError::Incompatible(message));
        }
        let missing: Vec<_> = self.required_capabilities.difference(&runtime.capabilities).cloned().collect();
        if !missing.is_empty() {
            return Err(UiError::Incompatible(format!("缺少功能 {}", missing.join("、"))));
        }
        let mut problems = Vec::new();
        let mut paths = BTreeSet::new();
        let mut total = 0u64;
        for file in &self.files {
            match classify(&file.path) {
                Err(problem) => problems.push(problem),
                Ok(kind) if file.size > FileKind::max_size(kind) => return Err(UiError::TooLarge(file.path.clone())),
                Ok(_) => {}
            }
            if !is_hash(&file.sha256) || !paths.insert(&file.path) {
                return Err(UiError::Integrity(file.path.clone()));
            }
            total = total.saturating_add(file.size);
        }
        if !problems.is_empty() {
            return Err(UiError::Invalid(problems));
        }
        if total > MAX_TOTAL {
            return Err(UiError::TooLarge(format!("整個 bundle 上限 {} MB", MAX_TOTAL >> 20)));
        }
        Ok(())
    }
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A public key an app accepts bundles from.
#[derive(Debug, Clone, PartialEq)]
pub struct TrustedKey(VerifyingKey);

impl TrustedKey {
    /// From the 64 hex digits `keygen` prints.
    pub fn from_hex(text: &str) -> Result<Self, UiError> {
        let mut bytes = [0; 32];
        hex::decode_to_slice(text.trim(), &mut bytes)
            .ok()
            .and_then(|()| VerifyingKey::from_bytes(&bytes).ok())
            .map(Self)
            .ok_or_else(|| UiError::Config("公鑰要是 64 個十六進位字元".into()))
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0.as_bytes())
    }

    fn id(&self) -> String {
        sha256(self.0.as_bytes())[..16].to_owned()
    }
}

/// A private key. It has no `Debug` or `Display`, so it cannot end up in a log.
pub struct ReleaseKey(SigningKey);

impl ReleaseKey {
    pub fn generate() -> Result<Self, UiError> {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).map_err(|e| UiError::Config(format!("無法產生亂數：{e}")))?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    pub fn from_hex(text: &str) -> Result<Self, UiError> {
        let mut seed = [0; 32];
        hex::decode_to_slice(text.trim(), &mut seed)
            .map_err(|_| UiError::Config("簽章金鑰要是 64 個十六進位字元".into()))?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    /// The secret itself, for writing the key file.
    pub fn to_secret_hex(&self) -> String {
        hex::encode(self.0.to_bytes())
    }

    pub fn public(&self) -> TrustedKey {
        TrustedKey(self.0.verifying_key())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SignatureEntry {
    key_id: String,
    signature: String,
}

/// `manifest.json` as published. The manifest is kept as text, because the signature covers its
/// exact bytes; both are in one file so a device can never fetch halves of two releases.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    manifest: String,
    signatures: Vec<SignatureEntry>,
}

impl Envelope {
    /// Several keys keep apps with only the old or only the new key working during a rotation.
    pub fn sign(manifest: &Manifest, keys: &[ReleaseKey]) -> Self {
        let manifest = manifest.to_text();
        let message = [SIGN_CONTEXT, manifest.as_bytes()].concat();
        let signatures = keys.iter().map(|key| SignatureEntry {
            key_id: key.public().id(),
            signature: hex::encode(key.0.sign(&message).to_bytes()),
        });
        Self { signatures: signatures.collect(), manifest }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("an envelope is plain data")
    }

    /// Reads nothing from the manifest before one trusted signature is good.
    pub fn open(bytes: &[u8], trusted: &[TrustedKey]) -> Result<Manifest, UiError> {
        if bytes.len() as u64 > MAX_ENVELOPE {
            return Err(UiError::TooLarge("manifest.json".into()));
        }
        let envelope: Self = serde_json::from_slice(bytes)
            .map_err(|e| UiError::Config(format!("更新清單格式錯誤（{e}）")))?;
        let message = [SIGN_CONTEXT, envelope.manifest.as_bytes()].concat();
        let valid = envelope.signatures.iter().take(16).any(|entry| {
            let mut signature = [0; 64];
            hex::decode_to_slice(&entry.signature, &mut signature).is_ok()
                && trusted
                    .iter()
                    .filter(|key| key.id() == entry.key_id)
                    .any(|key| key.0.verify_strict(&message, &Signature::from_bytes(&signature)).is_ok())
        });
        if !valid {
            return Err(UiError::Signature);
        }
        Manifest::parse(&envelope.manifest)
    }
}
