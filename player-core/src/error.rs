//! Error types for the media player core.
//!
//! These errors are intentionally dependency-free so the crate compiles with
//! zero external crates and never requires any system SDK.

use std::fmt;

/// Errors that can occur while driving a media backend or the player state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    /// The requested backend could not be created (e.g. missing VLC runtime).
    BackendUnavailable(String),
    /// A media item could not be loaded.
    LoadFailed(String),
    /// An operation is not supported by the active backend.
    Unsupported(String),
    /// A generic I/O failure.
    Io(String),
    /// The player is in a state where the operation is invalid.
    State(String),
    /// No media item is currently loaded or selected.
    NotLoaded,
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MediaError::BackendUnavailable(m) => write!(f, "backend unavailable: {m}"),
            MediaError::LoadFailed(m) => write!(f, "load failed: {m}"),
            MediaError::Unsupported(m) => write!(f, "unsupported: {m}"),
            MediaError::Io(m) => write!(f, "i/o error: {m}"),
            MediaError::State(m) => write!(f, "invalid state: {m}"),
            MediaError::NotLoaded => write!(f, "no media loaded"),
        }
    }
}

impl std::error::Error for MediaError {}

impl From<std::io::Error> for MediaError {
    fn from(e: std::io::Error) -> Self {
        MediaError::Io(e.to_string())
    }
}

impl MediaError {
    /// Convenience constructor for [`MediaError::BackendUnavailable`].
    pub fn backend(message: impl Into<String>) -> Self {
        MediaError::BackendUnavailable(message.into())
    }

    /// Convenience constructor for [`MediaError::LoadFailed`].
    pub fn load(message: impl Into<String>) -> Self {
        MediaError::LoadFailed(message.into())
    }

    /// Convenience constructor for [`MediaError::Unsupported`].
    pub fn unsupported(message: impl Into<String>) -> Self {
        MediaError::Unsupported(message.into())
    }
}
