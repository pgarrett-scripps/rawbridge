//! Typed errors. Every failure names the path and fails closed: nothing is guessed.

use crate::Format;
use std::path::PathBuf;

/// What can go wrong opening or reading a run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The path could not be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// The I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The content matches no format rawbridge knows.
    #[error("{}: not a recognised mass spectrometry file: {reason}", path.display())]
    UnknownFormat {
        /// The path.
        path: PathBuf,
        /// What was looked for.
        reason: String,
    },
    /// The format was recognised but its cargo feature is not compiled in.
    #[error(
        "{}: {format} support is not compiled in; enable the rawbridge cargo feature `{feature}`",
        path.display()
    )]
    FeatureDisabled {
        /// The path.
        path: PathBuf,
        /// The detected format.
        format: Format,
        /// The feature that reads it.
        feature: &'static str,
    },
    /// The format, or a mode inside the file, is not supported.
    #[error("{}: {}not supported: {reason}", path.display(), format.map(|f| format!("{f}: ")).unwrap_or_default())]
    Unsupported {
        /// The path.
        path: PathBuf,
        /// The detected format, if any.
        format: Option<Format>,
        /// What is unsupported.
        reason: String,
    },
    /// A setting has a value that cannot be used, whatever the file.
    #[error("settings.{setting}: {reason}")]
    Settings {
        /// The setting, such as `peak_picking.ms_levels`.
        setting: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The reader rejected the file or a spectrum in it.
    #[error("{}: {format}: {message}", path.display())]
    Reader {
        /// The path.
        path: PathBuf,
        /// The format.
        format: Format,
        /// The reader's message.
        message: String,
    },
    /// A spectrum could not be read.
    #[error("{}: spectrum {index}: {message}", path.display())]
    Spectrum {
        /// The path.
        path: PathBuf,
        /// The spectrum index.
        index: usize,
        /// The reader's message.
        message: String,
    },
    /// A reader failed with a typed error, kept as the source (e.g. a `rawbridge_thermo::Error`,
    /// to downcast) with its category. `index` is the spectrum, when the failure is one.
    #[error(
        "{}: {format}: {}{source}",
        path.display(),
        index.map(|i| format!("spectrum {i}: ")).unwrap_or_default()
    )]
    Decode {
        /// The path.
        path: PathBuf,
        /// The format.
        format: Format,
        /// The spectrum index, when one spectrum failed; `None` when opening failed.
        index: Option<usize>,
        /// The category of the failure.
        kind: ErrorKind,
        /// The reader's error.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },
    /// The file is shorter than its own content says: a copy or a download that stopped early.
    #[error(
        "{}: {format}: {}{detail}. The file is shorter than it should be; copy it again",
        path.display(),
        index.map(|i| format!("spectrum {i}: ")).unwrap_or_default()
    )]
    Truncated {
        /// The path.
        path: PathBuf,
        /// The format.
        format: Format,
        /// The spectrum index, when one spectrum failed; `None` when opening failed.
        index: Option<usize>,
        /// What is missing.
        detail: String,
        /// The reader's error, when it has a type (a `rawbridge_thermo::Error`, to downcast).
        #[source]
        source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
    },
    /// A chromatogram could not be read.
    #[error("{}: chromatogram {index}: {message}", path.display())]
    Chromatogram {
        /// The path.
        path: PathBuf,
        /// The chromatogram index.
        index: usize,
        /// The reader's message.
        message: String,
    },
    /// An index past the end of the spectra or chromatograms of a run.
    #[error("index {index} is out of range: the run has {len}")]
    IndexOutOfRange {
        /// The index asked for.
        index: usize,
        /// How many there are.
        len: usize,
    },
}

/// Result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// The category of a failure, for handling it without parsing messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The file system: the path is missing or unreadable.
    Io,
    /// The file is damaged or inconsistent (truncated, bad offsets, bad values).
    Corrupt,
    /// The format, a version or a mode inside the file is not supported.
    Unsupported,
    /// The caller asked for something that does not exist (an index past the end) or gave a setting
    /// a value that cannot be used.
    InvalidInput,
    /// Anything else.
    Other,
}

impl Error {
    /// The category of this failure.
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::Io { .. } => ErrorKind::Io,
            Error::UnknownFormat { .. }
            | Error::FeatureDisabled { .. }
            | Error::Unsupported { .. } => ErrorKind::Unsupported,
            Error::Decode { kind, .. } => *kind,
            Error::Truncated { .. } => ErrorKind::Corrupt,
            Error::IndexOutOfRange { .. } | Error::Settings { .. } => ErrorKind::InvalidInput,
            Error::Reader { .. } | Error::Spectrum { .. } | Error::Chromatogram { .. } => {
                ErrorKind::Other
            }
        }
    }
}
