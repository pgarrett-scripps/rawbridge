//! Sequential spectrum reading from one owned file handle.
//!
//! [`RawFileReader::open_path`] parses the file's structure and then drops
//! the handle it read it through, so a caller that wants spectra opens the
//! same path a second time and carries both. [`SpectrumReader`] keeps that
//! first handle and reads every scan through it.
//!
//! This is a convenience, not a faster decoder. Measured over 67,599 scans,
//! the second open is one syscall, and a scan loop spends its time on the
//! roughly two reads per peak that decoding a packet does, around 2,400 per
//! scan. Per-scan seeking was cut where cutting it pays, in
//! [`RawFileReader::file_len`], which this and the existing path both read
//! through; interposing anything on the reads themselves cost more than it
//! saved, so this holds a plain [`BufReader`].
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! for spectrum in rawbridge_thermo::iter_spectra_from_path("acquisition.raw", false)? {
//!     let spectrum = spectrum?;
//!     println!("scan {}: {} peaks", spectrum.scan_number, spectrum.mz.len());
//! }
//! # Ok(())
//! # }
//! ```

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};

use rawbridge_core::time::wall_clock_to_iso8601;
use rawbridge_core::{AcquisitionType, RunInfo, Software};

use crate::binary_reader::BinaryReader;
use crate::controller_data::read_instrument_names;
use crate::error::{Error, Result};
use crate::header::FileHeader;
use crate::pwiz::{instrument_model_type, InstrumentModelType};
use crate::raw_file_info::RawFileInfo;
use crate::reader::{read_controllers, FileHead};
use crate::spectrum::{SpectrumHeader, SpectrumRecord};
use crate::RawFileReader;

/// A `.raw` file opened once, read through the handle it was opened with.
///
/// The decoded values are exactly those of [`crate::try_extract_spectrum`]
/// and [`crate::try_iter_spectra`] on the same file.
pub struct SpectrumReader {
    raw: RawFileReader,
    source: BufReader<File>,
    path: PathBuf,
    info: RunInfo,
    warnings: Vec<String>,
    /// Reused across scans: each scan's peak block is read into it in one
    /// go and parsed from the bytes.
    scratch: Vec<u8>,
}

impl SpectrumReader {
    /// Open `path`, parse its structure, and keep the handle for reading
    /// scans, keeping neither per-scan record stream
    /// ([`crate::OpenOptions::default`]), which is 550 MiB and 10 million
    /// allocations less for a 136k-scan Orbitrap file.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, crate::OpenOptions::default())
    }

    /// [`Self::open`] with [`crate::OpenOptions`], for a caller that
    /// also wants the per-scan trailer or instrument-log records:
    /// [`crate::OpenOptions::with_records`] keeps both, at 550 MiB and 10
    /// million allocations more for a 136k-scan Orbitrap file. The spectra
    /// are the same either way.
    pub fn open_with(path: impl AsRef<Path>, options: crate::OpenOptions) -> Result<Self> {
        let path = path.as_ref();
        let result = (|| {
            let mut source = BufReader::new(File::open(path)?);
            let raw = RawFileReader::open_with(&mut source, options)?;
            let mut warnings = Vec::new();
            let info = run_info(&raw, &mut source, &mut warnings);
            Ok(Self {
                raw,
                source,
                path: path.to_path_buf(),
                info,
                warnings,
                scratch: Vec::new(),
            })
        })();
        result.map_err(|error: Error| {
            let mut context = crate::ErrorContext::new(crate::Operation::Open);
            context.path = Some(path.to_path_buf());
            error.with_context(context)
        })
    }

    /// The parsed file structure: scan index, scan events, run header and
    /// instrument metadata.
    pub fn raw(&self) -> &RawFileReader {
        &self.raw
    }

    /// The path this reader was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Instrument, software, start time and acquisition type, as the file states them.
    ///
    /// The type is `Dda` when a scan carries the data-dependent flag and `Srm` when every scan
    /// is an SRM scan. Data-independent runs state nothing.
    pub fn info(&self) -> RunInfo {
        self.info.clone()
    }

    /// Number of scans, the indices [`Self::read_spectrum`] takes. This counts native reads, not
    /// the spectra of the `rawbridge` crate.
    pub fn len(&self) -> usize {
        self.raw.num_scans as usize
    }

    /// True when the file has no scan.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Decode the scan at `idx` into a new record, as
    /// [`crate::try_extract_spectrum`] does.
    pub fn read_spectrum(&mut self, idx: u32, include_profile: bool) -> Result<SpectrumRecord> {
        let mut mz = Vec::new();
        let mut intensity = Vec::new();
        let header = self.read_spectrum_into(idx, include_profile, &mut mz, &mut intensity)?;
        Ok(header.into_record(mz, intensity))
    }

    /// Decode the scan at `idx` into caller-owned buffers, as
    /// [`crate::try_extract_spectrum_into`] does: `mz` and `intensity` are
    /// cleared and refilled, keeping their capacity, and are left empty on an
    /// error.
    pub fn read_spectrum_into(
        &mut self,
        idx: u32,
        include_profile: bool,
        mz: &mut Vec<f64>,
        intensity: &mut Vec<f32>,
    ) -> Result<SpectrumHeader> {
        crate::spectrum::try_extract_spectrum_into_with(
            &self.raw,
            &mut self.source,
            idx,
            include_profile,
            mz,
            intensity,
            &mut self.scratch,
        )
    }

    /// Iterate every scan without dropping failures, as
    /// [`crate::try_iter_spectra`] does. Each item corresponds to exactly one
    /// scan index.
    pub fn iter_spectra(
        &mut self,
        include_profile: bool,
    ) -> impl Iterator<Item = Result<SpectrumRecord>> + '_ {
        (0..self.raw.num_scans).map(move |idx| self.read_spectrum(idx, include_profile))
    }

    /// Turn this reader into an owning iterator over every scan, for a
    /// caller that wants the iterator to outlive the local binding.
    pub fn into_spectra(self, include_profile: bool) -> SpectrumIter {
        SpectrumIter {
            reader: self,
            include_profile,
            next_idx: 0,
        }
    }
}

/// Instrument, software, start time and acquisition type of an open file; see
/// [`SpectrumReader::info`]. What cannot be read is added to `warnings`.
pub fn run_info(
    raw: &RawFileReader,
    source: &mut BufReader<File>,
    warnings: &mut Vec<String>,
) -> RunInfo {
    let mut info = header_info(
        raw.version,
        &raw.header,
        &raw.seq_row.id,
        &raw.raw_file_info,
        source,
        warnings,
    )
    .info;
    let events = || (0..raw.num_scans as usize).filter_map(|i| raw.scan_event_at(i));
    if events().any(|e| e.preamble.is_dependent()) {
        info.acquisition = AcquisitionType::Dda;
    } else if events().next().is_some()
        && events().all(|e| e.preamble.scan_type() == Some(crate::ScanType::Srm))
    {
        info.acquisition = AcquisitionType::Srm;
    }
    if let Some(e) = &raw.status_log_error {
        warnings.push(format!("the instrument log is left out: {e}"));
    }
    info
}

/// The part of [`run_info`] that the file head and the instrument block hold.
fn header_info<R: Read + Seek>(
    version: u32,
    header: &FileHeader,
    sample_id: &str,
    raw_file_info: &RawFileInfo,
    source: &mut R,
    warnings: &mut Vec<String>,
) -> RunHead {
    let text = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let mut info = RunInfo::default();
    info.sample_id = text(sample_id);
    let mut model = InstrumentModelType::Unknown;
    let mut r = BinaryReader::new(source);
    let instrument = read_controllers(&mut r, version, raw_file_info).and_then(|controllers| {
        controllers
            .iter()
            .find(|c| c.is_ms_controller)
            .map(|c| read_instrument_names(&mut r, version, c.run_header_addr))
            .transpose()
    });
    match instrument {
        Ok(Some(i)) => {
            model = instrument_model_type(&i.name, &i.model);
            info.instrument_model = text(&i.model).or_else(|| text(&i.name));
            info.serial_number = text(&i.serial_number);
            info.software = text(&i.software_version)
                .map(|v| Software::new("Xcalibur", Some(v)))
                .into_iter()
                .collect();
        }
        Ok(None) => {}
        Err(e) => warnings.push(format!("the instrument block cannot be read: {e}")),
    }
    // A FILETIME of zero reads as 0.
    let created = header.audit_start.time;
    info.start_time = (created > 0.0).then(|| wall_clock_to_iso8601(created.floor() as i64));
    RunHead {
        info,
        model,
        has_pda: raw_file_info.has_pda(),
    }
}

/// What the head of a file tells about its run; see [`read_run_head`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RunHead {
    /// See [`read_run_info`].
    pub info: RunInfo,
    /// The instrument model as pwiz parses it.
    pub model: InstrumentModelType,
    /// Whether the file has a photodiode array detector.
    pub has_pda: bool,
}

/// Instrument, software and start time of the file at `path`, without opening the run: only the
/// blocks at the start of the file and the run headers are read, so the time and memory do not
/// grow with the number of scans.
///
/// The values are those of [`SpectrumReader::info`], except `acquisition`, which only the scan
/// events tell: it is always [`AcquisitionType::Unknown`]. A file whose scans cannot be read can
/// still give its information here. What cannot be read is added to `warnings`.
///
/// # Errors
///
/// The file cannot be read, or is not a RAW file of a known format.
pub fn read_run_info(path: impl AsRef<Path>, warnings: &mut Vec<String>) -> Result<RunInfo> {
    Ok(read_run_head(path, warnings)?.info)
}

/// [`read_run_info`] with the parsed instrument model and the detectors.
///
/// # Errors
///
/// As [`read_run_info`].
pub fn read_run_head(path: impl AsRef<Path>, warnings: &mut Vec<String>) -> Result<RunHead> {
    let path = path.as_ref();
    let result = (|| {
        let mut source = BufReader::new(File::open(path)?);
        let head = FileHead::read(&mut BinaryReader::new(&mut source))?;
        Ok(header_info(
            head.header.version,
            &head.header,
            &head.seq_row.id,
            &head.raw_file_info,
            &mut source,
            warnings,
        ))
    })();
    result.map_err(|error: Error| {
        let mut context = crate::ErrorContext::new(crate::Operation::Open);
        context.path = Some(path.to_path_buf());
        error.with_context(context)
    })
}

/// Owning iterator over every scan of one file, from
/// [`SpectrumReader::into_spectra`] or [`iter_spectra_from_path`].
///
/// Like [`crate::try_iter_spectra`], it yields one item per scan index and
/// does not stop at a failed scan; collect into `Result<Vec<_>>` to stop on
/// the first error.
pub struct SpectrumIter {
    reader: SpectrumReader,
    include_profile: bool,
    next_idx: u32,
}

impl SpectrumIter {
    /// The reader underneath, for the file's metadata.
    pub fn reader(&self) -> &SpectrumReader {
        &self.reader
    }

    /// Give the reader back, to read scans by index or into buffers.
    pub fn into_reader(self) -> SpectrumReader {
        self.reader
    }
}

impl Iterator for SpectrumIter {
    type Item = Result<SpectrumRecord>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next_idx >= self.reader.raw.num_scans {
            return None;
        }
        let idx = self.next_idx;
        self.next_idx += 1;
        Some(self.reader.read_spectrum(idx, self.include_profile))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.reader.raw.num_scans.saturating_sub(self.next_idx) as usize;
        (left, Some(left))
    }
}

impl ExactSizeIterator for SpectrumIter {}

/// Open `path` and iterate every scan from that one handle.
///
/// Equivalent to [`RawFileReader::open_path`] plus
/// [`crate::try_iter_spectra`] over a second handle on the same path, without
/// the second open.
pub fn iter_spectra_from_path(
    path: impl AsRef<Path>,
    include_profile: bool,
) -> Result<SpectrumIter> {
    Ok(SpectrumReader::open(path)?.into_spectra(include_profile))
}
