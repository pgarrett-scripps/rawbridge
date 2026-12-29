//! The error type.

use std::path::PathBuf;

/// `Result` with the crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Why a file, or a part of it, could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file does not match any supported format's signature.
    #[error("unrecognized file format: {path}")]
    UnknownFormat {
        /// The file that was not recognised.
        path: PathBuf,
    },

    /// The format is known but this file uses a feature we do not decode yet.
    #[error("{format}: unsupported feature: {feature}")]
    Unsupported {
        /// Format id (or command) that reported it.
        format: &'static str,
        /// What is not supported.
        feature: String,
        /// What the caller can do instead.
        hint: Option<String>,
    },

    /// The file violates its own format's invariants (truncation, bad offsets, ...).
    #[error("{format}: corrupt file: {detail}")]
    Corrupt {
        /// Format id that reported it.
        format: &'static str,
        /// What is wrong.
        detail: String,
        /// Byte offset of the problem, when known.
        offset: Option<u64>,
    },

    /// Bad arguments or an impossible request (e.g. a spectrum index out of range).
    #[error("usage error: {0}")]
    Usage(String),

    /// Operating-system I/O failure.
    #[error("I/O error on {path}: {source}")]
    Io {
        /// The file or directory involved.
        path: PathBuf,
        /// The operating-system error.
        #[source]
        source: std::io::Error,
    },

    /// Anything else.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// The kind of failure as a number: 1 other, 2 usage, 3 unknown format, 4 corrupt, 5 I/O,
    /// 6 unsupported.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Other(_) => 1,
            Error::Usage(_) => 2,
            Error::UnknownFormat { .. } => 3,
            Error::Corrupt { .. } => 4,
            Error::Io { .. } => 5,
            Error::Unsupported { .. } => 6,
        }
    }

    /// Convenience constructor for I/O errors carrying the path.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }

    /// Convenience constructor for corruption findings.
    pub fn corrupt(format: &'static str, detail: impl Into<String>) -> Self {
        Error::Corrupt {
            format,
            detail: detail.into(),
            offset: None,
        }
    }

    /// Convenience constructor for corruption findings at a known byte offset.
    pub fn corrupt_at(format: &'static str, offset: u64, detail: impl Into<String>) -> Self {
        Error::Corrupt {
            format,
            detail: detail.into(),
            offset: Some(offset),
        }
    }

    /// Convenience constructor for unsupported features.
    pub fn unsupported(
        format: &'static str,
        feature: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Error::Unsupported {
            format,
            feature: feature.into(),
            hint: Some(hint.into()),
        }
    }
}
