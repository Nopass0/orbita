//! Error types for the ABI-backed I/O subset.

use core::fmt;

use crate::sys::fs::FsError;

/// Category of an I/O error surfaced by the application SDK.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The file was not found.
    NotFound,
    /// A path or argument is invalid.
    InvalidInput,
    /// The file does not contain valid UTF-8 text.
    InvalidData,
    /// The requested operation is unavailable.
    Unsupported,
    /// Another I/O failure.
    Other,
}

/// An I/O failure in the supported Orbita application operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Error {
    kind: ErrorKind,
}

impl Error {
    /// Returns the error category.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

impl From<ErrorKind> for Error {
    fn from(kind: ErrorKind) -> Self {
        Self { kind }
    }
}

impl From<FsError> for Error {
    fn from(error: FsError) -> Self {
        match error {
            FsError::NotFound => ErrorKind::NotFound,
            FsError::InvalidArgument => ErrorKind::InvalidInput,
            FsError::Unsupported => ErrorKind::Unsupported,
            FsError::BufferTooSmall | FsError::Io => ErrorKind::Other,
        }
        .into()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.kind {
            ErrorKind::NotFound => "file not found",
            ErrorKind::InvalidInput => "invalid path",
            ErrorKind::InvalidData => "file contains invalid UTF-8",
            ErrorKind::Unsupported => "operation unavailable",
            ErrorKind::Other => "I/O error",
        })
    }
}

impl core::error::Error for Error {}

/// Result returned by the ABI-backed I/O operations.
pub type Result<T> = core::result::Result<T, Error>;
