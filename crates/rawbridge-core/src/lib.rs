//! What the rawbridge readers share: [`RunInfo`], the [`model`] types of the OpenReadout-derived
//! readers, the [`Error`] type, byte helpers ([`bytes`]), byte sources ([`source`]), the
//! compound-file reader ([`cfb`]) and date conversions ([`time`]).
//!
//! The crate is a trimmed copy of `openreadout-core` 0.5.0 (OpenReadout tag v0.5.0, commit
//! f529b57, MIT OR Apache-2.0; see `NOTICE`). [`RunInfo`] is rawbridge's own.
//!
//! Use the `rawbridge` crate. This one is published because the readers depend on it, and carries
//! no stability promise.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod bytes;
pub mod cfb;
pub mod error;
pub mod model;
mod run_info;
pub mod source;
pub mod time;

pub use error::{Error, Result};
pub use model::{SignalChannelInfo, SpectraInfo, Spectrum, SpectrumView, Trace, TraceInfo};
pub use run_info::{AcquisitionType, CvTerm, InstrumentConfiguration, RunInfo, Software};
pub use source::{ByteSource, DirSource, Fs, Input, SourceFile};
