//! The pieces of `openreadout-core` 0.5.0 the BAF reader uses: byte helpers, the error type,
//! the file-source abstraction, provenance tags and the spectrum model. All but the trimmed
//! `FileInfo` and the zlib helper come from rawbridge-core, the one shared copy.

pub use rawbridge_core::{bytes, error, provenance, source};
pub mod model;
pub mod zlib;

pub use error::{Error, Result};
pub use model::{
    CheckReport, FileInfo, Finding, InstrumentInfo, LsEntry, Severity, SpectraInfo, Spectrum,
    SpectrumView,
};
pub use provenance::{Confidence, ProvenanceMap, Source};
pub use source::{Fs, Input, SourceFile};
