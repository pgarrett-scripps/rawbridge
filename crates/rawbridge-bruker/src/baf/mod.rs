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
//! use rawbridge_bruker::baf::{BafDataset, SpectrumView};
//!
//! let mut run = BafDataset::open("run.d")?;
//! println!("{} spectra", run.len());
//! let spectrum = run.read_spectrum_view(0, 0, SpectrumView::Centroid)?;
//! println!("MS{} at {:?} s: {} peaks", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
//! # Ok::<(), rawbridge_bruker::baf::Error>(())
//! ```
#![forbid(unsafe_code)]

#[allow(clippy::module_inception)]
pub mod baf;
mod zlib;

pub use baf::FORMAT_ID;
pub use baf::dataset::BafDataset;
pub use rawbridge_core::source::Input;
pub use rawbridge_core::{Error, Result, SpectraInfo, Spectrum, SpectrumView};
