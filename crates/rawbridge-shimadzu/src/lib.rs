//! Pure-Rust reader for Shimadzu LabSolutions `.lcd` files.
//!
//! Supported: LCMS-9030 Q-TOF data in the `QTFL RawData` storage, MS1 and data-dependent MS2
//! (DDA), positive and negative polarity: profile and centroid spectra, precursor m/z of MS2
//! scans, run metadata, and the TIC chromatogram of MS1-only files ([`LcdFile`]); single-
//! quadrupole LCMS-2020 scans in `Mass Raw Data` ([`QuadFile`]); triple-quadrupole SRM
//! chromatograms ([`SrmFile`]) and scans ([`ScanFile`]) in `TLM Raw Data`. Every other `.lcd` variant fails closed with
//! [`Error::Unsupported`]. The rules and the fixture each was observed on are
//! in `docs/differences.md`.
//!
//! The decoder was moved as is from msconvert-rs (`crates/reader-shimadzu/src/lcd.rs`), a
//! clean-room reimplementation written from the files' data streams next to ProteoWizard
//! msconvert's output; no vendor SDK, DLL or vendor source was used.
//!
//! [`Reader`] opens any of them.
//!
//! ```no_run
//! # fn main() -> rawbridge_shimadzu::Result<()> {
//! let lcd = rawbridge_shimadzu::Reader::open("run.lcd")?;
//! for scan in 1..=lcd.len() {
//!     let s = lcd.spectrum(scan)?;
//!     let (mz, intensity) = &s.centroid;
//!     println!(
//!         "scan={scan} ms{} rt={}s precursor={:?} peaks={}",
//!         lcd.ms_level(scan),
//!         s.scan_time_ms / 1000.0,
//!         s.precursor_mz,
//!         mz.len().min(intensity.len())
//!     );
//! }
//! # Ok(())
//! # }
//! ```

mod error;
pub mod lcd;
pub mod quad;
mod reader;
pub mod scan;
mod smooth;
pub mod srm;

use rawbridge_core::time::wall_clock_to_iso8601;
use rawbridge_core::{AcquisitionType, RunInfo};

pub use error::{Error, Result};
pub use lcd::{Calibration, LcdFile, Polarity, QtofSpectrum};
pub use quad::QuadFile;
pub use reader::Reader;
pub use scan::ScanFile;
pub use srm::{SrmFile, SrmTransition};

/// The kind of mass spectrometer data in an `.lcd` file, by its storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LcdKind {
    /// `QTFL RawData`: LCMS-9030 Q-TOF ([`LcdFile`]).
    Qtof,
    /// `Mass Raw Data`: single quadrupole ([`QuadFile`]).
    SingleQuad,
    /// `TLM Raw Data`: triple-quadrupole SRM ([`SrmFile`]).
    Srm,
    /// `TLM Raw Data`: triple-quadrupole scans ([`ScanFile`]).
    TripleQuadScans,
    /// Anything else (IT-TOF, GC-MS, no MS data): [`LcdFile::open`] names it and refuses.
    Other,
}

/// Which reader opens `path`, by the data stream present. Storages alone do not decide it:
/// public files carry empty ones of other kinds (MTBLS1960, single quadrupole, has an empty
/// `TLM Raw Data`; PXD080316 and PXD080393, SRM, have an empty `QTFL RawData`).
pub fn kind(path: &std::path::Path) -> Result<LcdKind> {
    let mut c = cfb::open(path).map_err(|e| {
        Error::Malformed(format!("[Reader_Shimadzu] not an OLE2 compound file ({e})"))
    })?;
    Ok(if c.is_stream("/QTFL RawData/Mass Parameters") {
        LcdKind::Qtof
    } else if c.is_stream("/TLM Raw Data/MS Raw Data") {
        if srm::has_scans(&mut c) {
            LcdKind::TripleQuadScans
        } else {
            LcdKind::Srm
        }
    } else if c.is_stream("/Mass Raw Data/MS Raw Data") {
        LcdKind::SingleQuad
    } else {
        LcdKind::Other
    })
}

fn run_info(
    system_name: &str,
    analysis_date: Option<i64>,
    acquisition: AcquisitionType,
) -> RunInfo {
    let mut info = RunInfo::default();
    info.instrument_model = Some(system_name.trim().to_string()).filter(|s| !s.is_empty());
    info.start_time = analysis_date.map(wall_clock_to_iso8601);
    info.acquisition = acquisition;
    info
}
