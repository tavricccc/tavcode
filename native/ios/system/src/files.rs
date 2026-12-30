//! Temporary files handed to the app by pickers, the camera and recordings.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use objc2_foundation::{NSString, NSUUID};
use objc2_uniform_type_identifiers::UTType;

/// A file on disk that the app may read, move or delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mime_type: Option<String>,
}

impl LocalFile {
    pub fn from_path(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let size = fs::metadata(&path)?.len();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mime_type = path
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(|extension| UTType::typeWithFilenameExtension(&NSString::from_str(extension)))
            .and_then(|kind| kind.preferredMIMEType())
            .map(|mime| mime.to_string());
        Ok(Self {
            path,
            name,
            size,
            mime_type,
        })
    }
}

/// Deletes everything earlier runs left behind. Call once at launch.
pub fn clear_temporary() -> io::Result<()> {
    match fs::remove_dir_all(root()) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Reserves a path in a directory of its own, so names never collide.
pub fn temporary_path(name: &str) -> io::Result<PathBuf> {
    let directory = root().join(NSUUID::UUID().UUIDString().to_string());
    fs::create_dir_all(&directory)?;
    Ok(directory.join(safe_name(name)))
}

/// Moves a file the system is about to delete to a path the app owns.
pub(crate) fn adopt(source: &Path, name: &str) -> io::Result<LocalFile> {
    let path = temporary_path(name)?;
    if fs::rename(source, &path).is_err() {
        fs::copy(source, &path)?;
    }
    LocalFile::from_path(path)
}

fn root() -> PathBuf {
    std::env::temp_dir().join("tavcode-files")
}

fn safe_name(name: &str) -> String {
    let name = name.replace(['/', '\0'], "-");
    match name.trim() {
        "" | "." | ".." => "file".to_owned(),
        name => name.to_owned(),
    }
}
