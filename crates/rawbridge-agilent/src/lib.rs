//! Clean-room reader for Agilent MassHunter `.d` mass-spectrometry directories (Q-TOF and
//! triple-quadrupole acquisitions).
//!
//! Derived from public MetaboLights data sets compared spectrum by spectrum against the
//! depositors' own mzML conversions, and from the `MSScan.xsd` schema every data directory
//! carries. No vendor library is used, linked or consulted; see
//! OpenReadout's `docs/provenance/agilent-masshunter.md`.
//!
//! Layout and vocabulary: `docs/formats/agilent-masshunter.md`.
//!
//! # Example
//!
//! Pass the `.d` directory itself:
//!
//! ```no_run
//! use rawbridge_agilent::AgilentDataset;
//!
//! let mut data = AgilentDataset::open("run.d")?;
//! let info = data.info();
//! println!("{:?}, started {:?}, {} spectra", info.instrument_model, info.start_time, data.len());
//! for warning in data.warnings() {
//!     eprintln!("{warning}");
//! }
//! let spectrum = data.read_spectrum(0, 0)?;
//! println!("MS{} at {:?} s: {} points", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
//! # Ok::<(), rawbridge_agilent::Error>(())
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
#[doc(hidden)]
pub mod lzf;

pub use rawbridge_core::{Error, Result, SpectrumView};

pub use dataset::AgilentDataset;
#[doc(hidden)]
pub use dataset::{Device, acq_dir, dataset_dir};

/// Format id in error messages.
pub const FORMAT_ID: &str = "agilent-masshunter";
