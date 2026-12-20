//! A pure-Rust reader for Bruker BAF acquisitions (`analysis.baf` in a `.d` directory), written
//! by otofControl, micrOTOFcontrol and the FT-ICR control software (maXis, impact, micrOTOF,
//! solariX, apex). No vendor library, no native dependency, no `unsafe`.
//!
//! This crate is the BAF decoder of [OpenReadout](https://github.com/openreadout/openreadout)
//! (`openreadout-bruker-tims` 0.5.0, module `baf`), with the parts of `openreadout-core` it uses,
//! made into a standalone crate for [Sage Plus](https://github.com/pgarrett-scripps/sage-plus).
//! Format notes: `docs/formats/bruker-baf.md`; provenance: `docs/provenance/bruker-baf.md`.
//!
//! ```no_run
//! use std::path::Path;
//!
//! use rawbridge_bruker::baf::{BrukerBafReader, SpectrumView};
//!
//! let mut run = BrukerBafReader.open(Path::new("run.d"))?;
//! let info = run.info()?;
//! println!("{} spectra", info.spectra[0].scan_count);
//! let spectrum = run.read_spectrum_view(0, 0, SpectrumView::Centroid)?;
//! println!("MS{} at {:?} s: {} peaks", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
//! # Ok::<(), rawbridge_bruker::baf::Error>(())
//! ```
//!
//! # API stability
//!
//! The supported API is what the crate root re-exports. The parser modules (`baf::records`,
//! `baf::spectrum`, `baf::calibration`) are public so that tests and converters can reach them,
//! as in OpenReadout, and may change in any release.
#![forbid(unsafe_code)]

#[allow(clippy::module_inception)]
pub mod baf;
pub mod common;

pub use baf::dataset::BafDataset;
pub use baf::{BrukerBafReader, FORMAT_ID, KNOWN_GAPS, looks_like};
pub use common::{
    CheckReport, Error, FileInfo, Finding, Input, InstrumentInfo, LsEntry, Result, Severity,
    SpectraInfo, Spectrum, SpectrumView,
};
