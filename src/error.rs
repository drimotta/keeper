// SPDX-License-Identifier: GPL-3.0-or-later

//! Library error types.

use std::fmt;

/// Every failure the `keeper` library can report.
///
/// The library never panics on malformed or unexpected audio input; callers
/// receive a typed error describing the failing stage.
#[derive(Debug)]
#[non_exhaustive]
pub enum KeeperError {
    /// An underlying filesystem or reader I/O failure.
    Io(std::io::Error),
    /// Decoding the audio container or codec stream failed.
    Decode(String),
    /// The input audio is empty, too short, or has an invalid sample rate.
    InvalidInput(String),
    /// The analyzer configuration failed validation.
    InvalidConfig(String),
}

impl fmt::Display for KeeperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Decode(msg) => write!(f, "audio decode error: {msg}"),
            Self::InvalidInput(msg) => write!(f, "invalid audio input: {msg}"),
            Self::InvalidConfig(msg) => write!(f, "invalid configuration: {msg}"),
        }
    }
}

impl std::error::Error for KeeperError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for KeeperError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
