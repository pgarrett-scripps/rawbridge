// Consumer-side reconstruction of the pwiz `WiffFile` vendor-API answers on top of the open
// `sage-plus-sciex` decoder (a fork of OpenReadout `openreadout-sciex`, MIT OR Apache-2.0). The
// stream layouts come from that crate's `layout` module and its compound-file reader; the MRM
// transitions (with each one's dwell time) and every sample's start come from its dataset; how pwiz's vendor API turns them
// into targets, chromatograms and spectra is reconstructed from black-box comparison with
// msconvert 3.0.26121 output. Every rule below cites the fixture it was observed on; see
// docs/differences/reader-sciex.md. No vendor library was used, linked or consulted.

//! The WIFF file as the pwiz reader sees it: samples, experiments, MRM transitions, scan index,
//! MRM cycle values and LC device (ADC) traces. Anything outside the verified acquisitions is
//! refused when the file is opened.

use crate::adapters::sciex::detail::{InstrumentModel, Polarity};
use rawbridge_core::bytes::{le_f32, le_f64, le_u16, le_u32};
use rawbridge_core::cfb::Cfb;
use rawbridge_core::reader::Dataset;
use rawbridge_msdata::io::{Error, Result};
use rawbridge_sciex::SciexDataset;
use rawbridge_sciex::layout::{
    IndexRecord, MassRange, SAMPLE_BLOCK_HEADER, SAMPLE_BLOCK_MAGIC, SCAN_FILE_HEADER,
    SCAN_TYPE_MRM, SCAN_TYPE_TOF_MS, SCAN_TYPE_TOF_PRODUCT, STREAM_PREAMBLE, expand_zero_runs,
    index_trailing, parse_device_channels, parse_device_data, parse_experiment_header, parse_index,
    parse_smrm_window_s, parse_windows, precursor_slot, sample_strings, utf16_runs,
};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const FORMAT: &str = "sciex-wiff";
const MAX_STREAM: u64 = 1 << 30;
const METHOD: &str = "MethodSubtree/Method1/DeviceMethod0";

fn unsupported(what: impl Into<String>) -> Error {
    Error::Unsupported(format!("[Reader_ABI] {}", what.into()))
}

fn malformed(what: impl Into<String>) -> Error {
    Error::Malformed(format!("[Reader_ABI] {}", what.into()))
}

fn decoder_err(e: rawbridge_core::Error) -> Error {
    Error::Malformed(format!("[Reader_ABI] {e}"))
}

/// Which method stream holds the transitions; the two layouts map the record's fourth value to
/// different target fields (docs/differences/reader-sciex.md, "MRM targets").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// `MassRange` (Analyst 1.4.2, observed on pwiz-sciex-enolase-srm): one value per transition
    /// per cycle.
    MassRange,
    /// `MassRangeEx` (Analyst 1.7.0, observed on pwiz-sciex-pressuretrace-srm): 2n values per
    /// cycle, the first n zero.
    MassRangeEx,
}

/// pwiz `vendor_api::ABI::Target` for one MRM transition.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub q1: f64,
    pub q3: f64,
    pub dwell_time: f64,
    pub collision_energy: f64,
    pub start_time: f64,
    pub end_time: f64,
    pub compound_id: String,
}

/// One experiment of period 1.
#[derive(Clone, Debug)]
pub(crate) struct Experiment {
    /// 1-based (`getExperimentNumber`).
    pub number: i32,
    pub targets: Vec<Target>,
    /// Scheduled MRM (`sMRM` flag set): each transition is acquired only inside its window.
    pub scheduled: bool,
}

/// One LC device channel (pwiz `getADCTraceName` / `getADCTrace`).
#[derive(Clone, Debug)]
pub(crate) struct AdcTrace {
    pub name: String,
    pub rate_hz: f64,
    pub values: Vec<f64>,
}

impl Sample {
    /// Whether scheduled transition `k` is acquired in index record `i`: the record's time lies
    /// inside the transition's stored window, both ends included. pwiz keeps the record at a
    /// window's exact start or end even when its TIC is 0 (MTBLS6084 SL_ST_Blank2.wiff: 17 of
    /// 165 transitions end or start on such a record; the decoder's spectra leave it out).
    pub(crate) fn scheduled_active(&self, k: usize, i: usize) -> bool {
        let (Some(&(start, end)), Some(rec)) = (self.scheduled_windows.get(k), self.index.get(i))
        else {
            return false;
        };
        f64::from(start) <= rec.time_ms && rec.time_ms <= f64::from(end)
    }
}

/// One sample (a run).
#[derive(Debug)]
pub(crate) struct Sample {
    /// 1-based.
    pub number: u32,
    pub name: String,
    pub index: Vec<IndexRecord>,
    /// Acquisition start as pwiz writes it: the local clock marked `Z`.
    pub start_time_stamp: String,
    pub adc: Vec<AdcTrace>,
    /// `DDERealTimeData` of a data-dependent sample (empty otherwise): one 32-byte precursor
    /// slot per cycle and product-ion experiment.
    dependent_precursors: Vec<u8>,
    /// Scheduled MRM: each transition's acquisition window (start ms, end ms) from
    /// `SampleDAM/sMRMPro_adw1/sMRMPro_adw_Times`; empty otherwise.
    scheduled_windows: Vec<(u32, u32)>,
    scan_base: u64,
    rows: OnceLock<std::result::Result<Vec<Vec<f32>>, String>>,
}

/// One experiment of a TOF method: SWATH (data-independent) or data-dependent (IDA).
#[derive(Clone, Debug)]
pub(crate) struct SwathExperiment {
    /// 1-based (`getExperimentNumber`).
    pub number: i32,
    /// 1 for the TOF MS survey, 2 for a TOF product-ion experiment.
    pub ms_level: i32,
    /// The method polarity (`ExperimentHeader`, as the decoder reports it).
    pub polarity: Polarity,
    /// `getAcquisitionMassRange`: the scan window (`ExperimentHeaderEx` f64 at 0x42 and 0x4A).
    pub scan_window: (f64, f64),
    /// The isolation window (start, end) of a SWATH product-ion experiment (`SWATHMethod`);
    /// `None` for a data-dependent one, whose precursor changes every cycle.
    pub isolation: Option<(f64, f64)>,
    /// The method collision energy of a product-ion experiment; `None` when the method's is 0
    /// (rolling collision energy, not stored per scan).
    pub collision_energy: Option<f64>,
}

/// A TOF method read through the open decoder: one TOF MS experiment then TOF product-ion
/// experiments, either SWATH windows (`SWATHMethod`) or data-dependent (IDA) scans whose
/// precursors are in each sample's `DDERealTimeData`.
#[derive(Debug)]
pub(crate) struct Swath {
    pub experiments: Vec<SwathExperiment>,
    /// Data-dependent (IDA): the product-ion experiments' precursors come from
    /// `DDERealTimeData`.
    pub data_dependent: bool,
    /// Written by Analyst TF (not SCIEX OS): pwiz's BPC is 0 at index records without data,
    /// whatever base peak intensity they store (1 on every such record of the 5600+ and 6600
    /// IDA files). Under SCIEX OS it is the stored value (the ZenoTOF 7600 IDA file's last
    /// cycle stores 1 and pwiz reports 1; T24_WT_1_cj.wiff).
    pub empty_records_bpc_zero: bool,
    decoder: Mutex<SciexDataset>,
}

/// pwiz's isolation window offsets of a data-dependent precursor: 0.5 m/z either side of the
/// precursor m/z on every MS2 spectrum of the three IDA oracle files (TripleTOF 5600+, TripleTOF
/// 6600, ZenoTOF 7600). No stream of the files holds a per-scan isolation width.
pub(crate) const DEPENDENT_ISOLATION_OFFSET: f64 = 0.5;

/// A TOF scan as the decoder reads it.
pub(crate) struct TofScan {
    pub mz: Vec<f64>,
    pub intensity: Vec<f64>,
    pub base_peak_mz: Option<f64>,
}

impl Swath {
    /// The precursor m/z of index record `record` of a data-dependent `sample`: slot
    /// (cycle - 1) x products + (product position - 1) of `DDERealTimeData` (the decoder's
    /// rule, which gives pwiz's selected ion on every MS2 spectrum of the IDA oracle slices).
    pub(crate) fn dependent_precursor(&self, sample: &Sample, record: usize) -> Result<f64> {
        let n_exp = self.experiments.len();
        let (cycle, position) = (record / n_exp, record % n_exp);
        if !self.data_dependent || position == 0 {
            return Err(malformed(format!(
                "index record {record} is not a data-dependent product-ion scan"
            )));
        }
        let slot = cycle * (n_exp - 1) + position - 1;
        precursor_slot(&sample.dependent_precursors, slot)
            .map(|(mz, _)| mz)
            .ok_or_else(|| {
                malformed(format!(
                    "sample {}: no precursor in DDERealTimeData slot {slot} for cycle {} experiment {}",
                    sample.number,
                    cycle + 1,
                    position + 1
                ))
            })
    }

    /// The decoder's spectrum `decoder_index` of sample `sample` (0-based), which must be index
    /// record `record`, with the empty step the decoder adds before the first point and after
    /// the last one removed: the vendor library leaves them out (observed on every spectrum of
    /// the T24_WT_1_cj.wiff oracle slices).
    pub(crate) fn scan(&self, sample: usize, decoder_index: u64, record: usize) -> Result<TofScan> {
        let mut ds = self
            .decoder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sp = ds
            .read_spectrum(sample as u32, decoder_index)
            .map_err(decoder_err)?;
        if sp.extra.get("index_record").and_then(Value::as_u64) != Some(record as u64) {
            return Err(malformed(format!(
                "decoder spectrum {decoder_index} is not index record {record}"
            )));
        }
        let mut mz = sp.mz;
        let mut intensity: Vec<f64> = sp.intensity.iter().map(|&v| f64::from(v)).collect();
        if intensity.last() == Some(&0.0) {
            mz.pop();
            intensity.pop();
        }
        if intensity.first() == Some(&0.0) {
            mz.remove(0);
            intensity.remove(0);
        }
        Ok(TofScan {
            mz,
            intensity,
            base_peak_mz: sp.base_peak_mz,
        })
    }
}

/// Whether pwiz's BPC is 0 at TOF index records without data, from the software that wrote
/// the file, or why the file is refused: Analyst TF gives 0, SCIEX OS the stored value (see
/// [`Swath::empty_records_bpc_zero`]). Data-dependent files are verified from both (TripleTOF
/// 5600+ and 6600 under Analyst TF, ZenoTOF 7600 under SCIEX OS); SWATH only from SCIEX OS
/// (T24_WT_1_cj.wiff), so Analyst TF SWATH (TripleTOF) stays refused.
fn empty_records_bpc_zero(software: &str, data_dependent: bool) -> Result<bool> {
    if software.starts_with("SCIEX OS") {
        Ok(false)
    } else if data_dependent && software.starts_with("Analyst TF") {
        Ok(true)
    } else if data_dependent {
        Err(unsupported(format!(
            "data-dependent TOF data written by {software:?} are not verified (Analyst TF and SCIEX OS are)"
        )))
    } else {
        Err(unsupported(format!(
            "SWATH data written by {software:?} are not verified (SCIEX OS is)"
        )))
    }
}

/// The open-decoder view of a SWATH file, or why it is refused.
fn open_swath(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    experiments: usize,
) -> Result<(Swath, Vec<Option<String>>)> {
    let ds = SciexDataset::open(path).map_err(decoder_err)?;
    let meta = ds.vendor_metadata().map_err(decoder_err)?;
    let exps = meta["experiments"].as_array().cloned().unwrap_or_default();
    if exps.len() != experiments {
        return Err(malformed(format!(
            "the decoder reports {} experiments, the method holds {experiments}",
            exps.len()
        )));
    }
    let table = read_stream(cfb, f, path, &format!("{METHOD}/SWATHMethod")).ok_or_else(|| {
        unsupported(format!(
            "methods with {experiments} experiments are supported only as SWATH or data-dependent TOF (one TOF MS experiment then TOF product-ion experiments, with a SWATHMethod table); this method has no SWATHMethod table"
        ))
    })?;
    // Data-dependent (IDA): a `DDE` method storage and a SWATHMethod table with no windows:
    // 38 bytes ending before the count (TripleTOF 5600+ and 6600, Analyst TF) or 40 with count
    // 0 at 0x26 (ZenoTOF 7600, SCIEX OS 3.4).
    let no_windows = table.len() <= 0x28 && table.get(0x26..0x28).is_none_or(|c| c == [0, 0]);
    let data_dependent = has_entry(cfb, &format!("{METHOD}/DDE")) && no_windows;
    let windows = if data_dependent {
        Vec::new()
    } else {
        parse_swath_windows(&table)?
    };
    if !data_dependent && windows.len() + 1 != experiments {
        return Err(unsupported(format!(
            "the SWATH table lists {} windows for {} product-ion experiments",
            windows.len(),
            experiments - 1
        )));
    }
    let mut out = Vec::with_capacity(experiments);
    for (i, e) in exps.iter().enumerate() {
        let code = e["scan_type_code"].as_u64();
        let want = if i == 0 {
            SCAN_TYPE_TOF_MS
        } else {
            SCAN_TYPE_TOF_PRODUCT
        };
        if code != Some(u64::from(want)) {
            return Err(unsupported(format!(
                "experiment {} has scan type {} ({:?}); only SWATH and data-dependent TOF methods (experiment 1 TOF MS, then TOF product ion) are verified",
                i + 1,
                e["scan_type"].as_str().unwrap_or("unknown"),
                code
            )));
        }
        // Positive SWATH (T24_WT_1_cj.wiff) and IDA in both polarities (negative: TripleTOF
        // 6600, MTBLS11360 Col-0-1_N.wiff).
        let polarity = match e["polarity"].as_str() {
            Some("positive") => Polarity::Positive,
            Some("negative") if data_dependent => Polarity::Negative,
            other => {
                return Err(unsupported(format!(
                    "experiment {} polarity {other:?} is not supported (positive SWATH and positive or negative data-dependent TOF are verified)",
                    i + 1
                )));
            }
        };
        if out
            .first()
            .is_some_and(|first: &SwathExperiment| first.polarity != polarity)
        {
            return Err(unsupported(format!(
                "experiment {} polarity differs from experiment 1 (polarity switching is not verified)",
                i + 1
            )));
        }
        let ranges = e["mass_ranges"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        // SWATH: one mass range per experiment. IDA: one to three (the scan window comes from
        // ExperimentHeaderEx either way).
        let ranges_ok = if data_dependent {
            !ranges.is_empty()
        } else {
            ranges.len() == 1
        };
        if !ranges_ok {
            return Err(unsupported(format!(
                "experiment {}: {} mass ranges are not verified",
                i + 1,
                ranges.len()
            )));
        }
        let range = &ranges[0];
        let param = |k: &str| range["parameters"][k].as_f64();
        if ranges
            .iter()
            .any(|r| r["parameters"]["CE"].as_f64() != param("CE"))
        {
            return Err(unsupported(format!(
                "experiment {}: mass ranges with different collision energies are not verified",
                i + 1
            )));
        }
        // pwiz reports no collision energy spread; on SWATH a spread was never observed, on IDA
        // (spread 5 on the 5600+, 15 on the 6600) pwiz reports the method collision energy.
        if !data_dependent && param("CES").is_some_and(|v| v != 0.0) {
            return Err(unsupported(format!(
                "experiment {}: a collision energy spread is not verified",
                i + 1
            )));
        }
        let header_ex = read_stream(
            cfb,
            f,
            path,
            &format!("{METHOD}/Period0/Experiment{i}/ExperimentHeaderEx"),
        )
        .ok_or_else(|| malformed(format!("experiment {} has no ExperimentHeaderEx", i + 1)))?;
        let scan_window = match (le_f64(&header_ex, 0x42), le_f64(&header_ex, 0x4A)) {
            (Some(lo), Some(hi)) if lo.is_finite() && hi.is_finite() && 0.0 < lo && lo < hi => {
                (lo, hi)
            }
            _ => {
                return Err(malformed(format!(
                    "experiment {}: no scan range in ExperimentHeaderEx",
                    i + 1
                )));
            }
        };
        let (isolation, collision_energy) = if i == 0 {
            (None, None)
        } else if data_dependent {
            // The method CE as an absolute value (pwiz reports 30 for the negative 6600's -30);
            // a method CE of 0 is a rolling collision energy, of which pwiz reports none
            // (ZenoTOF 7600, PXD070374).
            let ce = param("CE")
                .filter(|v| v.is_finite())
                .ok_or_else(|| malformed(format!("experiment {}: no collision energy", i + 1)))?;
            (None, (ce != 0.0).then(|| decimal(ce.abs() as f32)))
        } else {
            let ce = param("CE").filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| {
                unsupported(format!(
                    "experiment {}: no fixed collision energy (rolling collision energy is not verified)",
                    i + 1
                ))
            })?;
            let (lo, hi, ces) = windows[i - 1];
            if ces != 0.0 {
                return Err(unsupported(format!(
                    "SWATH window {i}: a collision energy spread is not verified"
                )));
            }
            (Some((lo, hi)), Some(decimal(ce as f32)))
        };
        out.push(SwathExperiment {
            number: i as i32 + 1,
            ms_level: if i == 0 { 1 } else { 2 },
            polarity,
            scan_window,
            isolation,
            collision_energy,
        });
    }
    let empty_records_bpc_zero =
        empty_records_bpc_zero(meta["software"].as_str().unwrap_or(""), data_dependent)?;
    let starts = sample_starts(&meta);
    Ok((
        Swath {
            experiments: out,
            data_dependent,
            empty_records_bpc_zero,
            decoder: Mutex::new(ds),
        },
        starts,
    ))
}

/// `SWATHMethod`: a u16 window count at 0x26, then from 0x28 one 20-byte record per window:
/// f64 start m/z, f64 end m/z, f32 collision energy spread. Observed on T24_WT_1_cj.wiff (65
/// windows, the same values as the sample log's "SWATH Exp" table).
fn parse_swath_windows(b: &[u8]) -> Result<Vec<(f64, f64, f32)>> {
    const FIRST: usize = 0x28;
    const RECORD: usize = 20;
    let n = le_u16(b, 0x26).map_or(0, usize::from);
    if n == 0 || b.len() != FIRST + n * RECORD {
        return Err(unsupported(format!(
            "SWATHMethod table of {} bytes for {n} windows is not the verified layout",
            b.len()
        )));
    }
    (0..n)
        .map(|k| {
            let at = FIRST + k * RECORD;
            match (le_f64(b, at), le_f64(b, at + 8), le_f32(b, at + 16)) {
                (Some(lo), Some(hi), Some(ces)) if lo.is_finite() && hi.is_finite() && lo < hi => {
                    Ok((lo, hi, ces))
                }
                _ => Err(malformed(format!(
                    "SWATH window {}: bad isolation range",
                    k + 1
                ))),
            }
        })
        .collect()
}

/// Each sample's start as the decoder reports it.
fn sample_starts(meta: &Value) -> Vec<Option<String>> {
    meta["samples"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| s["started_at"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// An open `.wiff` with its `.wiff.scan`.
#[derive(Debug)]
pub(crate) struct WiffFile {
    pub scan_path: PathBuf,
    pub layout: Layout,
    /// The MRM experiment; in a SWATH file, experiment 1 with no targets.
    pub experiment: Experiment,
    /// The SWATH method, when the file is one.
    pub swath: Option<Swath>,
    pub samples: Vec<Sample>,
    pub instrument_model: InstrumentModel,
    pub serial_number: String,
}

fn read_stream(cfb: &Cfb, f: &mut std::fs::File, path: &Path, name: &str) -> Option<Vec<u8>> {
    let e = cfb.stream(name)?;
    cfb.read(f, path, e, MAX_STREAM).ok()
}

fn has_entry(cfb: &Cfb, path: &str) -> bool {
    cfb.entries
        .iter()
        .any(|e| e.path.eq_ignore_ascii_case(path))
}

/// The shortest decimal form of a method f32, as the vendor API reports Q1/Q3 (580.31, not
/// 580.3099975585938; observed on both fixtures' isolation window targets and SRM m/z arrays).
pub(crate) fn decimal(x: f32) -> f64 {
    x.to_string().parse().unwrap_or(f64::from(x))
}

/// The `.wiff.scan` beside `wiff` whose name matches case-insensitively (the pwiz corpus pairs
/// `Enolase_repeats_AQv1.4.2.wiff` with `Enolase_repeats_aqv1.4.2.wiff.scan`).
pub(crate) fn find_scan_file(wiff: &Path) -> Option<PathBuf> {
    let want = format!("{}.scan", wiff.file_name()?.to_string_lossy());
    let dir = match wiff.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let exact = dir.join(&want);
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(&dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&want))
        })
}

/// `Component ID` of the mass spectrometer's configuration line in a sample `Log` → model. Only
/// the identifiers seen in oracle fixtures are mapped.
fn instrument_model_from_component_id(id: &str) -> Option<InstrumentModel> {
    match id {
        // pwiz-sciex-enolase-srm: "4000 QTRAP"
        "4000 Q TRAP" => Some(InstrumentModel::API4000QTrap),
        // pwiz-sciex-pressuretrace-srm: "QTRAP 6500"
        "QTRAP 6500" => Some(InstrumentModel::API6500QTrap),
        // MTBLS6084 SL_ST_Blank2.wiff: "QTRAP 6500"
        "QTRAP 6500+" => Some(InstrumentModel::API6500QTrap),
        // PXD069939 20221129_DDA_PBQC_HF75_9_uL.wiff: "TripleTOF 5600"
        "TripleTOF 5600+" => Some(InstrumentModel::API5600TripleTOF),
        // MTBLS11360 Col-0-1_N.wiff: "TripleTOF 6600"
        "TripleTOF 6600" => Some(InstrumentModel::API6600TripleTOF),
        // T24_WT_1_cj.wiff (SCIEX OS 3.0): "ZenoTOF 7600"
        "ZenoTOF 7600 System" => Some(InstrumentModel::ZenoTOF7600),
        // PXD070374 (SCIEX OS 3.4.5): "ZenoTOF 7600"
        "ZenoTOF 7600+ system" => Some(InstrumentModel::ZenoTOF7600),
        _ => None,
    }
}

/// (Component ID, Serial Number) of the mass spectrometer configuration line of a sample log.
fn log_instrument(log: &[String]) -> Option<(String, String)> {
    for line in log {
        // "Component ID" (Analyst) or "Component Id" (SCIEX OS)
        if !line.to_ascii_lowercase().contains("component id:") {
            continue;
        }
        let field = |key: &str| {
            line.split(',')
                .filter_map(|p| p.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
                .map(|(_, v)| v.trim().to_string())
        };
        return Some((
            field("Component ID")?,
            field("Serial Number").unwrap_or_default(),
        ));
    }
    None
}

/// Child storages and streams of `SampleSubtree/SampleN` seen in the verified fixtures. A sample
/// holding anything else (DAD data, scheduled-MRM windows, ...) is refused.
const SAMPLE_CHILDREN: &[&str] = &[
    "Devices",
    "Idx",
    "Log",
    "PeakFinder",
    "RealTimeSettings",
    "Rsrc",
    "SampleDABE",
    "SampleDAMEx",
    "TDCStatistics",
    "TOFCalibrationData",
];

/// The sample children of the verified SWATH file (T24_WT_1_cj.wiff, SCIEX OS 3.0).
const SWATH_SAMPLE_CHILDREN: &[&str] = &[
    "Devices",
    "Idx",
    "Itc",
    "Log",
    "Rsrc",
    "SampleDABE",
    "SampleDAMEx",
    "TDCInfo",
    "TDCStatistics",
    "TOFCalibrationData",
    "Wiff2SampleInfo",
];

/// The sample children of the verified data-dependent TOF files (TripleTOF 5600+ and 6600 under
/// Analyst TF, ZenoTOF 7600 under SCIEX OS 3.4).
const DEPENDENT_SAMPLE_CHILDREN: &[&str] = &[
    "DDERealTimeData",
    "Devices",
    "Idx",
    "Itc",
    "Log",
    "PeakFinder",
    "RealTimeSettings",
    "Rsrc",
    "SampleDABE",
    "SampleDAMEx",
    "TDCInfo",
    "TDCStatistics",
    "TOFCalibrationData",
    "Wiff2SampleInfo",
];

impl WiffFile {
    /// `WiffFile::create`: open the `.wiff` and check that every sample is a verified acquisition.
    pub(crate) fn open(path: &Path) -> Result<WiffFile> {
        let scan_path = find_scan_file(path).ok_or_else(|| {
            unsupported(format!(
                "{} has no .wiff.scan companion beside it; WIFF files whose scans live inside the .wiff are not supported",
                path.display()
            ))
        })?;
        let mut f = std::fs::File::open(path)?;
        let cfb = Cfb::open(&mut f, path, FORMAT).map_err(decoder_err)?;
        if !cfb.problems.is_empty() {
            return Err(malformed(format!(
                "compound file problems: {}",
                cfb.problems.join("; ")
            )));
        }

        // Method: one period, one MRM experiment.
        let periods = cfb
            .entries
            .iter()
            .filter(|e| !e.is_stream)
            .filter_map(|e| e.path.strip_prefix(&format!("{METHOD}/Period")))
            .filter(|rest| !rest.contains('/'))
            .count();
        if periods != 1 {
            return Err(unsupported(format!(
                "methods with {periods} periods are not supported (only single-period methods are verified)"
            )));
        }
        let exp_dir = |n: u32| format!("{METHOD}/Period0/Experiment{n}");
        let experiments = (0..4096u32)
            .take_while(|&n| has_entry(&cfb, &exp_dir(n)))
            .count();
        if experiments == 0 {
            return Err(malformed("the method has no experiments"));
        }
        let (layout, experiment, swath, starts) = if experiments == 1 {
            let (layout, experiment, starts) = open_mrm(&cfb, &mut f, path)?;
            (layout, experiment, None, starts)
        } else {
            let (swath, starts) = open_swath(&cfb, &mut f, path, experiments)?;
            let experiment = Experiment {
                number: 1,
                targets: Vec::new(),
                scheduled: false,
            };
            (Layout::MassRangeEx, experiment, Some(swath), starts)
        };

        // Samples.
        let sample_count = (1..=4096u32)
            .take_while(|&n| has_entry(&cfb, &format!("SampleSubtree/Sample{n}")))
            .count();
        if sample_count == 0 {
            return Err(malformed(
                "no SampleSubtree/Sample1 storage: not a WIFF data file",
            ));
        }
        if starts.len() != sample_count {
            return Err(malformed(format!(
                "the decoder reports {} samples, the file holds {sample_count}",
                starts.len()
            )));
        }
        let mut samples = Vec::with_capacity(sample_count);
        let mut instrument: Option<(String, String)> = None;
        for n in 1..=sample_count as u32 {
            let sdir = format!("SampleSubtree/Sample{n}");
            for e in &cfb.entries {
                let Some(rest) = e.path.strip_prefix(&format!("{sdir}/")) else {
                    continue;
                };
                let child = rest.split('/').next().unwrap_or("");
                let allowed = match &swath {
                    Some(t) if t.data_dependent => DEPENDENT_SAMPLE_CHILDREN,
                    Some(_) => SWATH_SAMPLE_CHILDREN,
                    None => SAMPLE_CHILDREN,
                };
                // A scheduled MRM sample also holds its windows (SampleDAM).
                let scheduled_child =
                    experiment.scheduled && child.eq_ignore_ascii_case("SampleDAM");
                if !scheduled_child && !allowed.iter().any(|c| c.eq_ignore_ascii_case(child)) {
                    return Err(unsupported(format!(
                        "sample {n} holds {sdir}/{child}, which is not part of a verified acquisition (e.g. DAD data or scheduled-MRM windows)"
                    )));
                }
            }
            let idx = read_stream(&cfb, &mut f, path, &format!("{sdir}/Idx"))
                .ok_or_else(|| malformed(format!("sample {n} has no scan index")))?;
            if index_trailing(idx.len()) != 0 {
                return Err(malformed(format!(
                    "sample {n}: the scan index ends part-way through a record (truncated)"
                )));
            }
            let mut index = parse_index(&idx);
            if swath.as_ref().is_some_and(|t| t.data_dependent) {
                // An acquisition stopped mid-cycle leaves a partial last cycle; pwiz lists
                // neither its spectra nor its TIC/BPC points (MTBLS11360 Col-0-1_N.wiff: 13768
                // records, 1059 whole cycles of 13, TIC 13767 points, last spectrum cycle 1059).
                index.truncate(index.len() / experiments * experiments);
                if index.is_empty() {
                    return Err(malformed(format!(
                        "sample {n}: no whole cycle of {experiments} experiments in the scan index"
                    )));
                }
            } else if swath.is_some() {
                if index.is_empty() || !index.len().is_multiple_of(experiments) {
                    return Err(unsupported(format!(
                        "sample {n}: {} index records are not whole cycles of {experiments} experiments",
                        index.len()
                    )));
                }
            } else if index.iter().any(|r| r.byte_len == 0) {
                return Err(unsupported(format!(
                    "sample {n}: MRM cycles without data are not supported"
                )));
            }
            let name = read_stream(&cfb, &mut f, path, &format!("{sdir}/SampleDABE/DATA"))
                .map(|b| sample_strings(&b))
                .and_then(|s| s.into_iter().next())
                .ok_or_else(|| malformed(format!("sample {n} has no sample name")))?;
            let log: Vec<String> = read_stream(&cfb, &mut f, path, &format!("{sdir}/Log"))
                .map(|b| utf16_runs(&b, 2))
                .unwrap_or_default();
            let inst = log_instrument(&log).ok_or_else(|| {
                unsupported(format!(
                    "sample {n}: no mass spectrometer Component ID in the sample log; the instrument model cannot be determined"
                ))
            })?;
            match &instrument {
                None => instrument = Some(inst),
                Some(first) if *first != inst => {
                    return Err(unsupported(format!(
                        "sample {n} names instrument {:?} (serial {:?}), sample 1 {:?} (serial {:?}); files mixing instruments are not supported",
                        inst.0, inst.1, first.0, first.1
                    )));
                }
                Some(_) => {}
            }
            let start_time_stamp = start_time_stamp(starts[n as usize - 1].as_deref(), n)?;
            let adc = read_adc(&cfb, &mut f, path, &sdir)?;
            let dependent_precursors = if swath.as_ref().is_some_and(|t| t.data_dependent) {
                read_stream(&cfb, &mut f, path, &format!("{sdir}/DDERealTimeData")).ok_or_else(
                    || {
                        unsupported(format!(
                            "sample {n} of a data-dependent method has no DDERealTimeData (no precursors)"
                        ))
                    },
                )?
            } else {
                Vec::new()
            };
            let scheduled_windows = if experiment.scheduled {
                let w = read_stream(
                    &cfb,
                    &mut f,
                    path,
                    &format!("{sdir}/SampleDAM/sMRMPro_adw1/sMRMPro_adw_Times"),
                )
                .map(|b| parse_windows(&b))
                .unwrap_or_default();
                if w.len() != experiment.targets.len() {
                    return Err(unsupported(format!(
                        "sample {n}: {} scheduled windows for {} transitions (windows derived from the method are not verified)",
                        w.len(),
                        experiment.targets.len()
                    )));
                }
                w
            } else {
                Vec::new()
            };
            samples.push(Sample {
                number: n,
                name,
                index,
                start_time_stamp,
                adc,
                dependent_precursors,
                scheduled_windows,
                scan_base: 0,
                rows: OnceLock::new(),
            });
        }
        let (component_id, serial_number) = instrument.expect("at least one sample");
        let instrument_model =
            instrument_model_from_component_id(&component_id).ok_or_else(|| {
                unsupported(format!(
                    "instrument Component ID {component_id:?} has no verified instrument model mapping"
                ))
            })?;

        // `.wiff.scan`: one block per sample, a 24-byte header (u32 0x11111111, u32, u32 sample
        // number, 12 zero bytes) then the scans its index points to.
        let mut h = std::fs::File::open(&scan_path)?;
        let mut pos = SCAN_FILE_HEADER - SAMPLE_BLOCK_HEADER;
        for s in &mut samples {
            let mut head = [0u8; 12];
            h.seek(SeekFrom::Start(pos))?;
            h.read_exact(&mut head)?;
            if le_u32(&head, 0) != Some(SAMPLE_BLOCK_MAGIC) || le_u32(&head, 8) != Some(s.number) {
                return Err(unsupported(format!(
                    "sample {}: its block in the .wiff.scan is not where the earlier samples' data end",
                    s.number
                )));
            }
            s.scan_base = pos + SAMPLE_BLOCK_HEADER;
            let data = s
                .index
                .iter()
                .map(|r| u64::from(r.offset) + u64::from(r.byte_len))
                .max()
                .unwrap_or(0);
            pos = s.scan_base + data;
        }
        let scan_len = std::fs::metadata(&scan_path)?.len();
        if pos > scan_len {
            return Err(malformed(format!(
                "the scan index points past the end of {} ({scan_len} bytes; truncated)",
                scan_path.display()
            )));
        }

        Ok(WiffFile {
            scan_path,
            layout,
            experiment,
            swath,
            samples,
            instrument_model,
            serial_number,
        })
    }

    /// The MRM values of every cycle of `sample` (1-based): one row per index record, one value
    /// per transition.
    pub(crate) fn rows<'a>(&self, sample: &'a Sample) -> Result<&'a [Vec<f32>]> {
        let n = self.experiment.targets.len();
        let rows = sample
            .rows
            .get_or_init(|| self.read_rows(sample, n).map_err(|e| e.to_string()));
        rows.as_deref().map_err(|e| malformed(e.clone()))
    }

    fn read_rows(&self, sample: &Sample, n: usize) -> Result<Vec<Vec<f32>>> {
        let mut f = std::fs::File::open(&self.scan_path)?;
        let mut out = Vec::with_capacity(sample.index.len());
        for (i, r) in sample.index.iter().enumerate() {
            f.seek(SeekFrom::Start(sample.scan_base + u64::from(r.offset)))?;
            let mut buf = vec![0u8; r.byte_len as usize];
            f.read_exact(&mut buf)?;
            let row = expand_zero_runs(&buf, 2 * n)
                .map_err(|e| malformed(format!("sample {} cycle {}: {e}", sample.number, i + 1)))?;
            let values = match (self.layout, row.len()) {
                (Layout::MassRange, len) if len == n => row,
                (Layout::MassRangeEx, len) if len == 2 * n => {
                    if row[..n].iter().any(|&v| v != 0.0) {
                        return Err(unsupported(format!(
                            "sample {} cycle {}: the leading half of an MRM cycle holds non-zero values, whose meaning is unverified",
                            sample.number,
                            i + 1
                        )));
                    }
                    row[n..].to_vec()
                }
                (layout, len) => {
                    return Err(unsupported(format!(
                        "sample {} cycle {}: an MRM cycle of {len} values for {n} transitions is not verified for the {layout:?} layout",
                        sample.number,
                        i + 1
                    )));
                }
            };
            out.push(values);
        }
        Ok(out)
    }

    /// pwiz `getSampleNames`.
    pub(crate) fn sample_names(&self) -> Vec<String> {
        self.samples.iter().map(|s| s.name.clone()).collect()
    }
}

/// The single MRM experiment of a method, or why it is refused.
fn open_mrm(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
) -> Result<(Layout, Experiment, Vec<Option<String>>)> {
    let dir = format!("{METHOD}/Period0/Experiment0");
    let header = read_stream(cfb, f, path, &format!("{dir}/ExperimentHeader"))
        .and_then(|b| parse_experiment_header(&b))
        .ok_or_else(|| malformed("experiment 1 has no ExperimentHeader"))?;
    if header.scan_type != SCAN_TYPE_MRM {
        return Err(unsupported(format!(
            "experiment scan type {} is not supported (only MRM experiments are verified; TOF, Q1/Q3, EMS/EPI, precursor, neutral loss and SIM scans are not)",
            header.scan_type
        )));
    }
    if header.polarity != 0 {
        return Err(unsupported(format!(
            "experiment polarity code {} is not supported (only positive MRM is verified)",
            header.polarity
        )));
    }
    // Scheduled MRM: sMRM flag (u32 at 0x24) 1 with a detection window in seconds at 0x28
    // (MTBLS6084 SL_ST_Blank2.wiff: 120 s). Any other set flag is refused, as is DynaMRM.
    let smrm = read_stream(cfb, f, path, &format!("{dir}/sMRM"));
    let window_s = smrm.as_deref().and_then(parse_smrm_window_s);
    if window_s.is_none()
        && let Some(b) = &smrm
        && le_u32(b, 0x24) != Some(0)
    {
        return Err(unsupported(
            "scheduled MRM (sMRM) with this flag or without a detection window is not verified",
        ));
    }
    if let Some(b) = read_stream(cfb, f, path, &format!("{dir}/DynaMRM"))
        && le_u32(&b, 0x20) != Some(0)
    {
        return Err(unsupported(
            "scheduled MRM (DynaMRM) acquisitions are not supported",
        ));
    }
    let expected = header.range_count as usize;
    let layout = if has_entry(cfb, &format!("{dir}/MassRangeEx/MassRangeEx")) {
        Layout::MassRangeEx
    } else if has_entry(cfb, &format!("{dir}/MassRange/MassRange")) {
        Layout::MassRange
    } else {
        return Err(malformed("experiment 1 has no MassRange stream"));
    };
    let (ranges, starts) = decoder_view(path)?;
    if ranges.len() != expected || expected == 0 {
        return Err(malformed(format!(
            "experiment 1: {} of {expected} transitions parsed",
            ranges.len()
        )));
    }
    if window_s.is_some() && layout != Layout::MassRangeEx {
        return Err(unsupported(
            "scheduled MRM in the MassRange layout is not verified",
        ));
    }
    let targets = ranges
        .iter()
        .map(|r| match window_s {
            Some(w) => scheduled_target(r, w),
            None => target(layout, r),
        })
        .collect::<Result<Vec<_>>>()?;
    let experiment = Experiment {
        number: 1,
        targets,
        scheduled: window_s.is_some(),
    };
    Ok((layout, experiment, starts))
}

/// The pwiz `Target` of one method record. The decoder reads the record's fourth value as the
/// dwell time (ms) in both layouts of an unscheduled MRM experiment (its `dwell_ms` parameter).
/// pwiz reports it as the dwell time in the `MassRangeEx` layout (pwiz-sciex-pressuretrace-srm:
/// MS_dwell_time 0.02), but in the `MassRange` layout as the target's start and end time with
/// dwell time -1 (pwiz-sciex-enolase-srm: "start=100 end=100", MS_dwell_time -0.001), which the
/// cycle time shows is a pwiz mislabel; it is reproduced here.
fn target(layout: Layout, r: &MassRange) -> Result<Target> {
    let ce = r.parameter("CE").ok_or_else(|| {
        unsupported(format!(
            "transition {}/{} has no CE parameter",
            r.first_mz, r.second_mz
        ))
    })?;
    let v4 = r.parameter("dwell_ms").map(f64::from).ok_or_else(|| {
        unsupported(format!(
            "transition {}/{} has no dwell time (a scheduled transition?)",
            r.first_mz, r.second_mz
        ))
    })?;
    if !v4.is_finite() {
        return Err(malformed("non-finite transition dwell value"));
    }
    let q1 = decimal(r.first_mz);
    let q3 = decimal(r.second_mz);
    let (dwell_time, start_time, end_time, compound_id) = match layout {
        // An unnamed transition is reported as "Q1 / Q3" to one decimal ("580.3 / 674.4").
        Layout::MassRange => {
            let name = if r.name.is_empty() {
                format!("{q1:.1} / {q3:.1}")
            } else {
                r.name.clone()
            };
            (-1.0, v4, v4, name)
        }
        Layout::MassRangeEx => {
            if r.name.is_empty() {
                return Err(unsupported(
                    "unnamed transitions in the MassRangeEx layout are not verified",
                ));
            }
            (v4, 0.0, 0.0, r.name.clone())
        }
    };
    Ok(Target {
        q1,
        q3,
        dwell_time,
        collision_energy: f64::from(ce),
        start_time,
        end_time,
        compound_id,
    })
}

/// The pwiz `Target` of a scheduled transition: start and end = the expected retention time
/// -+ half the detection window (minutes), dwell time -1 (MTBLS6084 SL_ST_Blank2.wiff: expected
/// 7.7, window 120 s -> "start=6.7 end=8.7", MS_dwell_time -0.001).
fn scheduled_target(r: &MassRange, window_s: u32) -> Result<Target> {
    let ce = r.parameter("CE").ok_or_else(|| {
        unsupported(format!(
            "transition {}/{} has no CE parameter",
            r.first_mz, r.second_mz
        ))
    })?;
    let rt = f64::from(r.expected_rt_min);
    if !rt.is_finite() || rt <= 0.0 {
        return Err(unsupported(format!(
            "scheduled transition {}/{} has no expected retention time (unscheduled transitions in a scheduled method are not verified)",
            r.first_mz, r.second_mz
        )));
    }
    if r.name.is_empty() {
        return Err(unsupported(
            "unnamed transitions in the MassRangeEx layout are not verified",
        ));
    }
    let half = f64::from(window_s) / 120.0;
    Ok(Target {
        q1: decimal(r.first_mz),
        q3: decimal(r.second_mz),
        dwell_time: -1.0,
        collision_energy: f64::from(ce),
        start_time: rt - half,
        end_time: rt + half,
        compound_id: r.name.clone(),
    })
}

/// The decoder's transitions of experiment 1 and each sample's start (`SciexDataset` keeps
/// them private; its `vendor_metadata` reports them).
fn decoder_view(path: &Path) -> Result<(Vec<MassRange>, Vec<Option<String>>)> {
    let ds = SciexDataset::open(path).map_err(decoder_err)?;
    let meta = ds.vendor_metadata().map_err(decoder_err)?;
    let ranges = meta["experiments"]
        .get(0)
        .and_then(|e| e["mass_ranges"].as_array())
        .and_then(|a| a.iter().map(mass_range).collect::<Option<Vec<_>>>())
        .ok_or_else(|| malformed("the decoder reports no readable transitions for experiment 1"))?;
    Ok((ranges, sample_starts(&meta)))
}

fn mass_range(v: &Value) -> Option<MassRange> {
    let f = |k: &str| v[k].as_f64().map(|x| x as f32);
    Some(MassRange {
        first_mz: f("first_mz")?,
        second_mz: f("second_mz")?,
        expected_rt_min: f("expected_rt_min").unwrap_or(f32::NAN),
        name: v["name"].as_str()?.to_string(),
        parameters: v["parameters"]
            .as_object()?
            .iter()
            .map(|(k, x)| Some((k.clone(), x.as_f64()? as f32)))
            .collect::<Option<_>>()?,
    })
}

/// `encode_xml_datetime` of sample `n`'s acquisition start: pwiz writes the local clock with
/// "Z" (both fixtures: 2007-09-18T21:59:06Z). The decoder reports the local clock with the
/// computer's UTC offset when it can infer one (`2007-09-18T21:59:06.000-07:00`); the offset
/// is dropped.
fn start_time_stamp(started_at: Option<&str>, n: u32) -> Result<String> {
    let s = started_at
        .ok_or_else(|| unsupported(format!("sample {n}: the decoder reports no start time")))?;
    let clock = s.get(..19).filter(|c| {
        let b = c.as_bytes();
        b.iter().enumerate().all(|(i, &ch)| match i {
            4 | 7 => ch == b'-',
            10 => ch == b'T',
            13 | 16 => ch == b':',
            _ => ch.is_ascii_digit(),
        })
    });
    // SampleTable holds whole seconds, so the decoder's fraction is always `.000`.
    let rest = s.get(19..).unwrap_or("");
    let rest = rest.strip_prefix(".000").unwrap_or(rest);
    let zone_ok = rest.is_empty()
        || (rest.len() == 6
            && matches!(rest.as_bytes()[0], b'+' | b'-')
            && rest.as_bytes()[3] == b':');
    match clock {
        Some(c) if zone_ok => Ok(format!("{c}Z")),
        _ => Err(malformed(format!("sample {n}: start time {s:?}"))),
    }
}

/// LC device channels of a sample (`Devices/Device_K/{Channel,DevData}`), in device then channel
/// order, as pwiz numbers its ADC traces. Verified on pwiz-sciex-pressuretrace-srm: channels
/// "Column Pressure" (psi) and "Pump A/B Flowrate" (nL/min) at 2 Hz; the values are reported
/// unscaled at time index/rate. Other units or rates are refused.
fn read_adc(cfb: &Cfb, f: &mut std::fs::File, path: &Path, sdir: &str) -> Result<Vec<AdcTrace>> {
    let mut out = Vec::new();
    for k in 0..64u32 {
        let ddir = format!("{sdir}/Devices/Device_{k}");
        if !has_entry(cfb, &ddir) {
            break;
        }
        let ch = read_stream(cfb, f, path, &format!("{ddir}/Channel"))
            .ok_or_else(|| unsupported(format!("{ddir} has no Channel stream")))?;
        let declared = le_u16(&ch, STREAM_PREAMBLE + 4).unwrap_or(0) as usize;
        let channels = parse_device_channels(&ch);
        if channels.len() != declared || declared == 0 {
            return Err(unsupported(format!(
                "{ddir}: {} of {declared} device channels parsed",
                channels.len()
            )));
        }
        let data = read_stream(cfb, f, path, &format!("{ddir}/DevData"))
            .ok_or_else(|| unsupported(format!("{ddir} has no DevData stream")))?;
        if (data.len().saturating_sub(STREAM_PREAMBLE)) % (8 * declared) != 0 {
            return Err(unsupported(format!(
                "{ddir}: DevData is not whole rows of {declared} values"
            )));
        }
        let values = parse_device_data(&data, declared);
        for (c, v) in channels.into_iter().zip(values) {
            let unit = c.unit.clone().unwrap_or_default();
            let lower = c.name.to_ascii_lowercase();
            let verified_unit = if lower.contains("pressure") {
                unit == "psi"
            } else if lower.contains("flow") {
                unit == "nL/min"
            } else {
                true
            };
            if !verified_unit {
                return Err(unsupported(format!(
                    "{ddir}: device channel {:?} in {unit:?} is not verified (pressure in psi and flow rate in nL/min are)",
                    c.name
                )));
            }
            if c.rate_hz != 2.0 {
                return Err(unsupported(format!(
                    "{ddir}: device channel {:?} sampled at {} Hz is not verified (2 Hz is)",
                    c.name, c.rate_hz
                )));
            }
            out.push(AdcTrace {
                name: c.name,
                rate_hz: c.rate_hz,
                values: v,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_is_shortest_f32_form() {
        assert_eq!(decimal(580.31), 580.31);
        assert_eq!(decimal(487.257), 487.257);
    }

    #[test]
    fn instrument_from_log_line() {
        let log = vec![
            "Mass Spectrometer:4000 Q TRAP:0:,Config Table Version: 10,Component Name: Linear Ion Trap Quadrupole LC/MS/MS Mass Spectrometer,Component ID: 4000 Q TRAP,Manufacturer: AB Sciex Instruments,Model: 1004229-AP, Serial Number: U016980608".to_string(),
        ];
        let (id, serial) = log_instrument(&log).unwrap();
        assert_eq!(id, "4000 Q TRAP");
        assert_eq!(serial, "U016980608");
        assert_eq!(
            instrument_model_from_component_id(&id),
            Some(InstrumentModel::API4000QTrap)
        );
        assert_eq!(instrument_model_from_component_id("TripleTOF 5600"), None);
    }

    #[test]
    fn unnamed_old_layout_transition_is_q1_slash_q3() {
        let r = MassRange {
            first_mz: 643.86,
            second_mz: 561.37,
            expected_rt_min: f32::NAN,
            name: String::new(),
            parameters: vec![("CE".into(), 30.0), ("dwell_ms".into(), 100.0)],
        };
        let t = target(Layout::MassRange, &r).unwrap();
        assert_eq!(t.compound_id, "643.9 / 561.4");
        assert_eq!(
            (t.start_time, t.end_time, t.dwell_time),
            (100.0, 100.0, -1.0)
        );
        assert!(target(Layout::MassRangeEx, &r).is_err());
    }

    #[test]
    fn swath_window_table() {
        let mut b = vec![0u8; 0x28];
        b[0x24] = 1;
        b[0x26] = 2;
        for (lo, hi) in [(399.5f64, 406.5f64), (405.5, 412.5)] {
            b.extend_from_slice(&lo.to_le_bytes());
            b.extend_from_slice(&hi.to_le_bytes());
            b.extend_from_slice(&0f32.to_le_bytes());
        }
        assert_eq!(
            parse_swath_windows(&b).unwrap(),
            vec![(399.5, 406.5, 0.0), (405.5, 412.5, 0.0)]
        );
        b.push(0);
        assert!(parse_swath_windows(&b).is_err());
    }

    #[test]
    fn tof_software_rule() {
        // IDA: Analyst TF (TripleTOF 5600+, 6600) and SCIEX OS (ZenoTOF 7600) are verified.
        assert!(empty_records_bpc_zero("Analyst TF 1.8.1", true).unwrap());
        assert!(!empty_records_bpc_zero("SCIEX OS 3.4.5", true).unwrap());
        // SWATH: only SCIEX OS (T24_WT_1_cj.wiff) is verified.
        assert!(!empty_records_bpc_zero("SCIEX OS 3.0.0", false).unwrap());
        assert!(empty_records_bpc_zero("Analyst TF 1.8.1", false).is_err());
        // Anything else fails closed.
        assert!(empty_records_bpc_zero("Analyst 1.7.2", true).is_err());
        assert!(empty_records_bpc_zero("", false).is_err());
    }

    #[test]
    fn sciex_os_log_line() {
        let log = vec![
            "Mass Spectrometer: ZenoTOF 7600 System,Firmware Version: AION_QTOF_ICX Version: 0 05 (0 05),Component Name: ZenoTOF 7600 System,Component Id: ZenoTOF 7600 System,Manufacturer: AB Sciex Instruments,Serial Number: FB23022206".to_string(),
        ];
        let (id, serial) = log_instrument(&log).unwrap();
        assert_eq!(serial, "FB23022206");
        assert_eq!(
            instrument_model_from_component_id(&id),
            Some(InstrumentModel::ZenoTOF7600)
        );
    }

    #[test]
    fn start_time_stamp_drops_the_offset() {
        assert_eq!(
            start_time_stamp(Some("2007-09-18T21:59:06.000-07:00"), 1).unwrap(),
            "2007-09-18T21:59:06Z"
        );
        assert_eq!(
            start_time_stamp(Some("2007-09-18T21:59:06-07:00"), 1).unwrap(),
            "2007-09-18T21:59:06Z"
        );
        assert!(start_time_stamp(Some("2007-09-18T21:59:06.500-07:00"), 1).is_err());
        assert_eq!(
            start_time_stamp(Some("2019-03-29T11:53:15"), 1).unwrap(),
            "2019-03-29T11:53:15Z"
        );
        assert!(start_time_stamp(None, 1).is_err());
        assert!(start_time_stamp(Some("2019-03-29"), 1).is_err());
    }
}
