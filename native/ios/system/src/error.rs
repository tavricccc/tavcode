use std::{fmt, io};

use objc2_foundation::NSError;

use crate::permissions::Permission;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    NotMainThread,
    /// No window is on screen to present from.
    NoWindow,
    /// This device lacks the feature, such as a camera in the simulator.
    Unavailable(&'static str),
    PermissionDenied(Permission),
    /// An `OSStatus` from the Security framework.
    Keychain(i32),
    /// A localized description from a system framework.
    System(String),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMainThread => f.write_str("called outside the main thread"),
            Self::NoWindow => f.write_str("no window to present from"),
            Self::Unavailable(feature) => write!(f, "{feature} is unavailable on this device"),
            Self::PermissionDenied(permission) => write!(f, "{permission:?} permission denied"),
            Self::Keychain(status) => write!(f, "keychain error {status}"),
            Self::System(message) => f.write_str(message),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<&NSError> for Error {
    fn from(error: &NSError) -> Self {
        Self::System(error.localizedDescription().to_string())
    }
}
