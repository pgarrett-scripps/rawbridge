//! The BAF reader's `FileInfo`, plus the spectrum model types it shares with rawbridge-core.
//!
//! `FileInfo` stays a trimmed copy of `openreadout-core` 0.5.0's (field names and meanings
//! unchanged, `format` a plain format id): the BAF reader does not fill in images, tables or
//! planes, and its public API has always returned this shape. Every other type is the one
//! shared copy in rawbridge-core.

use serde::{Deserialize, Serialize};

pub use rawbridge_core::model::{
    CheckReport, Finding, InstrumentInfo, LsEntry, Severity, SpectraInfo, Spectrum,
};
pub use rawbridge_core::reader::SpectrumView;

/// Output of `info` (and the `file` part of `info --view full`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileInfo {
    /// The path as given by the caller.
    pub path: String,
    /// Size in bytes (for directory formats such as Bruker `.d`, the files that were read).
    pub size_bytes: u64,
    /// Format id of the reader (`bruker-baf`).
    pub format: String,
    /// Version of the container format as written in the file, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_version: Option<String>,
    /// Mass-spectrometry runs. Empty for other formats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spectra: Vec<SpectraInfo>,
    /// Notes the reader wants the caller to see (e.g. "pyramid levels skipped").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}
