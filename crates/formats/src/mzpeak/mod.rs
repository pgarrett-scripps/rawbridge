//! Experimental mzPeak writer and reader (an msconvert-rs extra; ProteoWizard has no mzPeak).
//!
//! mzPeak is the HUPO-PSI columnar format for mass spectrometry data: Parquet tables in a
//! stored ZIP archive, indexed by `mzpeak_index.json`. This crate implements the draft
//! specification **0.9 (Draft 6)**, `HUPO-PSI/mzPeak-specification` at commit `c376de7`
//! (2026-12-08). The reference implementation (`HUPO-PSI/mzPeak`, Rust crate
//! `mzpeak_prototyping`) has no licence and is not on crates.io, so it cannot be a
//! dependency; this is an independent implementation with `parquet`/`arrow`.
//!
//! What is written:
//! - `spectra_data.parquet` (profile spectra) and `spectra_peaks.parquet` (centroid spectra)
//!   in the point layout: `spectrum_index`, `mz`, `intensity`, and ion mobility arrays when
//!   present. Arrays that do not fit the columns (other array types, other lengths, unsorted
//!   m/z, their own parameters or data processing) are stored losslessly as auxiliary arrays.
//! - `spectra_metadata.parquet` and the `scans`, `precursors`, `selected_ions` (and `products`)
//!   tables, with the usual parameters promoted to columns and the rest in `parameters`.
//! - The chromatogram tables, with time arrays stored in minutes as the specification requires.
//! - File-level metadata (instrument configurations, software, data processing, source files,
//!   samples, run) in `mzpeak_index.json`, with a SHA-512 checksum for every member.
//!
//! Precision follows msconvert's flags (`--mz32`, `--inten64`, ...); zlib, numpress and the other
//! mzML array codecs do not apply (Parquet compresses with zstd). Converting mzML to mzPeak and
//! back gives the same document at parity tier A (strict `msdiff`); see
//! `docs/differences/mzpeak.md` for what is not kept.

#![warn(missing_docs)]

mod arrowx;
mod meta;
mod params;
mod read;
mod tables;
mod write;
pub mod zip;

pub use read::{ChromatogramListMzPeak, SpectrumListMzPeak, read_mzpeak};
pub use write::write_mzpeak;

use rawbridge_msdata::io::{
    Error, Format, Progress, Reader, ReaderConfig, Result, WriteConfig, Writer,
};
use rawbridge_msdata::model::MSData;
use std::io::Write;
use std::path::Path;

/// The mzPeak specification version written to `metadata.version`.
pub const SPEC_VERSION: &str = "0.9.0";

/// Human-readable specification version, for help texts.
pub const SPEC_LABEL: &str = "0.9 Draft 6";

/// `--mzPeak` writer.
pub struct MzPeakWriter;

impl Writer for MzPeakWriter {
    fn format(&self) -> Format {
        Format::MzPeak
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        if config.format != Format::MzPeak {
            return Err(Error::Unsupported(format!(
                "[MzPeakWriter] cannot write format {}",
                config.format
            )));
        }
        write_mzpeak(msd, out, config, progress)
    }
}

/// mzPeak reader: a ZIP archive or a directory holding `mzpeak_index.json`. Registered after
/// every pwiz reader, so it only sees inputs no pwiz reader accepts.
pub struct ReaderMzPeak;

impl Reader for ReaderMzPeak {
    fn type_name(&self) -> &'static str {
        "mzPeak"
    }

    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str> {
        let p = Path::new(path);
        let zip = head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06");
        ((zip || p.is_dir()) && read::Archive::is_mzpeak(p)).then_some("mzPeak")
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        _config: &ReaderConfig,
    ) -> Result<MSData> {
        if run_index != 0 {
            return Err(Error::Unsupported(
                "[Reader_mzPeak::read] multiple runs not supported".into(),
            ));
        }
        read_mzpeak(Path::new(path))
    }
}

#[cfg(test)]
mod tests;
