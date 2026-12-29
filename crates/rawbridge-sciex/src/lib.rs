//! Clean-room reader for legacy Sciex `.wiff` files with their `.wiff.scan` companions: the
//! acquisition method (experiments, MRM transitions with their scheduling windows), sample
//! information, the scan index, MRM intensities and TripleTOF time-of-flight scans with the
//! per-scan calibration and data-dependent precursors. `.wiff2` files are recognised and
//! refused: they are encrypted (see OpenReadout's `docs/legal/clean-room-policy.md`).
//!
//! Derived from public MetaboLights data sets compared against the depositors' own
//! conversions. The `.wiff` container is read with `openreadout-core`'s compound-file reader.
//! No vendor library is used, linked or consulted; see OpenReadout's `docs/provenance/sciex-wiff.md`.
//!
//! Layout and vocabulary: OpenReadout's `docs/formats/sciex-wiff.md`.
//!
//! # Example
//!
//! The `.wiff.scan` must sit beside the `.wiff`:
//!
//! ```no_run
//! use rawbridge_sciex::SciexDataset;
//!
//! let mut data = SciexDataset::open("run.wiff")?;
//! let info = data.info();
//! println!("{:?}, started {:?}, {} spectra", info.instrument_model, info.start_time, data.len());
//! for warning in data.warnings() {
//!     eprintln!("{warning}");
//! }
//! let spectrum = data.read_spectrum(0, 0)?;
//! println!("MS{} at {:?} s: {} points", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
//! # Ok::<(), rawbridge_sciex::Error>(())
//! ```
//!
//! # API stability
//!
//! Use the `rawbridge` crate. This one is published because it depends on it, and carries no
//! stability promise.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[doc(hidden)]
pub mod dataset;
#[doc(hidden)]
pub mod layout;

pub use rawbridge_core::{Error, Result};

pub use dataset::SciexDataset;
#[doc(hidden)]
pub use dataset::{Experiment, Sample, wiff_path};

/// Format id in error messages.
pub const FORMAT_ID: &str = "sciex-wiff";
