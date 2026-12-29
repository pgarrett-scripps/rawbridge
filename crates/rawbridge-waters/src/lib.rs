//! Clean-room reader for Waters MassLynx `.raw` directories: full-scan spectra of TOF
//! instruments (SYNAPT, Xevo, Vion) with the m/z calibration applied, MS/MS precursors and
//! lock-spray reference functions, MRM/SIR intensities of triple quadrupoles, per-scan
//! statistics and analog channels.
//!
//! Derived from public MetaboLights and PRIDE acquisitions compared spectrum by spectrum
//! against the depositors' own mzML conversions, and from rainbow's public documentation pages
//! for the 2-, 6- and 8-byte value layouts. No vendor library is used, linked or consulted; see
//! OpenReadout's `docs/provenance/waters-raw.md`.
//!
//! Layout and vocabulary: OpenReadout's `docs/formats/waters-raw.md`.
//!
//! # Example
//!
//! Pass the `.raw` directory itself:
//!
//! ```no_run
//! use rawbridge_waters::WatersRawDataset;
//!
//! let mut data = WatersRawDataset::open("run.raw")?;
//! let info = data.info();
//! println!("{:?}, started {:?}, {} spectra", info.instrument_model, info.start_time, data.len());
//! for warning in data.warnings() {
//!     eprintln!("{warning}");
//! }
//! let spectrum = data.read_spectrum(0, 0)?;
//! println!("MS{} at {:?} s: {} points", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
//! # Ok::<(), rawbridge_waters::Error>(())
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
pub mod drift;
#[doc(hidden)]
pub mod layout;

pub use rawbridge_core::{Error, Result};

#[doc(hidden)]
pub use dataset::{AnalogChannel, WatersFunction, is_waters_dir, is_waters_dir_in};
pub use dataset::{RawPoints, WatersRawDataset};
#[doc(hidden)]
pub use layout::{
    CHRO_HEADER, Calibration, CalibrationKind, FLAG_LOCK_MASS_PEAK, FUNCTION_BLOCK,
    FUNCTION_DAUGHTER, FUNCTION_MRM, FUNCTION_PDA, FUNCTION_TOF_MS, FUNCTION_TOF_MSMS,
    FunctionBlock, IDX_RECORD, IDX_RECORD_WIDE, STAT_SET_MASS, ScanIndex, StatsLayout,
    decode_intensity12, decode_mass27, decode_packed16, decode_packed32, decode_value6,
    decode_value8, decode_value12, idx_record_len_for, parse_extern, parse_functions,
    parse_header_txt, parse_idx, parse_stats_layout, value12_flags,
};

/// Format id of the Waters MassLynx `.raw` reader.
pub const WATERS_ID: &str = "waters-raw";
