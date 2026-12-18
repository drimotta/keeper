//! Errors the library reports.

use std::fmt;

/// Every failure the library can report. The library never panics on input.
///
/// Need: give host apps one error type to match on. Variants are added as
/// milestones land (decoding errors in M1, for example), hence
/// `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub enum KeeperError {
    /// The configuration failed validation; the message says which setting.
    InvalidConfig(String),
    /// Reading the input failed (missing file, permission denied, …).
    Io(std::io::Error),
    /// The requested stage isn't built yet. Temporary: removed once the
    /// pipeline is complete.
    NotImplemented {
        /// Short description of the missing stage, e.g. "audio decoding".
        feature: &'static str,
    },
}

impl fmt::Display for KeeperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(message) => write!(f, "invalid configuration: {message}"),
            Self::Io(error) => write!(f, "{error}"),
            Self::NotImplemented { feature } => write!(f, "{feature} is not implemented yet"),
        }
    }
}

impl std::error::Error for KeeperError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for KeeperError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
