// Original work (Apache-2.0). Plays the role of pwiz's vendor_api `RawFile`
// (which wraps Thermo's RawFileReader and is not opened by this project) on top of the open
// rawbridge-thermo reader. Every layout fact used here beyond the rawbridge-thermo API comes from
// black-box study of RAW files against oracle output; each is noted where it is used.

//! Per-file and per-scan access to a Thermo RAW file, shaped like the vendor API pwiz calls.

use crate::adapters::thermo::detail::{
    InstrumentModelType, IonizationType, MassAnalyzerType, PolarityType, ScanType, activation,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::{optional, warn};
use rawbridge_thermo::controller_data::PdaScanInfo;
use rawbridge_thermo::generic_data::StoredRecord;
use rawbridge_thermo::scan_event::{Reaction, ScanEvent};
use rawbridge_thermo::scan_index::ScanIndexEntry;
use rawbridge_thermo::{OpenOptions, RawFileReader};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// pwiz vendor_api `ControllerType`, numbered as in the RAW controller table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerType {
    /// Mass spectrometer (table type 0).
    Ms,
    /// Table type 2: pump pressure controllers in the qehf-dda and lumos-dda fixtures, for
    /// which the oracle writes "Pump Pressure n" chromatograms.
    Type2,
    /// Table type 4: pump controllers in the hcdot-phospho fixture, for which the oracle writes
    /// no spectra and no chromatograms; in MSV000096510 (Q Exactive Focus, table
    /// [5, 4, 5, 0, 3]) the oracle writes its 10616 points as the "CAD 1" chromatogram.
    Type4,
    /// Table type 3: a photodiode array detector (MSV000096510, a Vanquish PDA: its 10801 scans
    /// are the oracle's "PDA 1" chromatogram and its 10801 `controllerType=4` spectra).
    Pda,
    /// Table type 5: Thermo `Device.Other` (RawFileReader numbering MS 0, MSAnalog 1, Analog 2,
    /// UV 3, Pda 4, Other 5; pwiz's 64-bit `Controller_Other`). Seen last-but-one in the
    /// PXD028735 Q Exactive HF-X and deephela Exploris 480 files ([2, 2, 5, 0]). pwiz's
    /// ChromatogramList_Thermo has no case for `Controller_Other`, so it writes nothing for it.
    Other,
}

/// One entry of the RAW controller table.
#[derive(Clone, Debug)]
pub struct Controller {
    /// Device type.
    pub type_: ControllerType,
    /// Run header address.
    pub addr: u64,
}

/// pwiz vendor_api `InstrumentData` (the fields Reader_Thermo uses).
#[derive(Clone, Debug, Default)]
pub struct InstrumentData {
    /// Instrument name.
    pub name: String,
    /// Instrument model string.
    pub model: String,
    /// Serial number.
    pub serial_number: String,
    /// Acquisition software version.
    pub software_version: String,
}

/// An open RAW file shared by the spectrum and chromatogram lists (pwiz `RawFilePtr`).
pub struct RawFile {
    /// The rawbridge-thermo reader (scan index, events, trailers).
    pub raw: RawFileReader,
    path: PathBuf,
    pool: Mutex<Vec<BufReader<File>>>,
    /// InstID block of the MS controller.
    pub instrument_data: InstrumentData,
    /// Parsed instrument model.
    pub model: InstrumentModelType,
    /// Decimal places of masses in filter strings.
    pub filter_mass_precision: usize,
    /// Controller table, in file order.
    pub controllers: Vec<Controller>,
    method_text: std::sync::OnceLock<Option<String>>,
    /// The event whose calibration each scan's profile has, found when a profile is first read.
    calibration: std::sync::OnceLock<Vec<u32>>,
    /// How many [`ScanInfo`]s were built: lets a test prove a list reads the file in a bounded
    /// number of passes (review finding 3: SRM chromatograms were quadratic).
    scan_info_builds: std::sync::atomic::AtomicUsize,
    pda: std::sync::OnceLock<Vec<PdaController>>,
    /// Keys of the warnings given ([`RawFile::warn_first`]).
    warned: Mutex<std::collections::HashSet<&'static str>>,
}

/// A photodiode array detector whose spectra can be read.
pub struct PdaController {
    /// Position in [`RawFile::controllers`].
    pub controller: usize,
    /// Number among the detectors of its type, from 1.
    pub number: usize,
    /// Its scans.
    pub scans: Vec<PdaScanInfo>,
}

/// Size of a version 64+ RunHeader: SampleInfo (592), 13 file names (13 x 520) with two
/// doubles before the seventh (16), ten u32 (40), seven u64 addresses (56), two u32 (8), the
/// own address (8) and 96 unread bytes. Matches rawbridge-thermo's RunHeader reader.
const RUN_HEADER_SIZE_V64: u64 = 592 + 13 * 520 + 16 + 40 + 56 + 8 + 8 + 96;
/// Size of a version 63 RunHeader: SampleInfo, the file names and ten u32 (PXD020246: the TSQ
/// Quantum instrument block starts right after).
const RUN_HEADER_SIZE_V63: u64 = 592 + 13 * 520 + 16 + 40;
fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

fn raw_error(context: &str, e: rawbridge_thermo::Error) -> Error {
    Error::Malformed(format!("[Reader_Thermo] {context}: {e}"))
}

impl RawFile {
    /// Opens `path` (pwiz `RawFile::create`).
    pub fn open(path: &Path) -> Result<RawFile> {
        let file = File::open(path)?;
        // the trailer records are read when a scan needs one (`RawFile::trailer`): kept, they
        // take gigabytes on a run of some 100,000 scans
        let raw = RawFileReader::open_with(BufReader::new(file), OpenOptions::default())
            .map_err(|e| raw_error("cannot open RAW file", e))?;
        if !(57..=66).contains(&raw.version) {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] Thermo RAW file format version {} is not supported: only versions 57, 60 and 62 to 66 have been qualified against ProteoWizard",
                raw.version
            )));
        }
        // SRM/flat-peak files (TSQ) carry no per-scan events: each scan's event is a template
        // named by its scan index entry (rawbridge-thermo `scan_event_at`)
        if raw.scan_index.len() != raw.num_scans as usize
            || (0..raw.scan_index.len()).any(|i| raw.scan_event_at(i).is_none())
        {
            return Err(malformed(
                "[Reader_Thermo] incomplete RAW scan index or scan events",
            ));
        }
        let mut f = BufReader::new(File::open(path)?);
        let own = raw.run_header.own_addr;
        let filter_mass_precision = raw.run_header.filter_mass_precision;
        if !(0..=10).contains(&filter_mass_precision) {
            return Err(malformed(format!(
                "[Reader_Thermo] implausible filter mass precision {filter_mass_precision}"
            )));
        }
        let run_header_size = if raw.version < 64 {
            RUN_HEADER_SIZE_V63
        } else {
            RUN_HEADER_SIZE_V64
        };
        let instrument_data = read_inst_id(&mut f, own + run_header_size)?;
        if raw.version < 64 {
            let srm_layout = v63_layout_verified(
                raw.flat_peaks,
                raw.scan_events.is_empty(),
                raw.run_header.ntrailer,
                !raw.scan_event_templates.is_empty(),
            );
            let srm = raw.scan_format.is_flat();
            if raw.flat_peaks != srm_layout {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] RAW format {} from a {:?}: the scan data layout is not the one of its format",
                    raw.version, instrument_data.model
                )));
            }
            if !old_format_verified(&instrument_data.model, raw.version, srm) {
                warn(&format!(
                    "[Reader_Thermo] RAW format {} from a {:?} was not compared with msconvert's output: only LTQ (57 to 63), LTQ Orbitrap (60 to 63), LTQ FT (62), and LTQ XL, LTQ Velos, LTQ FT Ultra, LTQ Orbitrap Discovery, LTQ Orbitrap XL, and TSQ Quantum and Vantage SRM (63) were",
                    raw.version, instrument_data.model
                ));
            }
        }
        let controllers = if raw.version < 64 {
            let preamble = &raw.raw_file_info.preamble;
            let mut out = Vec::new();
            for (&addr, &t) in preamble
                .run_header_addrs
                .iter()
                .zip(&preamble.controller_types)
            {
                if addr != 0 {
                    out.push(Controller {
                        type_: controller_type(out.len(), t),
                        addr,
                    });
                }
            }
            check_ms_controller(&raw, out)?
        } else {
            read_controller_table(&mut f, &raw)?
        };
        // pwiz's model detection (the LTQ Velos / LTQ name hack included), shared with the
        // rawbridge spectra API.
        let model = rawbridge_thermo::pwiz::instrument_model_type(
            &instrument_data.name,
            &instrument_data.model,
        );
        Ok(RawFile {
            raw,
            path: path.to_path_buf(),
            pool: Mutex::new(vec![f]),
            instrument_data,
            model,
            filter_mass_precision: filter_mass_precision as usize,
            controllers,
            method_text: std::sync::OnceLock::new(),
            calibration: std::sync::OnceLock::new(),
            scan_info_builds: std::sync::atomic::AtomicUsize::new(0),
            pda: std::sync::OnceLock::new(),
            warned: Mutex::default(),
        })
    }

    /// Prints `msg` the first time a warning with this `key` is given for the file.
    pub fn warn_first(&self, key: &'static str, msg: impl FnOnce() -> String) {
        let new = self
            .warned
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key);
        if new {
            warn(&msg());
        }
    }

    /// The photodiode array detectors. One whose index or first scan cannot be read is left out
    /// with a warning: no MS spectrum needs it.
    pub fn pda_controllers(&self) -> &[PdaController] {
        self.pda.get_or_init(|| {
            let of_type = |(_, c): &(usize, &Controller)| c.type_ == ControllerType::Pda;
            self.controllers
                .iter()
                .enumerate()
                .filter(of_type)
                .enumerate()
                .filter_map(|(n, (controller, _))| {
                    let scans = self.with_source(|src| {
                        let scans = self.raw.pda_index(src, controller).map_err(|e| {
                            Error::Unsupported(format!("controller {controller}: {e}"))
                        })?;
                        if let Some(first) = scans.first() {
                            self.raw.pda_spectrum(src, controller, first).map_err(|e| {
                                Error::Unsupported(format!("controller {controller}: {e}"))
                            })?;
                        }
                        Ok(scans)
                    });
                    let number = n + 1;
                    optional(
                        &format!(
                            "[Reader_Thermo] spectra and chromatogram of the detector PDA {number}"
                        ),
                        scans,
                    )
                    .map(|scans| PdaController {
                        controller,
                        number,
                        scans,
                    })
                })
                .collect()
        })
    }

    /// The embedded instrument method text, if any.
    pub fn instrument_method_text(&self) -> Option<&str> {
        self.method_text
            .get_or_init(|| {
                self.with_source(|src| Ok(self.raw.instrument_method_text(src)))
                    .ok()
                    .flatten()
            })
            .as_deref()
    }

    /// pwiz `getIsolationWidth(scanSegment, scanEvent)`: the "Isolation Width:" of a scan event
    /// in the method's "Segment N Information" / "Scan Event Details:" listing (LTQ-style
    /// method text), 0 when not found.
    pub fn isolation_width_from_method(&self, segment: i32, event: i32) -> f64 {
        self.instrument_method_text()
            .and_then(|m| method_isolation_width(m, segment, event))
            .unwrap_or(0.0)
    }

    /// pwiz `getDefaultIsolationWidth(scanSegment, msLevel)`: the "MSn Isolation Width:" the method
    /// lists after a segment's scan events, 0 when not found (PXD000967: 3.00 gives the oracle's
    /// offsets of 1.5; PXD000874 has one list per segment).
    pub fn default_isolation_width(&self, segment: i32, ms_level: i32) -> f64 {
        self.instrument_method_text()
            .and_then(|m| {
                let tag = format!("MS{ms_level} Isolation Width:");
                method_scan_events(m, segment)?
                    .lines()
                    .find_map(|line| line.trim().strip_prefix(&tag)?.trim().parse().ok())
            })
            .unwrap_or(0.0)
    }

    /// pwiz `calculateIsolationMzWithOffset(scan, reported)`: the center of the isolation window.
    /// Of a scan with a description pwiz takes the offset from the instrument method, which is not
    /// ported (no such file at hand): a warning says so when the scan has an offset.
    pub fn isolation_center_mz(&self, scan: u32, reported_mz: f64) -> f64 {
        let Some(trailer) = self.raw.scan_trailer(scan) else {
            return reported_mz;
        };
        if trailer.has_scan_description && trailer.isolation_offset_mz.is_some_and(|o| o != 0.0) {
            self.warn_first("isolation offset", || {
                format!(
                    "[SpectrumList_Thermo] isolation window center without the scan's isolation offset, first in scan {scan}: the scan has a description, and the method that says whether the reported m/z includes the offset is not read"
                )
            });
        }
        trailer.isolation_center_mz(reported_mz)
    }

    /// Whether the file has instrument method text.
    pub fn has_method_text(&self) -> bool {
        self.instrument_method_text().is_some()
    }

    /// Whether the method text lists the scan events of `segment`.
    pub fn method_lists_scan_events(&self, segment: i32) -> bool {
        self.instrument_method_text()
            .is_some_and(|m| method_scan_events(m, segment).is_some())
    }

    /// Runs `f` with a file handle from the pool (one per concurrent caller).
    pub fn with_source<T>(&self, f: impl FnOnce(&mut BufReader<File>) -> Result<T>) -> Result<T> {
        let taken = self.pool.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let mut src = match taken {
            Some(s) => s,
            None => BufReader::new(File::open(&self.path)?),
        };
        let result = f(&mut src);
        self.pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(src);
        result
    }

    /// Number of controllers of a type (pwiz `getNumberOfControllersOfType`).
    pub fn number_of_controllers_of_type(&self, t: ControllerType) -> usize {
        self.controllers.iter().filter(|c| c.type_ == t).count()
    }

    /// First scan number.
    pub fn first_scan(&self) -> u32 {
        self.raw.run_header.sample_info.first_scan_number
    }

    /// Last scan number (pwiz `getLastScanNumber` for the MS controller).
    pub fn last_scan(&self) -> u32 {
        self.raw.run_header.sample_info.last_scan_number
    }

    /// Zero-based scan index of a scan number.
    pub fn idx(&self, scan: u32) -> Result<usize> {
        scan.checked_sub(self.first_scan())
            .map(|i| i as usize)
            .filter(|&i| i < self.raw.scan_index.len())
            .ok_or_else(|| malformed(format!("[Reader_Thermo] scan {scan} out of range")))
    }

    /// File creation time (pwiz `getCreationDate`): the FileHeader audit-start time, a
    /// local wall-clock time stored as a FILETIME. Observed to equal the oracle's
    /// startTimeStamp (truncated to seconds) on every fixture.
    pub fn creation_time(&self) -> f64 {
        self.raw.header.audit_start.time
    }

    /// Sample ID (pwiz `getSampleID`): the sequence row ID.
    pub fn sample_id(&self) -> &str {
        &self.raw.seq_row.id
    }

    /// Scan event for a scan number.
    pub fn event(&self, scan: u32) -> Result<&ScanEvent> {
        let idx = self.idx(scan)?;
        self.raw
            .scan_event_at(idx)
            .ok_or_else(|| malformed("[Reader_Thermo] scan without a scan event"))
    }

    /// The calibration coefficients of a scan's profile. As in msconvert, often an earlier scan's
    /// that are within 0.01 of the scan's own ([`rawbridge_thermo::msconvert_calibration_events`]).
    fn calibration(&self, scan: u32) -> Result<&[f64]> {
        let own = self.event(scan)?;
        let from = self
            .calibration
            .get_or_init(|| rawbridge_thermo::msconvert_calibration_events(&self.raw.scan_events))
            .get(self.idx(scan)?)
            .and_then(|&at| self.raw.scan_events.get(at as usize))
            .unwrap_or(own);
        Ok(&from.coefficients)
    }

    /// Scan index entry for a scan number.
    pub fn index_entry(&self, scan: u32) -> Result<&ScanIndexEntry> {
        Ok(&self.raw.scan_index[self.idx(scan)?])
    }

    /// Retention time in minutes (pwiz `rt`).
    pub fn rt(&self, scan: u32) -> Result<f64> {
        Ok(self.index_entry(scan)?.start_time)
    }

    /// MS order of a scan (pwiz `getMSOrder`).
    pub fn ms_order(&self, scan: u32) -> Result<i32> {
        ms_order(self.event(scan)?, scan)
    }

    /// Scan type of a scan (pwiz `getScanType`).
    pub fn scan_type(&self, scan: u32) -> Result<ScanType> {
        scan_type(self.event(scan)?, scan)
    }

    /// Trailer record of a scan, read from the file; `None` when the file has none for it.
    pub fn trailer(&self, scan: u32) -> Result<Option<StoredRecord<'_>>> {
        match self.with_source(|src| Ok(self.raw.read_scan_parameters(src, scan)))? {
            Ok(p) => Ok(Some(p)),
            Err(rawbridge_thermo::Error::InvalidScanNumber(_)) => Ok(None),
            Err(e) => Err(raw_error(&format!("scan {scan} trailer"), e)),
        }
    }

    /// pwiz `getTrailerExtraValueLong(scan, label, default)`.
    pub fn trailer_long(&self, scan: u32, label: &str, default: i64) -> Result<i64> {
        Ok(self
            .trailer(scan)?
            .and_then(|t| t.get(label).and_then(|v| v.as_f64()))
            .map(|v| v as i64)
            .unwrap_or(default))
    }

    /// The analyzer of a scan as pwiz's vendor API reports it.
    pub fn mass_analyzer(&self, event: &ScanEvent, entry: &ScanIndexEntry) -> MassAnalyzerType {
        // analyzer byte 6 (RawFileReader's "any"), on the SRM scans of TSQ Altis files: the
        // oracle gives those scans the triple-quadrupole configuration (PXD072595,
        // --srmAsSpectra), so it is read as the TQMS analyzer
        // (SRM scans only: `check_analyzer_byte` refuses byte 6 on any other scan type)
        let srm = scan_type(event, 0).ok() == Some(ScanType::Srm);
        let analyzer = match event.preamble.bytes.get(40) {
            Some(6) if srm => Some(rawbridge_thermo::Analyzer::TQMS),
            // an LCQ names no analyzer; the oracle gives its scans the ion-trap configuration
            Some(6) if is_lcq(entry) => Some(rawbridge_thermo::Analyzer::ITMS),
            _ => event.preamble.analyzer(),
        };
        rawbridge_thermo::pwiz::mass_analyzer_type(analyzer, self.model)
    }

    /// pwiz `getMassList(scan, "", Cutoff_None, 0, 0, centroid)`: the scan's peaks.
    ///
    /// Centroid scans, and profile scans when `centroid` is set, give the stored centroid
    /// list. Profile scans otherwise give the stored profile signal with the zero-intensity
    /// points RawFileReader adds around it (see [`pad_profile`]).
    pub fn mass_list(&self, scan: u32, centroid: bool) -> Result<(Vec<f64>, Vec<f64>)> {
        let idx = self.idx(scan)? as u32;
        let event = self.event(scan)?;
        let profile_scan = match event.preamble.scan_mode() {
            Some(rawbridge_thermo::ScanMode::Profile) => true,
            Some(rawbridge_thermo::ScanMode::Centroid) => false,
            None => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: unreadable profile/centroid byte in the scan event"
                )));
            }
            Some(m) => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: scan mode {m:?} (preamble byte 5 = {}) is not verified against ProteoWizard",
                    event.preamble.bytes.get(5).copied().unwrap_or(0)
                )));
            }
        };
        self.with_source(|src| {
            if profile_scan {
                let packet = self
                    .raw
                    .read_scan(src, scan)
                    .map_err(|e| raw_error(&format!("scan {scan}"), e))?;
                let Some(profile) = &packet.profile else {
                    return Err(Error::Unsupported(format!(
                        "[Reader_Thermo] scan {scan}: profile scan without a decoded profile packet"
                    )));
                };
                {
                    if !centroid {
                        let coefficients = self.calibration(scan)?;
                        rawbridge_thermo::validate_profile_calibration(
                            coefficients,
                            self.raw.scan_analyzer(idx as usize),
                        )
                        .map_err(|e| raw_error(&format!("scan {scan}"), e))?;
                        return pad_profile(profile, coefficients, scan);
                    }
                    // Vendor centroiding returns the stored centroid list (verified against
                    // pwiz's -centroid.mzML references for FT scans). Ion-trap profile scans
                    // store none: RawFileReader centroids them itself, which is not available.
                    let has_signal = profile
                        .chunks
                        .iter()
                        .any(|c| c.signal.iter().any(|&v| v != 0.0));
                    if packet.peaks.is_empty() && has_signal {
                        return Err(Error::Unsupported(format!(
                            "[Reader_Thermo] scan {scan}: vendor centroiding of a profile scan without a stored centroid list (ion trap) is not available"
                        )));
                    }
                }
            }
            let a = rawbridge_thermo::try_extract_spectrum_arrays(&self.raw, src, idx, false)
                .map_err(|e| raw_error(&format!("scan {scan}"), e))?;
            if a.dropped_peaks != 0 {
                return Err(malformed(format!(
                    "[Reader_Thermo] scan {scan}: {} invalid peaks (non-finite or nonpositive m/z or intensity); refusing a spectrum with silently removed peaks",
                    a.dropped_peaks
                )));
            }
            Ok((a.mz, a.intensity))
        })
    }

    /// The (m/z, intensity) points RawFileReader sums for a mass range chromatogram: the stored centroids,
    /// or the profile of a scan that stores none (an ion trap's). They add up to the scan's total ion
    /// current, in single precision, on every ion-trap profile scan of the public LTQ and LTQ Velos
    /// files. No SIM or SRM scan of that kind with msconvert's output is known, so a warning says it.
    pub fn range_points(&self, scan: u32) -> Result<Vec<(f64, f64)>> {
        let context = |e| raw_error(&format!("scan {scan}"), e);
        self.with_source(|src| {
            if self.raw.scan_format != rawbridge_thermo::ScanDataFormat::PacketHeader {
                // read_scan_peaks: TSQ files keep flat peak records, not packets
                let peaks = self.raw.read_scan_peaks(src, scan).map_err(context)?;
                return Ok(peaks.iter().map(|p| (p.mz, f64::from(p.intensity))).collect());
            }
            let packet = self.raw.read_scan(src, scan).map_err(context)?;
            let Some(profile) = packet.profile.as_ref().filter(|_| packet.peaks.is_empty()) else {
                return Ok(packet.peaks.iter().map(|p| (p.mz, f64::from(p.intensity))).collect());
            };
            let (mz, intensity) = pad_profile(profile, self.calibration(scan)?, scan)?;
            if intensity.iter().any(|&v| v != 0.0) {
                self.warn_first("profile chromatogram", || {
                    format!(
                        "[ChromatogramList_Thermo] SIM or SRM chromatogram summed from profiles, first in scan {scan}: the scans have no centroids, and no such file was compared with msconvert's output"
                    )
                });
            }
            Ok(mz.into_iter().zip(intensity).collect())
        })
    }

    /// Whether profile scan `scan` has a centroid list in the file; `None` for a scan that is not
    /// a profile scan. FT scans store one, ion-trap profile scans do not. A profile without any
    /// signal has no centroids to store and counts as stored.
    pub fn stores_centroids(&self, scan: u32) -> Result<Option<bool>> {
        if self.event(scan)?.preamble.scan_mode() != Some(rawbridge_thermo::ScanMode::Profile) {
            return Ok(None);
        }
        let context = |e| raw_error(&format!("scan {scan}"), e);
        self.with_source(|src| {
            if self.raw.scan_format != rawbridge_thermo::ScanDataFormat::PacketHeader {
                return Ok(Some(false));
            }
            if !self
                .raw
                .read_peaks_only(src, scan)
                .map_err(context)?
                .is_empty()
            {
                return Ok(Some(true));
            }
            let packet = self.raw.read_scan(src, scan).map_err(context)?;
            Ok(Some(!packet.profile.is_some_and(|p| {
                p.chunks.iter().any(|c| c.signal.iter().any(|&v| v != 0.0))
            })))
        })
    }

    /// Builds the [`ScanInfo`] of a scan (pwiz `getScanInfo`).
    pub fn scan_info(&self, scan: u32) -> Result<ScanInfo<'_>> {
        self.scan_info_builds
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ScanInfo::new(self, scan)
    }

    /// The SRM events of the acquisition method no scan was recorded for (a run stopped before
    /// their segment): each filter string with its scan info, whose scan number, index entry and
    /// trailer are those of the first scan and mean nothing. Only files without per-scan events
    /// have them. An event that cannot be read is left out.
    pub(crate) fn unrecorded_srm_events(&self) -> Vec<(String, ScanInfo<'_>)> {
        let raw = &self.raw;
        let recorded: std::collections::HashSet<(usize, usize)> = raw
            .scan_index
            .iter()
            .map(|e| (e.scan_segment as usize, e.scan_event as usize))
            .collect();
        let mut out = Vec::new();
        for (segment, events) in raw.scan_event_templates.iter().enumerate() {
            for (n, event) in events.iter().enumerate() {
                let first = self.first_scan();
                if recorded.contains(&(segment, n))
                    || !matches!(scan_type(event, first), Ok(ScanType::Srm))
                {
                    continue;
                }
                let mut filter = String::new();
                let rendered = raw.render_template_filter(event, &mut |_, _| (), &mut filter);
                match ScanInfo::with_event(self, first, event) {
                    Ok(info) if rendered.is_ok() => out.push((filter, info)),
                    _ => self.warn_first("unrecorded srm", || {
                        "[Reader_Thermo] a transition no scan was recorded for cannot be read; msconvert writes an empty chromatogram for it".into()
                    }),
                }
            }
        }
        out
    }

    /// How many scan infos were built so far (see `scan_info_builds`).
    #[cfg(test)]
    pub(crate) fn scan_info_build_count(&self) -> usize {
        self.scan_info_builds
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// A segment's part of LTQ-style method text from "Scan Event Details:" on. A method of one segment
/// may have no "Segment 1 Information" heading (PXD000594).
fn method_scan_events(method: &str, segment: i32) -> Option<&str> {
    let details = |text: &'_ str| text.find("Scan Event Details:");
    if segment == 1 && !method.contains("Segment 1 Information") {
        return details(method).map(|at| &method[at..]);
    }
    let seg_header = format!("Segment {segment} Information");
    let seg_start = method.find(&seg_header)?;
    let rest = &method[seg_start + seg_header.len()..];
    let rest = match rest.find("Segment ") {
        Some(end) if rest[end..].contains(" Information") => {
            let next = rest[end..]
                .find(" Information")
                .map(|i| end + i)
                .unwrap_or(rest.len());
            &rest[..next]
        }
        _ => rest,
    };
    details(rest).map(|at| &rest[at..])
}

/// Isolation width of `event` in `segment` from LTQ-style method text.
pub fn method_isolation_width(method: &str, segment: i32, event: i32) -> Option<f64> {
    let mut in_event = false;
    for line in method_scan_events(method, segment)?.lines().skip(1) {
        let t = line.trim();
        if let Some((n, _)) = t.split_once(':')
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
        {
            in_event = n.parse::<i32>().ok() == Some(event);
            continue;
        }
        if in_event && let Some(v) = t.strip_prefix("Isolation Width:") {
            return v.trim().parse().ok();
        }
    }
    None
}

fn read_pascal(f: &mut BufReader<File>) -> Result<String> {
    let mut b = [0u8; 4];
    f.read_exact(&mut b)?;
    let n = u32::from_le_bytes(b) as usize;
    if n > 4096 {
        return Err(malformed(
            "[Reader_Thermo] implausible string length in the InstID block",
        ));
    }
    let mut raw = vec![0u8; n * 2];
    f.read_exact(&mut raw)?;
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Ok(String::from_utf16_lossy(&units[..end]))
}

/// The InstID block that follows the MS RunHeader: three u32, then the pascal strings
/// name, model, serial number and software version (layout of the first two shared with
/// rawbridge-thermo; the next two observed to equal the oracle's serial number and Xcalibur
/// version on every fixture).
fn read_inst_id(f: &mut BufReader<File>, pos: u64) -> Result<InstrumentData> {
    f.seek(SeekFrom::Start(pos + 12))?;
    Ok(InstrumentData {
        name: read_pascal(f)?,
        model: read_pascal(f)?,
        serial_number: read_pascal(f)?,
        software_version: read_pascal(f)?,
    })
}

/// The controller table in RawFileInfo: 16-byte entries (u32 device type, u32 controller
/// index, u64 run header address) whose addresses rawbridge-thermo reads as `run_header_addrs`.
/// Located by matching those addresses in the file head (consumer-side parse pending an
/// upstream API). See [`ControllerType`] for the accepted types.
fn read_controller_table(f: &mut BufReader<File>, raw: &RawFileReader) -> Result<Vec<Controller>> {
    let addrs: Vec<u64> = raw
        .raw_file_info
        .preamble
        .run_header_addrs
        .iter()
        .copied()
        .take(raw.raw_file_info.preamble.controller_count.max(1) as usize)
        .collect();
    if addrs.is_empty() || addrs.contains(&0) {
        return Err(malformed("[Reader_Thermo] empty controller table"));
    }
    let head_len = raw.data_addr.min(1 << 20) as usize;
    let mut head = vec![0u8; head_len];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut head)?;
    let needle = addrs[0].to_le_bytes();
    let u32_at = |p: usize| u32::from_le_bytes(head[p..p + 4].try_into().expect("4 bytes"));
    let u64_at = |p: usize| u64::from_le_bytes(head[p..p + 8].try_into().expect("8 bytes"));
    let mut found = None;
    // Device types are RawFileReader `Device` values (0-5 seen, see [`ControllerType`]).
    let mut p = 8;
    while p + 16 * addrs.len() <= head.len() {
        if head[p..p + 8] == needle
            && (0..addrs.len()).all(|k| {
                let e = p + 16 * k;
                u64_at(e) == addrs[k] && u32_at(e - 4) == k as u32 && u32_at(e - 8) < 256
            })
        {
            found = Some(p);
            break;
        }
        p += 1;
    }
    let p = found.ok_or_else(|| malformed("[Reader_Thermo] cannot locate the controller table"))?;
    // Only the table types seen in oracle fixtures are read: the type numbering differs
    // between pwiz's ControllerType and Thermo's Device enumerations for UV and PDA (table 3 is
    // a PDA, written by pwiz as controllerType=4).
    let mut out = Vec::with_capacity(addrs.len());
    for (k, &addr) in addrs.iter().enumerate() {
        out.push(Controller {
            type_: controller_type(k, u32_at(p + 16 * k - 8)),
            addr,
        });
    }
    check_ms_controller(raw, out)
}

/// The device type of controller `k` from its table entry. A type no file with msconvert output
/// has is left out like `Device.Other`, with a warning.
fn controller_type(k: usize, table_type: u32) -> ControllerType {
    match table_type {
        0 => ControllerType::Ms,
        2 => ControllerType::Type2,
        3 => ControllerType::Pda,
        4 => ControllerType::Type4,
        5 => ControllerType::Other,
        t => {
            warn(&format!(
                "[Reader_Thermo] device {k} left out: its type {t} is not known (0, 2, 3, 4 and 5 are)"
            ));
            ControllerType::Other
        }
    }
}

/// `out` when its first MS controller is the run header the decoder read. As pwiz, only that one is
/// read.
fn check_ms_controller(raw: &RawFileReader, out: Vec<Controller>) -> Result<Vec<Controller>> {
    let ms: Vec<&Controller> = out
        .iter()
        .filter(|c| c.type_ == ControllerType::Ms)
        .collect();
    if ms.is_empty() || ms[0].addr != raw.run_header.own_addr {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] {} MS controllers, or the decoder chose a run header (0x{:x}) other than the first MS controller's",
            ms.len(),
            raw.run_header.own_addr
        )));
    }
    if ms.len() > 1 {
        // pwiz's text (SpectrumList_Thermo.cpp)
        warn(
            "[SpectrumList_Thermo::createIndex] RAW file has multiple MS controllers; only the first one will be read.",
        );
    }
    Ok(out)
}

/// Profile signal as RawFileReader returns it: every stored bin plus the zero-intensity bins
/// around each chunk. The logic lives in rawbridge-thermo
/// ([`rawbridge_thermo::scan_data::Profile::padded_mz_intensity`]) so the rawbridge spectra API
/// returns the same points; this wraps its error with the scan number.
pub fn pad_profile(
    profile: &rawbridge_thermo::scan_data::Profile,
    coefficients: &[f64],
    scan: u32,
) -> Result<(Vec<f64>, Vec<f64>)> {
    profile
        .padded_mz_intensity(coefficients)
        .map_err(|e| malformed(format!("[Reader_Thermo] scan {scan}: {e}")))
}

/// MS order from a scan event (pwiz `MSOrder`; only MS1..MS8 are readable).
pub fn ms_order(event: &ScanEvent, scan: u32) -> Result<i32> {
    use rawbridge_thermo::MsPower as P;
    Ok(match event.preamble.ms_power() {
        Some(P::Ms1) => 1,
        Some(P::Ms2) => 2,
        Some(P::Ms3) => 3,
        Some(P::Ms4) => 4,
        Some(P::Ms5) => 5,
        Some(P::Ms6) => 6,
        Some(P::Ms7) => 7,
        Some(P::Ms8) => 8,
        _ => {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: unknown MS order in the scan event (neutral loss, neutral gain and parent scans cannot be read)"
            )));
        }
    })
}

/// Scan type from a scan event (pwiz `ScanType`).
pub fn scan_type(event: &ScanEvent, scan: u32) -> Result<ScanType> {
    use rawbridge_thermo::ScanType as S;
    Ok(match event.preamble.scan_type() {
        Some(S::Full) => ScanType::Full,
        Some(S::Zoom) => ScanType::Zoom,
        Some(S::Sim) => ScanType::Sim,
        Some(S::Srm) => ScanType::Srm,
        Some(S::Crm) => ScanType::Crm,
        Some(S::Q1) => ScanType::Q1,
        Some(S::Q3) => ScanType::Q3,
        _ => {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: unknown scan type in the scan event"
            )));
        }
    })
}

/// Activation of a reaction as pwiz's flags. Only the words verified against oracle fixtures are read
/// ([`Reaction::activation`], shared with the library), and a chained one only as the supplemental
/// step of EThcD and ETciD.
fn reaction_activation(reaction: &Reaction, scan: u32) -> Result<u32> {
    use rawbridge_thermo::Activation as A;
    // IRMPD (MSV000099804, `@modeC` in the filter string) has no activation in pwiz: CID in the
    // oracle's spectra, with the reaction's energy
    // TSQ SRM reactions (PXD072595, PXD064022): no activation in the oracle's filter
    // strings, and CID with the reaction's energy in its spectra, pwiz's default for an
    // unknown activation; accepted on SRM scans only (see `build_precursors`)
    if reaction.unknown_long1 == 12 {
        return Ok(activation::UNKNOWN);
    }
    Ok(
        match reaction.activation().filter(|_| !reaction.is_chained()) {
            Some(A::CID) => activation::CID,
            Some(A::ECD) => activation::ECD,
            Some(A::ETD) => activation::ETD,
            Some(A::HCD) => activation::HCD,
            Some(A::PTR) => activation::PTR,
            Some(A::UVPD) => activation::UVPD,
            Some(A::IRMPD) => activation::UNKNOWN,
            _ => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: reaction activation word {} is not supported (only the verified words 1 CID, 5 ECD, 9 ETD, 11 HCD, 17 PTR, 23 UVPD and 29 IRMPD are read)",
                    reaction.unknown_long1
                )));
            }
        },
    )
}

/// pwiz vendor_api `PrecursorInfo`.
#[derive(Clone, Debug)]
pub struct PrecursorInfo {
    /// MS level of the scan the precursor was isolated from.
    pub ms_level: i32,
    /// Isolation m/z.
    pub isolation_mz: f64,
    /// Full isolation width.
    pub isolation_width: f64,
    /// Activation flags.
    pub activation_type: u32,
    /// Activation energy.
    pub activation_energy: f64,
    /// Charge state, 0 when unknown.
    pub charge_state: i64,
    /// Monoisotopic m/z, 0 when unknown.
    pub monoisotopic_mz: f64,
}

/// pwiz vendor_api `ScanInfo`: the metadata of one scan.
pub struct ScanInfo<'a> {
    raw: &'a RawFile,
    /// Scan number.
    pub scan: u32,
    /// Scan event.
    pub event: &'a ScanEvent,
    /// Scan index entry.
    pub entry: &'a ScanIndexEntry,
    trailer: Option<StoredRecord<'a>>,
    /// MS order.
    pub ms_order: i32,
    /// Scan type.
    pub scan_type: ScanType,
    /// Precursors, lowest MS level first.
    pub precursors: Vec<PrecursorInfo>,
    /// SPS MS3 (pwiz `isSPS`).
    pub is_sps: bool,
    /// More than one SPS mass in the trailer.
    several_sps_masses: bool,
    /// Multiplexed (MSX) MS2.
    pub is_msx: bool,
    /// pwiz `supplementalActivationType`: HCD for EThcD, CID for ETciD, else unknown.
    pub supplemental_activation_type: u32,
    /// pwiz `supplementalActivationEnergy`: the supplemental reaction's energy.
    pub supplemental_activation_energy: f64,
}

/// Flat-peak scan data (TSQ, or a file whose first scan record is under 100 bytes) is not the
/// packet layout `read_scan` decodes. SRM, CRM, Q1 and Q3 scans pass here and are refused by
/// the spectrum and chromatogram lists with their own message.
fn check_flat_peak_scan(flat_peaks: bool, scan_type: ScanType, scan: u32) -> Result<()> {
    if flat_peaks
        && !matches!(
            scan_type,
            ScanType::Srm | ScanType::Crm | ScanType::Q1 | ScanType::Q3
        )
    {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {scan}: Thermo flat-peak (TSQ) scan data of a {scan_type:?} scan is not supported"
        )));
    }
    Ok(())
}

/// Format 63 is read only in the layout PXD020246 (TSQ Quantum) verifies: flat peak records,
/// no per-scan events, no trailer, and a scan event template table.
fn v63_layout_verified(
    flat_peaks: bool,
    no_scan_events: bool,
    ntrailer: u32,
    has_templates: bool,
) -> bool {
    flat_peaks && no_scan_events && ntrailer == 0 && has_templates
}

/// Whether an oracle verifies RAW formats below 64 from this instrument model; `srm` for SRM
/// packets. The files are listed in docs/differences/reader-thermo.md.
fn old_format_verified(model: &str, version: u32, srm: bool) -> bool {
    if srm {
        return version == 63 && matches!(model, "TSQ Quantum" | "TSQ Vantage Standard");
    }
    match version {
        57 => matches!(model, "LTQ" | "LCQ Deca XP"),
        60 => matches!(model, "LTQ" | "LTQ Orbitrap"),
        62 => matches!(model, "LTQ" | "LTQ FT" | "LTQ Orbitrap"),
        63 => matches!(
            model,
            "LTQ"
                | "LTQ XL"
                | "LTQ Velos"
                | "LTQ FT Ultra"
                | "LTQ Orbitrap"
                | "LTQ Orbitrap Discovery"
                | "LTQ Orbitrap XL"
        ),
        _ => false,
    }
}

/// Whether the scan is stored in the packets of an LCQ.
pub(crate) fn is_lcq(entry: &ScanIndexEntry) -> bool {
    matches!(entry.packet_type, 14 | 15)
}

/// Analyzer byte 40 = 6 (RawFileReader's "any") is verified on TSQ SRM scans only (PXD072595,
/// PXD064022, PXD020246) and on an LCQ (PXD000187): on any other scan it stays refused.
fn check_analyzer_byte(event: &ScanEvent, scan_type: ScanType, lcq: bool, scan: u32) -> Result<()> {
    if event.preamble.bytes.get(40) == Some(&6) && scan_type != ScanType::Srm && !lcq {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {scan}: mass analyzer code 6 on a {scan_type:?} scan is not verified against ProteoWizard (only on SRM scans and on an LCQ)"
        )));
    }
    Ok(())
}

/// Whether an oracle verifies SRM files of this instrument model, RAW format and Xcalibur version.
/// The same on every TSQ model tried in formats 63, 64 and 66; negative polarity was compared on a
/// TSQ Altis (docs/differences/reader-thermo.md).
fn srm_verified(model: &str, version: u32, software: &str) -> bool {
    match version {
        66 => matches!(
            model,
            "TSQ Altis" | "TSQ Altis Plus" | "TSQ Quantiva" | "TSQ Vantage Standard"
        ),
        64 => matches!(model, "TSQ Vantage Standard" | "TSQ Quantum Ultra"),
        63 => model == "TSQ Vantage Standard" || (model == "TSQ Quantum" && software == "1.4"),
        _ => false,
    }
}

/// Warns about SRM scans of an instrument or format no file with msconvert output has.
/// They are stored and read the same way.
fn check_srm_scan(raw: &RawFile) {
    let id = &raw.instrument_data;
    if !srm_verified(&id.model, raw.raw.version, &id.software_version) {
        raw.warn_first("srm model", || format!(
            "[Reader_Thermo] SRM on {:?} (RAW format {}, Xcalibur {:?}) was not compared with msconvert's output: only TSQ Altis, Altis Plus and Quantiva (format 66), TSQ Vantage (63, 64 and 66), Quantum Ultra (64) and Quantum (63, Xcalibur 1.4) were",
            id.model, raw.raw.version, id.software_version
        ));
    }
}

impl<'a> ScanInfo<'a> {
    fn new(raw: &'a RawFile, scan: u32) -> Result<ScanInfo<'a>> {
        Self::with_event(raw, scan, raw.event(scan)?)
    }

    fn with_event(raw: &'a RawFile, scan: u32, event: &'a ScanEvent) -> Result<ScanInfo<'a>> {
        let idx = raw.idx(scan)?;
        let entry = &raw.raw.scan_index[idx];
        let trailer = raw.trailer(scan)?;
        check_named_codes(event, scan)?;
        let ms_order = ms_order(event, scan)?;
        let scan_type = scan_type(event, scan)?;
        check_flat_peak_scan(raw.raw.scan_format.is_flat(), scan_type, scan)?;
        check_analyzer_byte(event, scan_type, is_lcq(entry), scan)?;
        if scan_type == ScanType::Srm {
            check_srm_scan(raw);
        }
        let mut info = ScanInfo {
            raw,
            scan,
            event,
            entry,
            trailer,
            ms_order,
            scan_type,
            precursors: Vec::new(),
            is_sps: false,
            several_sps_masses: false,
            is_msx: false,
            supplemental_activation_type: activation::UNKNOWN,
            supplemental_activation_energy: 0.0,
        };
        // Source CID needs its energy (the event's first source fragmentation value): checked
        // here so that a scan without one fails at indexing. Turbo scan rate (byte 9) is only a
        // filter token (" t"), verified against the oracle on IT-HCD-SPS and PXD016766.
        info.source_offset_voltage()?;
        if ms_order > 1 {
            info.build_precursors()?;
        } else if info.msx_flag() {
            // multiplexed SIM (Q Exactive msx tSIM, PXD066444: "SIM msx ms") and full MS1
            // (Q Exactive HF, PXD015669 QEHF1_09763_JB: 23 "Full msx ms" scans); a multiplexed
            // MS1 of another scan type is unverified
            if !matches!(scan_type, ScanType::Sim | ScanType::Full) {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: multiplexed (msx) MS1 {scan_type:?} scans are not supported (only msx SIM is verified)"
                )));
            }
            info.is_msx = true;
        }
        Ok(info)
    }

    fn build_precursors(&mut self) -> Result<()> {
        let scan = self.scan;
        let event: &'a ScanEvent = self.event;
        let reactions = &event.reactions;
        if reactions
            .iter()
            .any(|r| r.precursor_mz.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater))
        {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: supplemental activation (a reaction without precursor m/z, e.g. EThcD or ETciD) is not supported"
            )));
        }
        // Second tag word 1: one HCD reaction with a window that is not around an ion, all-ion
        // fragmentation (MTBLS3415, MTBLS4938) or a window of 4000 to 5000 m/z (MSV000100578,
        // MSV000100579). pwiz writes such a scan like any other HCD scan.
        let whole_range = self.ms_order == 2
            && matches!(reactions[..], [ref only] if (only.unknown_long1, only.unknown_long2) == (11, 1));
        if !whole_range && reactions.iter().any(|r| r.unknown_long2 != 0) {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: unqualified reaction flags in the scan event"
            )));
        }
        // EThcD / ETciD: the second reaction is the supplemental step, not a precursor.
        if let Some((kind, energy)) = event.supplemental_activation() {
            self.supplemental_activation_type = match kind {
                rawbridge_thermo::Activation::HCD => activation::HCD,
                _ => activation::CID,
            };
            self.supplemental_activation_energy = energy;
        }
        let reactions = event.isolations();
        let sps: Vec<f64> = self.sps_masses()?;
        self.is_sps = !sps.is_empty() && self.ms_order >= 3;
        self.several_sps_masses = self.is_sps && sps.len() > 1;
        // MSn chains above MS2 without SPS: verified on format 64 (LTQ Velos, MS3 CID chains)
        // and format 66 (PXD021708, Fusion Lumos MS2-MS3 crosslink); no format-65 file.
        if self.ms_order > 2 && !self.is_sps && self.raw.raw.version == 65 {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: MS{} without SPS is not supported in RAW format {} (MSn chains above MS2 are verified on formats 64 and 66 only)",
                self.ms_order, self.raw.raw.version
            )));
        }
        self.is_msx = !self.is_sps && reactions.len() > self.ms_order as usize - 1;
        if self.is_msx && self.ms_order != 2 {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: {} reactions for an MS{} scan (multiplexed MSn above MS2) is not supported",
                reactions.len(),
                self.ms_order
            )));
        }
        if !self.is_msx && reactions.len() != self.ms_order as usize - 1 {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {scan}: {} reactions for an MS{} scan",
                reactions.len(),
                self.ms_order
            )));
        }
        for (i, r) in reactions.iter().enumerate() {
            let activation_type = reaction_activation(r, scan)?;
            if activation_type == activation::UNKNOWN {
                // the SRM reaction word: only on SRM scans, where rawbridge-thermo has no
                // activation of its own to cross-check
                if r.unknown_long1 == 12 && self.scan_type != ScanType::Srm {
                    return Err(Error::Unsupported(format!(
                        "[Reader_Thermo] scan {scan}: reaction word {} is verified on SRM scans only",
                        r.unknown_long1
                    )));
                }
                self.precursors.push(PrecursorInfo {
                    ms_level: i as i32 + 1,
                    isolation_mz: r.precursor_mz,
                    isolation_width: r.unknown_double,
                    activation_type,
                    activation_energy: r.energy,
                    charge_state: 0,
                    monoisotopic_mz: 0.0,
                });
                continue;
            }
            // Formats 57 to 62 have no supplemental activation flag, so "sa" would be left out.
            if activation_type == activation::ETD && self.raw.raw.version < 63 {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: ETD in RAW format {} is not supported: its supplemental activation is not decoded",
                    self.raw.raw.version
                )));
            }
            // cross-check with rawbridge-thermo's own activation evidence; it has none for PTR
            // and UVPD
            let named = activation_type & (activation::PTR | activation::UVPD) == 0;
            let mine = if activation_type == activation::ETD {
                rawbridge_thermo::Activation::ETD
            } else if activation_type == activation::HCD {
                rawbridge_thermo::Activation::HCD
            } else if activation_type == activation::ECD {
                rawbridge_thermo::Activation::ECD
            } else {
                rawbridge_thermo::Activation::CID
            };
            let expected = match self.supplemental_activation_type {
                activation::HCD => rawbridge_thermo::Activation::EThcD,
                activation::CID => rawbridge_thermo::Activation::ETciD,
                _ => mine,
            };
            if let Some(q) = self.event.qualified_activation(self.raw.raw.version)
                && (q != expected || !named)
            {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: reaction word {} ({mine:?}) disagrees with the decoder's qualified activation {q:?}",
                    r.unknown_long1
                )));
            }
            if self.event.preamble.has_supplemental_activation()
                && mine != rawbridge_thermo::Activation::ETD
            {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: supplemental activation flag set but reaction word {} is not ETD",
                    r.unknown_long1
                )));
            }
            self.precursors.push(PrecursorInfo {
                ms_level: if self.is_msx { 1 } else { i as i32 + 1 },
                isolation_mz: r.precursor_mz,
                isolation_width: r.unknown_double,
                activation_type: activation_type | self.supplemental_activation_type,
                activation_energy: r.energy,
                charge_state: 0,
                monoisotopic_mz: 0.0,
            });
        }
        if self.is_sps {
            // The first SPS mass is the MSn-1 reaction itself (observed: the oracle reports
            // the reaction's full-precision m/z for it and the trailer's rounded masses for
            // the rest, all with the MSn-1 reaction's activation and width).
            let last = self.precursors.last().cloned().expect("ms3 has reactions");
            // the trailer writes SPS masses with two decimals
            if (sps[0] - last.isolation_mz).abs() > 0.005 + 1e-9 {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {scan}: first SPS mass {} is not the MS{} reaction m/z {}",
                    sps[0],
                    self.ms_order - 1,
                    last.isolation_mz
                )));
            }
            for &mz in &sps[1..] {
                let mut p = last.clone();
                p.isolation_mz = mz;
                self.precursors.push(p);
            }
        }
        Ok(())
    }

    /// SPS masses from the "SPS Masses:" and "SPS Masses Continued:" trailer values.
    fn sps_masses(&self) -> Result<Vec<f64>> {
        let mut out = Vec::new();
        for label in ["SPS Masses:", "SPS Masses Continued:"] {
            let v = self.trailer_string(label)?;
            for tok in v.split(',') {
                let tok = tok.trim();
                if tok.is_empty() {
                    continue;
                }
                let mz: f64 = tok.parse().map_err(|_| {
                    malformed(format!(
                        "[Reader_Thermo] scan {}: bad SPS mass \"{tok}\"",
                        self.scan
                    ))
                })?;
                out.push(mz);
            }
        }
        Ok(out)
    }

    /// pwiz `trailerExtraValue(label)`: the value as text, empty when absent.
    pub fn trailer_string(&self, label: &str) -> Result<String> {
        use rawbridge_thermo::generic_data::GenericValue as V;
        let Some(t) = &self.trailer else {
            return Ok(String::new());
        };
        Ok(match t.get(label) {
            Some(V::String(s)) => s,
            Some(V::Bool(b)) => if b { "Yes" } else { "No" }.to_string(),
            Some(V::Int8(v)) => v.to_string(),
            Some(V::UInt8(v)) => v.to_string(),
            Some(V::Int16(v)) => v.to_string(),
            Some(V::UInt16(v)) => v.to_string(),
            Some(V::Int32(v)) => v.to_string(),
            Some(V::UInt32(v)) => v.to_string(),
            Some(V::Float32(v)) => v.to_string(),
            Some(V::Float64(v)) => v.to_string(),
            Some(V::Gap) | None => String::new(),
            Some(v) => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {}: trailer value \"{label}\" has a type this reader does not know ({v:?})",
                    self.scan
                )));
            }
        })
    }

    /// pwiz `trailerExtraValueDouble(label)`: `None` where pwiz throws (absent or not numeric).
    pub fn trailer_double(&self, label: &str) -> Option<f64> {
        use rawbridge_thermo::generic_data::GenericValue as V;
        let v = self.trailer.as_ref()?.get(label)?;
        match v {
            V::String(s) => s.trim().parse().ok(),
            other => other.as_f64(),
        }
    }

    /// pwiz `trailerExtraValueDouble(label)`: 0 when absent. The oracle writes 0 for "Ion Injection
    /// Time (ms):" and "Monoisotopic M/Z:" where the trailer lacks the label (TSQ Altis PXD072595, LCQ
    /// Deca XP PXD000187) and where there is no trailer (TSQ Quantum PXD020246, LTQ FT MSV000081157).
    pub fn trailer_double_or_zero(&self, label: &str) -> f64 {
        self.trailer_double(label).unwrap_or(0.0)
    }

    /// pwiz `trailerExtraValueLong(label)`: 0 when absent.
    pub fn trailer_long(&self, label: &str) -> i64 {
        self.trailer_double(label).map(|v| v as i64).unwrap_or(0)
    }

    /// Whether the file has a trailer record for the scan.
    pub fn has_trailer_record(&self) -> bool {
        self.trailer.is_some()
    }

    /// Whether the scan has a trailer field.
    pub fn has_trailer(&self, label: &str) -> bool {
        self.trailer
            .as_ref()
            .is_some_and(|t| t.get(label).is_some())
    }

    /// pwiz `isProfileScan`.
    pub fn is_profile_scan(&self) -> bool {
        self.event.preamble.scan_mode() == Some(rawbridge_thermo::ScanMode::Profile)
    }

    /// pwiz `isDependent` (preamble byte 10, observed 1 for every "d" filter token).
    pub fn is_dependent(&self) -> bool {
        self.event.preamble.is_dependent()
    }

    /// pwiz `polarityType`.
    pub fn polarity_type(&self) -> PolarityType {
        match self.event.preamble.polarity() {
            Some(rawbridge_thermo::Polarity::Positive) => PolarityType::Positive,
            Some(rawbridge_thermo::Polarity::Negative) => PolarityType::Negative,
            // Unnamed codes are refused by `check_named_codes`.
            None | Some(_) => PolarityType::Unknown,
        }
    }

    /// pwiz `ionizationType`.
    pub fn ionization_type(&self) -> IonizationType {
        use rawbridge_thermo::Ionization as I;
        match self.event.preamble.ionization() {
            Some(I::EI) => IonizationType::EI,
            Some(I::CI) => IonizationType::CI,
            Some(I::FABI) => IonizationType::FAB,
            Some(I::ESI) => IonizationType::ESI,
            Some(I::APCI) => IonizationType::APCI,
            Some(I::NSI) => IonizationType::NSI,
            Some(I::TSI) => IonizationType::TSP,
            Some(I::FDI) => IonizationType::FD,
            Some(I::MALDI) => IonizationType::MALDI,
            Some(I::GDI) => IonizationType::GD,
            // Unnamed codes are refused by `check_named_codes`.
            None | Some(_) => IonizationType::Unknown,
        }
    }

    /// pwiz `massAnalyzerType`.
    pub fn mass_analyzer_type(&self) -> MassAnalyzerType {
        self.raw.mass_analyzer(self.event, self.entry)
    }

    /// pwiz `lowMass` (scan index).
    pub fn low_mass(&self) -> f64 {
        self.entry.low_mz
    }
    /// pwiz `highMass` (scan index).
    pub fn high_mass(&self) -> f64 {
        self.entry.high_mz
    }
    /// pwiz `basePeakMass`.
    pub fn base_peak_mass(&self) -> f64 {
        self.entry.base_mz
    }
    /// pwiz `basePeakIntensity`.
    pub fn base_peak_intensity(&self) -> f64 {
        self.entry.base_intensity
    }
    /// pwiz `totalIonCurrent`.
    pub fn total_ion_current(&self) -> f64 {
        self.entry.total_current
    }

    /// pwiz `scanRangeCount` / `scanRange(i)` (the event's mass ranges).
    pub fn scan_ranges(&self) -> Vec<(f64, f64)> {
        self.event
            .fraction_collectors
            .iter()
            .map(|f| (f.low_mz, f.high_mz))
            .collect()
    }

    /// pwiz `hasMultiplePrecursors` (SPS or MSX).
    pub fn has_multiple_precursors(&self) -> bool {
        self.is_sps || self.is_msx
    }

    /// pwiz `precursorMZ(i, preferMonoisotopic)`: the trailer's monoisotopic m/z for the
    /// last precursor when present and positive, else the isolation m/z.
    pub fn precursor_mz(&self, i: usize, prefer_monoisotopic: bool) -> f64 {
        let p = &self.precursors[i];
        if prefer_monoisotopic
            && i + 1 == self.precursors.len()
            && let Some(m) = self.trailer_double("Monoisotopic M/Z:")
            && m > 0.0
        {
            return m;
        }
        p.isolation_mz
    }

    /// pwiz `precursorCharge`: the trailer charge state, except for scans with several SPS masses
    /// (observed: the oracle reports no charge for their MS3 precursors although the trailer has
    /// one, and the trailer's for one SPS mass, MSV000095009). Verified
    /// on MS2, zoom scans (LTQ Velos zoom scan 24 with simAsSpectra) and non-SPS MS3 (PXD021708,
    /// charge on both precursors).
    pub fn precursor_charge(&self) -> i64 {
        if self.several_sps_masses {
            return 0;
        }
        self.trailer_long("Charge State:")
    }

    /// pwiz `FAIMSOn`.
    pub fn faims_on(&self) -> bool {
        self.trailer.as_ref().is_some_and(|t| {
            matches!(
                t.get("FAIMS Voltage On:"),
                Some(rawbridge_thermo::generic_data::GenericValue::Bool(true))
            )
        })
    }

    /// pwiz `compensationVoltage`.
    pub fn compensation_voltage(&self) -> Option<f64> {
        self.trailer_double("FAIMS CV:")
    }

    /// Source CID on (preamble byte 8: 0 for every "sid=" filter token observed, 1 or 2
    /// otherwise).
    pub fn source_cid_on(&self) -> bool {
        self.event.preamble.bytes.get(8) == Some(&0)
    }

    /// pwiz `sourceOffsetVoltage`: the event's first source fragmentation value when source
    /// CID is on (preamble byte 8 = 0; 10 and 20 V on scans 2 and 3 of source_cid_test_3scans),
    /// else 0. Source CID without a decoded value (an event read from the fixed-size fallback
    /// layout) is refused.
    pub fn source_offset_voltage(&self) -> Result<f64> {
        if !self.source_cid_on() {
            return Ok(0.0);
        }
        self.event
            .source_fragmentations
            .first()
            .copied()
            .ok_or_else(|| {
                Error::Unsupported(format!(
                    "[Reader_Thermo] scan {}: source CID is on, but the scan event holds no source fragmentation value",
                    self.scan
                ))
            })
    }

    /// Enhanced scan, the filter token "E" (preamble byte 45: 0 on the 869 MS1 scans of
    /// PXD000312 the oracle writes it for, 1 or 2 elsewhere).
    pub fn enhanced(&self) -> bool {
        self.event.preamble.bytes.get(45) == Some(&0)
    }

    /// One warning per kind of doubt about how msconvert spells the filter string.
    fn warn_filter(&self, key: &'static str, what: &str) {
        self.raw.warn_first(key, || {
            format!(
                "[Reader_Thermo] the filter string may differ from msconvert's, first in scan {}: {what}",
                self.scan
            )
        });
    }

    /// Multiplexed acquisition flag (preamble byte 124: 1 on the msx MS2 scans of
    /// FT-HCD-MSX and the msx tSIM scans of PXD066444; 0 or 2 on every other scan observed).
    pub fn msx_flag(&self) -> bool {
        self.event.preamble.bytes.get(124) == Some(&1)
    }

    /// The scan filter string, rendered as RawFileReader does (`rawbridge_thermo::scan_filter`, shared
    /// with the library).
    pub fn filter(&self) -> Result<String> {
        let mut out = String::with_capacity(96);
        let mut doubt = |key, what: &str| self.warn_filter(key, what);
        self.raw
            .raw
            .render_scan_filter(self.scan, &mut doubt, &mut out)
            .map_err(|e| Error::Unsupported(format!("[Reader_Thermo] scan {}: {e}", self.scan)))?;
        Ok(out)
    }
}

/// Refuses a scan event whose analyzer, polarity, scan mode or ionization decodes to a
/// variant not listed here (the enums are `#[non_exhaustive]`): such a code has no verified mapping to pwiz's vendor API values, so it is never guessed.
pub(crate) fn check_named_codes(event: &ScanEvent, scan: u32) -> Result<()> {
    use rawbridge_thermo::{Analyzer as A, Ionization as I, Polarity as P, ScanMode as M};
    let p = &event.preamble;
    let byte = |i: usize| p.bytes.get(i).copied().unwrap_or(0);
    let unnamed = |what: &str, i: usize| {
        Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {scan}: {what} code {} (preamble byte {i}) has no verified ProteoWizard equivalent",
            byte(i)
        )))
    };
    match p.analyzer() {
        None | Some(A::ITMS | A::TQMS | A::SQMS | A::TOFMS | A::FTMS | A::Sector | A::ASTMS) => {}
        Some(_) => return unnamed("mass analyzer", 40),
    }
    match p.polarity() {
        None | Some(P::Positive | P::Negative) => {}
        Some(_) => return unnamed("polarity", 4),
    }
    match p.scan_mode() {
        None | Some(M::Centroid | M::Profile) => {}
        Some(_) => return unnamed("scan mode", 5),
    }
    match p.ionization() {
        None
        | Some(
            I::EI
            | I::CI
            | I::FABI
            | I::ESI
            | I::APCI
            | I::NSI
            | I::TSI
            | I::FDI
            | I::MALDI
            | I::GDI,
        ) => {}
        Some(_) => return unnamed("ionization", 11),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_thermo::Activation;
    use rawbridge_thermo::scan_event::Reaction;

    fn reaction(mz: f64, energy: f64, word: u32) -> Reaction {
        let mut r = Reaction::default();
        r.precursor_mz = mz;
        r.unknown_double = 3.0;
        r.energy = energy;
        r.unknown_long1 = word;
        r
    }

    /// [`ScanEvent::supplemental_activation`] of an MS`level` event with these reactions.
    fn supplemental_reaction(
        reactions: &[Reaction],
        level: u8,
        flagged: bool,
    ) -> Option<(rawbridge_thermo::Activation, f64)> {
        let mut bytes = vec![0u8; 136];
        bytes[6] = level;
        bytes[120] = u8::from(flagged);
        let mut event = ScanEvent::default();
        event.preamble.bytes = bytes.into();
        event.reactions = reactions
            .iter()
            .map(|r| reaction(r.precursor_mz, r.energy, r.unknown_long1))
            .collect();
        event.supplemental_activation()
    }

    #[test]
    fn ethcd_and_etcid_reactions() {
        // Peng2021_Herceptin_lysC.raw scan 1719: 449.3022@etd150.00 449.3022@hcd27.00
        let ethcd = [
            reaction(449.302185, 150.0, 9),
            reaction(449.302185, 27.0, 11),
        ];
        assert_eq!(
            supplemental_reaction(&ethcd, 2, true),
            Some((Activation::HCD, 27.0))
        );
        let etcid = [
            reaction(449.302185, 150.0, 9),
            reaction(449.302185, 35.0, 1),
        ];
        assert_eq!(
            supplemental_reaction(&etcid, 2, true),
            Some((Activation::CID, 35.0))
        );
        // not supplemental: no supplemental activation flag, MS3, different m/z (MSX), HCD first
        assert_eq!(supplemental_reaction(&ethcd, 2, false), None);
        assert_eq!(supplemental_reaction(&ethcd, 3, true), None);
        let msx = [reaction(449.30, 150.0, 9), reaction(512.1, 27.0, 11)];
        assert_eq!(supplemental_reaction(&msx, 2, true), None);
        let swapped = [reaction(449.3, 27.0, 11), reaction(449.3, 150.0, 9)];
        assert_eq!(supplemental_reaction(&swapped, 2, true), None);
        // one ETD reaction with the flag: supplemental CID of energy 0
        let single = supplemental_reaction(&ethcd[..1], 2, true);
        assert_eq!(single, Some((Activation::CID, 0.0)));
        assert_eq!(supplemental_reaction(&ethcd[..1], 2, false), None);
        assert_eq!(supplemental_reaction(&ethcd[1..], 2, true), None);
    }

    #[test]
    fn chained_ethcd_and_etcid_reactions() {
        // PXD070496 scans 416 and 417: 766.3613@etd123.04@hcd28.00 and ...@cid35.00, the
        // supplemental word carrying flag 0x1000
        let ethcd = [
            reaction(766.361328125, 123.04, 9),
            reaction(766.361328125, 28.0, 0x100B),
        ];
        assert_eq!(
            supplemental_reaction(&ethcd, 2, true),
            Some((Activation::HCD, 28.0))
        );
        let etcid = [
            reaction(766.361328125, 123.04, 9),
            reaction(766.361328125, 35.0, 0x1001),
        ];
        assert_eq!(
            supplemental_reaction(&etcid, 2, true),
            Some((Activation::CID, 35.0))
        );
        // the flag on the primary reaction, or another flag, is not a supplemental step
        let flagged_primary = [
            reaction(766.36, 123.04, 0x1009),
            reaction(766.36, 28.0, 0x100B),
        ];
        assert_eq!(supplemental_reaction(&flagged_primary, 2, true), None);
        let other_flag = [reaction(766.36, 123.04, 9), reaction(766.36, 28.0, 0x200B)];
        assert_eq!(supplemental_reaction(&other_flag, 2, true), None);
        let chained = |word| reaction(766.36, 28.0, word).is_chained();
        assert!(chained(0x100B) && chained(0x1001) && !chained(11));
    }

    /// Flat-peak files (TSQ) open since their scan event templates are decoded, but only the
    /// SRM-type scans the lists refuse may pass: any other scan type would be decoded as a
    /// scan data packet, which flat-peak data is not.
    #[test]
    fn flat_peak_scans_fail_closed() {
        for t in [
            ScanType::Full,
            ScanType::Sim,
            ScanType::Zoom,
            ScanType::Unknown,
        ] {
            let err = check_flat_peak_scan(true, t, 5).unwrap_err().to_string();
            assert!(err.contains("flat-peak"), "{t:?}: {err}");
        }
        for t in [ScanType::Srm, ScanType::Crm, ScanType::Q1, ScanType::Q3] {
            assert!(check_flat_peak_scan(true, t, 5).is_ok(), "{t:?}");
        }
        assert!(check_flat_peak_scan(false, ScanType::Full, 5).is_ok());
    }

    /// Review finding 1: byte 40 = 6 is verified on SRM scans only.
    #[test]
    fn analyzer_byte_6_only_on_srm_scans() {
        use rawbridge_thermo::scan_event::ScanEvent;
        let mut bytes = vec![0u8; 41];
        bytes[40] = 6;
        let mut event = ScanEvent::default();
        event.preamble.bytes = bytes.into();
        for t in [ScanType::Full, ScanType::Sim, ScanType::Zoom, ScanType::Crm] {
            assert!(check_analyzer_byte(&event, t, false, 3).is_err(), "{t:?}");
        }
        assert!(check_analyzer_byte(&event, ScanType::Srm, false, 3).is_ok());
        assert!(check_analyzer_byte(&event, ScanType::Full, true, 3).is_ok());
    }

    /// Review finding 2: format 63 needs the whole verified layout, not only flat peaks.
    #[test]
    fn srm_is_read_on_verified_instruments_only() {
        for (model, version, software) in [
            ("TSQ Altis", 66, "3.4.3268.22"),
            ("TSQ Altis", 66, "3.0.2039"),
            ("TSQ Altis Plus", 66, "3.4.3279"),
            ("TSQ Quantiva", 66, "2.0.1292.15"),
            ("TSQ Quantum", 63, "1.4"),
            ("TSQ Vantage Standard", 64, "2.3.0.1214 SP3"),
            ("TSQ Vantage Standard", 66, "3.0"),
            ("TSQ Vantage Standard", 63, "2.3.0.1206 SP1"),
            ("TSQ Quantum Ultra", 64, "2.2.0.1089"),
        ] {
            assert!(srm_verified(model, version, software), "{model} {version}");
        }
        for (model, version, software) in [
            ("TSQ Quantum Ultra", 63, "2.2.0.1089"),
            ("TSQ Quantum", 64, "2.1"),
            ("TSQ Fortis", 66, "3.0.2039"),
            ("TSQ Altis", 65, "3.0.2039"),
        ] {
            assert!(!srm_verified(model, version, software), "{model} {version}");
        }
    }

    #[test]
    fn isolation_widths_come_from_the_methods_segment() {
        let events = |first: &str, default: &str| {
            format!(
                "Scan Event Details:\n 1:  ITMS + c norm o(400.0-1600.0)\n 2:  ITMS + c norm Dep MS/MS\n{first}      MS2 Isolation Width:         {default}\n      MS3 Isolation Width:         2.00\n"
            )
        };
        let width = "      Isolation Width:         5.00\n";
        let one = events(width, "3.00");
        assert_eq!(method_isolation_width(&one, 1, 2), Some(5.0));
        assert_eq!(method_isolation_width(&one, 1, 1), None);
        assert_eq!(method_isolation_width(&one, 2, 2), None);
        let two = format!(
            "Segment 1 Information\n{}Segment 2 Information\n{}",
            events("", "3.00"),
            events(width, "4.00")
        );
        assert_eq!(method_isolation_width(&two, 1, 2), None);
        assert_eq!(method_isolation_width(&two, 2, 2), Some(5.0));
        for (segment, expected) in [(1, "3.00"), (2, "4.00")] {
            let text = method_scan_events(&two, segment).unwrap();
            let found = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("MS2 Isolation Width:"));
            assert_eq!(found.map(str::trim), Some(expected));
        }
        assert_eq!(method_scan_events(&two, 3), None);
    }

    #[test]
    fn old_formats_are_read_on_verified_instruments_only() {
        for (model, version, srm) in [
            ("LTQ", 57, false),
            ("LTQ", 60, false),
            ("LTQ Orbitrap", 62, false),
            ("LTQ Orbitrap XL", 63, false),
            ("TSQ Quantum", 63, true),
        ] {
            assert!(
                old_format_verified(model, version, srm),
                "{model} {version}"
            );
        }
        for (model, version, srm) in [
            ("LCQ", 62, false),
            ("LTQ FT", 63, false),
            ("LTQ Orbitrap", 57, false),
            ("LTQ", 61, false),
            ("TSQ Quantum", 63, false),
            ("TSQ Vantage Standard", 62, true),
            ("LTQ", 63, true),
        ] {
            assert!(
                !old_format_verified(model, version, srm),
                "{model} {version}"
            );
        }
    }

    #[test]
    fn v63_needs_the_verified_layout() {
        assert!(v63_layout_verified(true, true, 0, true));
        assert!(!v63_layout_verified(true, false, 0, true)); // per-scan events
        assert!(!v63_layout_verified(true, true, 3, true)); // a trailer
        assert!(!v63_layout_verified(true, true, 0, false)); // no templates
        assert!(!v63_layout_verified(false, true, 0, true)); // packet scan data
    }

    /// Preamble byte 32 is the wideband activation flag (filter token "w", written by
    /// filter.rs as in the PXD022452 oracle): 0 (off), 1 (on) and 2 (undefined) all read.
    #[test]
    fn wideband_scans_read() {
        use rawbridge_thermo::scan_event::ScanEvent;
        let event = |b32: u8| {
            let mut bytes = vec![0u8; 41];
            bytes[32] = b32;
            let mut event = ScanEvent::default();
            event.preamble.bytes = bytes.into();
            event
        };
        for b32 in [0, 1, 2] {
            assert!(check_named_codes(&event(b32), 7).is_ok());
        }
        assert!(event(1).preamble.is_wideband() && !event(2).preamble.is_wideband());
    }
}
