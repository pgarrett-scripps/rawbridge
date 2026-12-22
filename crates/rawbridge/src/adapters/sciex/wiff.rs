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
    SCAN_TYPE_ENHANCED_MS, SCAN_TYPE_ENHANCED_PRODUCT_ION, SCAN_TYPE_ENHANCED_RESOLUTION,
    SCAN_TYPE_MRM, SCAN_TYPE_Q1, SCAN_TYPE_TOF_MS, SCAN_TYPE_TOF_PRODUCT, STREAM_PREAMBLE,
    decode_grid_scan, dependent_charges, expand_zero_runs, index_trailing, parse_device_channels,
    parse_device_data, parse_experiment_header, parse_index, parse_smrm_window_s, parse_windows,
    precursor_slot, sample_strings, utf16_runs,
};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const FORMAT: &str = "sciex-wiff";
const MAX_STREAM: u64 = 1 << 30;
/// The storage of acquisition method `method` (1-based).
fn method_dir(method: u32) -> String {
    format!("MethodSubtree/Method{method}/DeviceMethod0")
}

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

/// One MRM experiment of period 1.
#[derive(Clone, Debug)]
pub(crate) struct Experiment {
    /// 1-based (`getExperimentNumber`).
    pub number: i32,
    /// `ExperimentHeader` polarity: each experiment its own, so a method may switch polarity
    /// between experiments (MTBLS14720 e11.wiff: experiment 1 negative, 2 positive).
    pub polarity: Polarity,
    pub targets: Vec<Target>,
    /// Scheduled MRM (`sMRM` flag set): each transition is acquired only inside its window.
    pub scheduled: bool,
    /// Scheduled MRM whose samples store no windows: each transition's window (start ms, end
    /// ms) from the method; empty when the samples store them or nothing is scheduled.
    pub method_windows: Vec<(f64, f64)>,
    /// A scanning experiment whose data are grid scans (no targets then): a data-dependent
    /// enhanced product ion (EPI) scan after an MRM survey, or a method's single Q1 or product
    /// ion scan; `None` for an MRM experiment.
    pub product_ion: Option<ProductIon>,
}

/// A scanning (grid-scan) experiment.
#[derive(Clone, Debug)]
pub(crate) struct ProductIon {
    /// 1 for a Q1 scan, 2 for a product ion or EPI scan.
    pub ms_level: i32,
    /// `getAcquisitionMassRange`: the smallest mass-range start to the largest end
    /// (`MassRangeEx` f32 at 0 and 4 of each range; PXD009850: 100-1000).
    pub scan_window: (f64, f64),
    /// The method collision energy (first mass range's CE, magnitude); `None` for a Q1 scan.
    pub collision_energy: Option<f64>,
    /// A product ion scan's fixed precursor (`ExperimentHeader` f64 at 0x2A; MTBLS15115: 150).
    pub fixed_precursor: Option<f64>,
    /// An EPI scan triggered by the survey, its precursor in `DDERealTimeData`, or the enhanced
    /// resolution scan that precedes it, which takes a slot there too.
    pub data_dependent: bool,
    /// Isolation window offset of the precursor, or of a precursor ion scan's product.
    pub isolation_offset: f64,
    /// Precursor ion or neutral loss scan (MTBLS143 SGN): `fixed_precursor` holds the product
    /// ion (precursor ion scan) or the neutral loss (neutral loss scan).
    pub scan: GridScan,
}

/// A grid scan's spectrum type as pwiz reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridScan {
    /// Q1 (MS1), product ion or EPI scan (MSn).
    Other,
    /// Enhanced MS or enhanced resolution scan (MS1).
    Survey,
    /// Precursor ion scan: pwiz's "precursor ion spectrum", the fixed product ion as an
    /// isolation window target +-0.5 of a product, no precursor.
    PrecursorIon,
    /// Neutral loss scan: pwiz's "constant neutral loss spectrum", the loss as a selected ion
    /// m/z with beam-type CID and no collision energy or isolation window.
    NeutralLoss,
}

/// Scan type codes of a precursor ion and a neutral loss scan (MTBLS143 SGN: 50 precursor ion
/// experiments, then one neutral loss).
const SCAN_TYPE_PRECURSOR_ION: u16 = 5;
const SCAN_TYPE_NEUTRAL_LOSS: u16 = 7;

/// Scan type code of a product ion scan (MTBLS15115 methods 4 and 5; pwiz: MSn spectrum with
/// the fixed precursor).
const SCAN_TYPE_PRODUCT_ION: u16 = 6;

/// pwiz's isolation window offsets (m/z either side of the precursor) at the method's Q1
/// resolution setting: 0.5 at 1, 1.0 at 0. Setting 1:
/// PXD069939, PXD070374, PXD028735, MTBLS11360, PXD009850, PXD022088, MTBLS15115, MTBLS143;
/// setting 0: PXD015129 and, on a refused instrument, PXD001824. Any other is refused.
fn isolation_offset(experiment_header: &[u8], experiment: usize) -> Result<f64> {
    match le_u16(experiment_header, Q1_RESOLUTION) {
        Some(1) => Ok(0.5),
        Some(0) => Ok(1.0),
        other => Err(unsupported(format!(
            "experiment {experiment}: quadrupole resolution setting {other:?} is not verified, so the isolation width is unknown"
        ))),
    }
}

/// `ExperimentHeader` offsets of the two quadrupoles' resolution settings (u16).
const Q1_RESOLUTION: usize = 0x3A;
const Q3_RESOLUTION: usize = 0x3C;

/// A grid scan (EPI) as pwiz lists it.
pub(crate) struct GridSpectrum {
    pub mz: Vec<f64>,
    pub intensity: Vec<f64>,
    /// The largest intensity and the m/z of its first point.
    pub base_peak: Option<(f64, f64)>,
}

/// The pwiz points of a grid scan. A point's m/z is the grid value rounded to 0.01 (but see
/// `shift`), its intensity count x segment scale. A zero point goes on either side of every run of
/// points, but not before the first or after the last (the decoder's rule).
pub(crate) fn grid_spectrum(bytes: &[u8]) -> std::result::Result<GridSpectrum, String> {
    let g = decode_grid_scan(bytes)?;
    // pwiz cuts the first segment's start to three decimals and counts every point from there: a
    // start stored just below its value (607.4399999999999) puts the whole scan 0.001 low
    // (PXD001824: 112881 of 1062432 points, all of them in such scans; every EPI scan of PXD022088).
    let start = g.segments.first().map_or(0.0, |s| s.first * 1000.0);
    let shift = (start.trunc() - start.round()) / 1000.0;
    let at = |k: u64| -> Option<f64> {
        let m = (g.at(k)?.0 * 100.0).round() / 100.0 + shift;
        Some((m * 1000.0).round() / 1000.0)
    };
    // pwiz takes the intensity scale of the next segment once a point lies above that segment's
    // start, but moves on by one segment per point only: the first point after a segment without
    // counts has the skipped segment's scale, and one exactly on a start the previous segment's
    // (PXD001824, enhanced resolution: 145 points on 103 of 816 spectra).
    let mut segment = 0;
    let mut mz = Vec::with_capacity(g.points.len() * 2);
    let mut intensity = Vec::with_capacity(g.points.len() * 2);
    let mut base_peak: Option<(f64, f64)> = None;
    let mut last: Option<u64> = None;
    for (i, &(k, count)) in g.points.iter().enumerate() {
        if last.is_some_and(|l| l + 1 < k)
            && let Some(m) = at(k - 1)
        {
            mz.push(m);
            intensity.push(0.0);
        }
        let m = at(k).ok_or_else(|| format!("point at step {k} lies past the grid"))?;
        if g.segments.get(segment + 1).is_some_and(|s| m > s.first) {
            segment += 1;
        }
        let v = f64::from(count) * g.segments[segment].scale;
        if base_peak.is_none_or(|b| v > b.0) {
            base_peak = Some((v, m));
        }
        mz.push(m);
        intensity.push(f64::from(v as f32));
        last = Some(k);
        if g.points.get(i + 1).is_some_and(|p| p.0 > k + 1)
            && let Some(m) = at(k + 1)
        {
            mz.push(m);
            intensity.push(0.0);
            last = Some(k + 1);
        }
    }
    Ok(GridSpectrum {
        mz,
        intensity,
        base_peak,
    })
}

/// Each mass range's (start, end) in a `MassRangeEx` stream (f32 at 0 and 4 of a range record;
/// the decoder reads the second as a u32).
fn mass_range_bounds(b: &[u8], count: usize) -> Option<Vec<(f32, f32)>> {
    let n_params = le_u32(b, STREAM_PREAMBLE + 4)? as usize;
    if n_params > 64 {
        return None;
    }
    let mut p = STREAM_PREAMBLE + 8;
    // `count` is read from the file: each range takes at least 22 bytes, so cap the reservation.
    let mut out = Vec::with_capacity(count.min(b.len() / 22));
    for _ in 0..count {
        out.push((le_f32(b, p)?, le_f32(b, p + 4)?));
        p += 22 + le_u16(b, p + 20)? as usize;
        for _ in 0..n_params {
            p += 2 + le_u16(b, p)? as usize + 12;
        }
    }
    (p <= b.len()).then_some(out)
}

/// One LC device channel (pwiz `getADCTraceName` / `getADCTrace`).
#[derive(Clone, Debug)]
pub(crate) struct AdcTrace {
    pub name: String,
    pub rate_hz: f64,
    pub values: Vec<f64>,
}

impl Sample {
    /// Whether transition `k` of scheduled experiment `e` (0-based) is in pwiz's SIC at index
    /// record `i`, a record of that experiment in a method of `n_exp` experiments. The record
    /// stands for the time from the midpoint with the experiment's previous record to the
    /// midpoint with its next one (unbounded at either end of the run), and is kept when that
    /// span meets the transition's stored window, both ends included. This reproduces every
    /// scheduled SIC of MTBLS6084 SL_ST_Blank2.wiff (one experiment, 165 transitions; there the
    /// record's own time inside the window gives the same points, including window-edge
    /// records whose TIC is 0) and of MTBLS14720 e11.wiff (two experiments, 80 transitions,
    /// where the record's own time misses a point on 27 of them).
    pub(crate) fn scheduled_active(&self, e: usize, k: usize, i: usize, n_exp: usize) -> bool {
        let Some(&(start, end)) = self.scheduled_windows.get(e).and_then(|w| w.get(k)) else {
            return false;
        };
        let t = |j: usize| self.index.get(j).map(|r| r.time_ms);
        let Some(here) = t(i) else {
            return false;
        };
        let from = i
            .checked_sub(n_exp)
            .and_then(t)
            .map_or(f64::NEG_INFINITY, |prev| (prev + here) / 2.0);
        let to = t(i + n_exp).map_or(f64::INFINITY, |next| (here + next) / 2.0);
        from <= end && to >= start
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
    /// EPI precursor charge states (`DDERealTimeDataEx`) by (cycle, position among the
    /// data-dependent experiments), both from 1; a precursor without one is not listed.
    dependent_charges: HashMap<(u32, u32), u16>,
    /// Scheduled MRM: per experiment, each transition's acquisition window (start ms, end ms)
    /// from `SampleDAM/sMRMPro_adw<experiment>/sMRMPro_adw_Times`, else the method's; empty for
    /// an unscheduled experiment.
    scheduled_windows: Vec<Vec<(f64, f64)>>,
    /// Length of its data in the `.wiff.scan`.
    data_len: u64,
    scan_base: u64,
    rows: OnceLock<std::result::Result<Vec<Vec<f32>>, String>>,
    /// Why the sample cannot be read as this method's run: it follows another acquisition
    /// method, or has no scan index (pwiz fails such a run: MTBLS143 SGN samples 2 and 34).
    pub unreadable: Option<String>,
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
    /// Isolation window offset of a data-dependent precursor (0 where there is none).
    pub isolation_offset: f64,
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

/// A TOF scan as the decoder reads it.
pub(crate) struct TofScan {
    pub mz: Vec<f64>,
    pub intensity: Vec<f64>,
    pub base_peak_mz: Option<f64>,
    /// The m/z of TDC bin 0, given when the index record stores no base-peak position.
    pub bin_0_mz: Option<f64>,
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
    /// record `record`, without the zero counts before its first non-zero point and after its
    /// last one: the vendor library leaves them out (observed on every spectrum of the oracle
    /// slices of seven TOF files). There can be two: the empty step the decoder adds, and a zero
    /// count stored before it (PXD028735, TripleTOF 5600 and 6600).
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
        let end = intensity
            .iter()
            .rposition(|&v| v != 0.0)
            .map_or(0, |i| i + 1);
        mz.truncate(end);
        intensity.truncate(end);
        let start = intensity.iter().position(|&v| v != 0.0).unwrap_or(0);
        mz.drain(..start);
        intensity.drain(..start);
        Ok(TofScan {
            mz,
            intensity,
            base_peak_mz: sp.base_peak_mz,
            bin_0_mz: sp.extra.get("tdc_bin_0_mz").and_then(Value::as_f64),
        })
    }
}

/// Whether pwiz's BPC is 0 at TOF index records without data, from the software that wrote
/// the file, or why the file is refused: Analyst TF gives 0, SCIEX OS the stored value (see
/// [`Swath::empty_records_bpc_zero`]). Verified from both for data-dependent files (TripleTOF
/// 5600+ and 6600 under Analyst TF, ZenoTOF 7600 under SCIEX OS) and for SWATH (TripleTOF 6600
/// and 5600 under Analyst TF, PXD066161 and MTBLS851; ZenoTOF 7600 under SCIEX OS,
/// T24_WT_1_cj.wiff).
fn empty_records_bpc_zero(software: &str) -> Result<bool> {
    if software.starts_with("SCIEX OS") {
        Ok(false)
    } else if software.starts_with("Analyst TF") {
        Ok(true)
    } else {
        Err(unsupported(format!(
            "TOF data written by {software:?} are not verified (Analyst TF and SCIEX OS are)"
        )))
    }
}

/// The open-decoder view of a SWATH file, or why it is refused.
fn open_swath(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    method: u32,
    experiments: usize,
) -> Result<(Swath, Vec<Option<String>>)> {
    let mdir = method_dir(method);
    let ds = SciexDataset::open_method(path, method).map_err(decoder_err)?;
    let meta = ds.vendor_metadata().map_err(decoder_err)?;
    let exps = meta["experiments"].as_array().cloned().unwrap_or_default();
    if exps.len() != experiments {
        return Err(malformed(format!(
            "the decoder reports {} experiments, the method holds {experiments}",
            exps.len()
        )));
    }
    let table = read_stream(cfb, f, path, &format!("{mdir}/SWATHMethod")).ok_or_else(|| {
        unsupported(format!(
            "methods with {experiments} experiments are supported only as SWATH or data-dependent TOF (one TOF MS experiment then TOF product-ion experiments, with a SWATHMethod table); this method has no SWATHMethod table"
        ))
    })?;
    // Data-dependent (IDA): a `DDE` method storage and a SWATHMethod table with no windows:
    // 38 bytes ending before the count (TripleTOF 5600+ and 6600, Analyst TF) or 40 with count
    // 0 at 0x26 (ZenoTOF 7600, SCIEX OS 3.4).
    let no_windows = table.len() <= 0x28 && table.get(0x26..0x28).is_none_or(|c| c == [0, 0]);
    let data_dependent = has_entry(cfb, &format!("{mdir}/DDE")) && no_windows;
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
        // SWATH and IDA in both polarities (negative SWATH: TripleTOF 5600, MTBLS851
        // fresh_Mar1_neg.wiff; negative IDA: TripleTOF 6600, MTBLS11360 Col-0-1_N.wiff).
        let polarity = match e["polarity"].as_str() {
            Some("positive") => Polarity::Positive,
            Some("negative") => Polarity::Negative,
            other => {
                return Err(unsupported(format!(
                    "experiment {} polarity {other:?} is not supported",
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
        // One to three mass ranges, SWATH or IDA (MTBLS851's SWATH experiments have two or
        // three); the scan window comes from ExperimentHeaderEx either way.
        if ranges.is_empty() {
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
        // pwiz reports no collision energy spread, only the method collision energy: IDA
        // (spread 5 on the 5600+, 15 on the 6600) and SWATH (5 on PXD066161's 6600, 35 on
        // MTBLS851's 5600).
        let header_ex = read_stream(
            cfb,
            f,
            path,
            &format!("{mdir}/Period0/Experiment{i}/ExperimentHeaderEx"),
        )
        .ok_or_else(|| malformed(format!("experiment {} has no ExperimentHeaderEx", i + 1)))?;
        // Every m/z depends on it, so an unknown value is refused before anything is read.
        if rawbridge_sciex::layout::tdc_step(&header_ex) == 0 {
            return Err(unsupported(format!(
                "experiment {}: the number of TDC bins per step in ExperimentHeaderEx is not verified, so m/z cannot be computed",
                i + 1
            )));
        }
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
            (None, (ce != 0.0).then(|| shortest(ce.abs() as f32)))
        } else {
            // The window's collision energy as an absolute value: fixed, or the per-window value
            // that rolling collision energy stores (PXD066161: 22.079 on window 1, as pwiz); the
            // SWATH table's spread is not reported. A CE of 0 (no stored value) is refused.
            let ce = param("CE")
                .filter(|v| v.is_finite() && *v != 0.0)
                .ok_or_else(|| {
                    unsupported(format!("experiment {}: no stored collision energy", i + 1))
                })?;
            let (lo, hi, _ces) = windows[i - 1];
            // As the f32 widened, not its shortest decimal (W6 window 1: 22.07931137085).
            (Some((lo, hi)), Some(f64::from(ce.abs() as f32)))
        };
        let offset = if i > 0 && data_dependent {
            let header = read_stream(
                cfb,
                f,
                path,
                &format!("{mdir}/Period0/Experiment{i}/ExperimentHeader"),
            )
            .ok_or_else(|| malformed(format!("experiment {} has no ExperimentHeader", i + 1)))?;
            isolation_offset(&header, i + 1)?
        } else {
            0.0
        };
        out.push(SwathExperiment {
            isolation_offset: offset,
            number: i as i32 + 1,
            ms_level: if i == 0 { 1 } else { 2 },
            polarity,
            scan_window,
            isolation,
            collision_energy,
        });
    }
    let empty_records_bpc_zero = empty_records_bpc_zero(meta["software"].as_str().unwrap_or(""))?;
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

/// `SampleSubtree/SampleTable`: u16 method count and u16 sample count at 0x28, then one 30-byte
/// record per sample from 0x30 holding its sample number (u16 at 0) and method number (u16 at
/// 0x16). Each sample's method, or `None` if the table does not match `methods` (MTBLS15115,
/// MTBLS143).
fn parse_sample_table(b: &[u8], methods: usize) -> Option<Vec<u32>> {
    let (nm, ns) = (usize::from(le_u16(b, 0x28)?), usize::from(le_u16(b, 0x2A)?));
    if nm != methods {
        return None;
    }
    (0..ns)
        .map(|i| {
            let at = 0x30 + 30 * i;
            let (number, method) = (le_u16(b, at)?, le_u16(b, at + 0x16)?);
            (usize::from(number) == i + 1 && (1..=nm).contains(&usize::from(method)))
                .then_some(u32::from(method))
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
    /// The MRM experiments, one record each per cycle; empty in a TOF file.
    pub experiments: Vec<Experiment>,
    /// The method's periods; pwiz numbers the experiments through them and calls every one
    /// period 1 (MTBLS143 SGP).
    periods: Vec<Period>,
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

/// The shortest decimal form of a method f32.
fn shortest(x: f32) -> f64 {
    x.to_string().parse().unwrap_or(f64::from(x))
}

/// A method f32 as pwiz reports Q1, Q3 and the expected retention time: to the decimals single
/// precision resolves at its size, floor(log10(2^24 / x)), so 5 below 167.77 and 4 from there to
/// 1677.7. It is rounded half up one decimal at a time from two decimals further, which is not
/// one rounding: 430.2408447 gives .240845, .24085, then 430.2409. This gives all 4100 Q1 and Q3
/// and all 1872 scheduled windows of PXD005017, PXD022088, MTBLS14720, MTBLS6084, MTBLS14273
/// and ZEN7845394.
pub(crate) fn decimal(x: f32) -> f64 {
    let wide = f64::from(x);
    let decimals = (f64::from(1u32 << 24) / wide.abs()).log10().floor();
    // Outside this range the product below would not be exact (or x is 0 or not finite).
    if !(0.0..=10.0).contains(&decimals) {
        return wide;
    }
    let scale = 10f64.powi(decimals as i32);
    let mut v = (wide.abs() * scale * 100.0 + 0.5).floor();
    for _ in 0..2 {
        v = ((v + 5.0) / 10.0).floor();
    }
    (v / scale).copysign(wide)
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
        // PXD028735 LFQ_TTOF5600_DDA_Condition_A_Sample_Alpha_01.wiff: "TripleTOF 5600"
        "TripleTOF 5600" => Some(InstrumentModel::API5600TripleTOF),
        // MTBLS11360 Col-0-1_N.wiff: "TripleTOF 6600"
        "TripleTOF 6600" => Some(InstrumentModel::API6600TripleTOF),
        // T24_WT_1_cj.wiff (SCIEX OS 3.0): "ZenoTOF 7600"
        "ZenoTOF 7600 System" => Some(InstrumentModel::ZenoTOF7600),
        // PXD070374 (SCIEX OS 3.4.5): "ZenoTOF 7600"
        "ZenoTOF 7600+ system" => Some(InstrumentModel::ZenoTOF7600),
        // MTBLS851 fresh_Mar1_neg.wiff (Analyst TF 1.6): "TripleTOF 5600"
        "Triple TOF 5600" => Some(InstrumentModel::API5600TripleTOF),
        // ZEN22807392, MTBLS15115, MTBLS143 SGN/SGP: "QTRAP 5500"
        "QTRAP 5500" => Some(InstrumentModel::API5500QTrap),
        // PXD005017 Mix-moss_..._01.wiff: "QTRAP 4500"
        "QTRAP 4500" => Some(InstrumentModel::API4500QTrap),
        // MTBLS14273 001_Blank_1.wiff: "Triple Quad 7500"
        "SCIEX Triple Quad 7500" => Some(InstrumentModel::TripleQuad7500),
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

/// The sample children of the verified SWATH files (T24_WT_1_cj.wiff, SCIEX OS 3.0; PXD066161
/// and MTBLS851, Analyst TF, which add the peak finder and real-time settings and, on the 5600,
/// a `PeakDataHeader`).
const SWATH_SAMPLE_CHILDREN: &[&str] = &[
    "Devices",
    "Idx",
    "Itc",
    "Log",
    "PeakDataHeader",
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

/// The sample children of the verified data-dependent TOF files (TripleTOF 5600+ and 6600 under
/// Analyst TF, ZenoTOF 7600 under SCIEX OS 3.4; PXD015129 adds a `PeakDataHeader`).
const DEPENDENT_SAMPLE_CHILDREN: &[&str] = &[
    "DDERealTimeData",
    "Devices",
    "Idx",
    "Itc",
    "Log",
    "PeakDataHeader",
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
    /// The file as run 1 (the first sample) sees it.
    pub(crate) fn open(path: &Path) -> Result<WiffFile> {
        Self::open_run(path, 0)
    }

    /// The file described by the acquisition method of run `run` (0-based sample position).
    /// A file may hold several methods, each sample naming its own in `SampleTable`
    /// (MTBLS15115: 7 samples over 7 single-experiment methods); the samples of other methods
    /// are listed (pwiz counts them as runs) but only their scan blocks are read.
    pub(crate) fn open_run(path: &Path, run: usize) -> Result<WiffFile> {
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

        // Acquisition methods: one per group of samples, each sample naming its own in
        // `SampleTable`.
        let methods = cfb
            .entries
            .iter()
            .filter(|e| !e.is_stream)
            .filter_map(|e| e.path.strip_prefix("MethodSubtree/Method"))
            .filter(|rest| !rest.contains('/'))
            .count();
        let sample_methods = if methods == 1 {
            None
        } else {
            let table = read_stream(&cfb, &mut f, path, "SampleSubtree/SampleTable")
                .ok_or_else(|| malformed(format!("{methods} methods and no SampleTable")))?;
            Some(parse_sample_table(&table, methods).ok_or_else(|| {
                unsupported("SampleTable is not the verified layout (u16 method and sample counts at 0x28, 30-byte records from 0x30)")
            })?)
        };
        let method = sample_methods
            .as_ref()
            .map_or(Some(1), |m| m.get(run).copied())
            .ok_or_else(|| malformed(format!("no sample {} in SampleTable", run + 1)))?;
        let mdir = method_dir(method);
        // Method: one period, or several of precursor ion and neutral loss scans.
        let period_count = cfb
            .entries
            .iter()
            .filter(|e| !e.is_stream)
            .filter_map(|e| e.path.strip_prefix(&format!("{mdir}/Period")))
            .filter(|rest| !rest.contains('/'))
            .count();
        let mut periods = Vec::with_capacity(period_count);
        let mut exp_dirs: Vec<String> = Vec::new();
        let mut planned_records = 0usize;
        for p in 0..period_count {
            let found: Vec<String> = (0..4096u32)
                .map(|n| format!("{mdir}/Period{p}/Experiment{n}"))
                .take_while(|d| has_entry(&cfb, d))
                .collect();
            if found.is_empty() {
                return Err(malformed("the method has no experiments"));
            }
            periods.push(Period {
                first_experiment: exp_dirs.len(),
                experiments: found.len(),
                first_record: planned_records,
            });
            if period_count > 1 {
                let stream = read_stream(
                    &cfb,
                    &mut f,
                    path,
                    &format!("{mdir}/Period{p}/PeriodStream"),
                );
                let cycles = stream
                    .as_deref()
                    .and_then(parse_period)
                    .filter(|&(cycles, n)| n == found.len() && cycles > 0)
                    .and_then(|(cycles, n)| cycles.checked_mul(n)?.checked_add(planned_records));
                planned_records = cycles.ok_or_else(|| {
                    unsupported(format!(
                        "period {}: PeriodStream is not in the verified layout, so its scans cannot be told from the other periods'",
                        p + 1
                    ))
                })?;
            }
            exp_dirs.extend(found);
        }
        let experiments = exp_dirs.len();
        if experiments == 0 {
            return Err(malformed("the method has no experiments"));
        }
        let first_is_mrm = read_stream(
            &cfb,
            &mut f,
            path,
            &format!("{}/ExperimentHeader", exp_dirs[0]),
        )
        .and_then(|b| parse_experiment_header(&b))
        .is_some_and(|h| {
            [
                SCAN_TYPE_MRM,
                SCAN_TYPE_PRECURSOR_ION,
                SCAN_TYPE_NEUTRAL_LOSS,
                SCAN_TYPE_ENHANCED_MS,
            ]
            .contains(&h.scan_type)
        });
        if period_count > 1 && !first_is_mrm {
            return Err(unsupported(format!(
                "a method of {period_count} periods is not verified for these scan types (precursor ion and neutral loss scans are)"
            )));
        }
        let (layout, mrm, swath, starts) = if experiments == 1 || first_is_mrm {
            let (layout, mrm, starts) = open_mrm(
                &cfb,
                &mut f,
                path,
                method,
                &exp_dirs,
                periods[0].experiments,
            )?;
            (layout, mrm, None, starts)
        } else {
            let (swath, starts) = open_swath(&cfb, &mut f, path, method, experiments)?;
            (Layout::MassRangeEx, Vec::new(), Some(swath), starts)
        };
        let any_scheduled = mrm.iter().any(|e| e.scheduled);
        let any_product_ion = mrm
            .iter()
            .any(|e| e.product_ion.as_ref().is_some_and(|p| p.data_dependent));
        let ion_trap_survey = mrm.iter().any(|e| {
            e.product_ion
                .as_ref()
                .is_some_and(|p| p.scan == GridScan::Survey)
        });
        let any_grid = mrm.iter().any(|e| e.product_ion.is_some());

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
        if sample_methods
            .as_ref()
            .is_some_and(|m| m.len() != sample_count)
        {
            return Err(malformed(format!(
                "SampleTable lists another number of samples than the {sample_count} the file holds"
            )));
        }
        let mut samples = Vec::with_capacity(sample_count);
        let mut instrument: Option<(String, String)> = None;
        for n in 1..=sample_count as u32 {
            let sdir = format!("SampleSubtree/Sample{n}");
            let other_method = sample_methods
                .as_ref()
                .map(|m| m[n as usize - 1])
                .filter(|&m| m != method);
            let idx = read_stream(&cfb, &mut f, path, &format!("{sdir}/Idx"));
            if other_method.is_some() || idx.is_none() {
                // Listed, its scan block skipped: only its index (if any) and name are read.
                let index = idx.as_deref().map(parse_index).unwrap_or_default();
                let name = read_stream(&cfb, &mut f, path, &format!("{sdir}/SampleDABE/DATA"))
                    .map(|b| sample_strings(&b))
                    .and_then(|s| s.into_iter().next())
                    .unwrap_or_default();
                let unreadable = match other_method {
                    Some(m) => format!(
                        "sample {n} follows acquisition method {m}, not {method} (open it as its own run)"
                    ),
                    None => format!(
                        "sample {n} has no scan index (Idx); pwiz cannot open this run either"
                    ),
                };
                samples.push(Sample {
                    number: n,
                    name,
                    data_len: data_end(&index),
                    index,
                    start_time_stamp: String::new(),
                    adc: Vec::new(),
                    dependent_precursors: Vec::new(),
                    dependent_charges: HashMap::new(),
                    scheduled_windows: Vec::new(),
                    scan_base: 0,
                    rows: OnceLock::new(),
                    unreadable: Some(unreadable),
                });
                continue;
            }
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
                let scheduled_child = any_scheduled && child.eq_ignore_ascii_case("SampleDAM");
                // MRM-triggered EPI also holds its precursors.
                let dependent_child = any_product_ion
                    && ["DDERealTimeData", "DDERealTimeDataEx"]
                        .iter()
                        .any(|c| c.eq_ignore_ascii_case(child));
                // SCIEX OS names the sample's .wiff2 (MTBLS14273; also in its TOF files).
                let wiff2_child = any_scheduled && child.eq_ignore_ascii_case("Wiff2SampleInfo");
                let scheduled_child = scheduled_child || dependent_child || wiff2_child;
                if !scheduled_child && !allowed.iter().any(|c| c.eq_ignore_ascii_case(child)) {
                    return Err(unsupported(format!(
                        "sample {n} holds {sdir}/{child}, which is not part of a verified acquisition (e.g. DAD data or scheduled-MRM windows)"
                    )));
                }
            }
            let idx = idx.expect("checked above");
            if index_trailing(idx.len()) != 0 {
                return Err(malformed(format!(
                    "sample {n}: the scan index ends part-way through a record (truncated)"
                )));
            }
            let mut index = parse_index(&idx);
            // The next sample's block follows all of this one's data, a cut last cycle included.
            let data_len = data_end(&index);
            if swath.is_some() {
                // An acquisition stopped mid-cycle leaves a partial last cycle; pwiz lists
                // neither its spectra nor its TIC/BPC points, IDA or SWATH (MTBLS11360
                // Col-0-1_N.wiff: 13768 records, 1059 whole cycles of 13, TIC 13767 points, last
                // spectrum cycle 1059; PXD066161: 87965 records, 870 cycles of 101, 87870
                // spectra).
                index.truncate(index.len() / experiments * experiments);
                if index.is_empty() {
                    return Err(malformed(format!(
                        "sample {n}: no whole cycle of {experiments} experiments in the scan index"
                    )));
                }
            } else if mrm.len() > 1 {
                // One record per experiment and cycle. pwiz drops a trailing partial cycle
                // and keeps the records of experiments with nothing scheduled in a cycle,
                // which have no data and repeat the previous record's time (MTBLS14720
                // e11.wiff: 4195 records, 2078 empty, TIC 4194 points).
                // Of several periods all but the last must be whole, which no shorter run
                // contradicts or confirms.
                let last = periods[period_count - 1];
                let n_exp = last.experiments;
                let in_last = index.len().saturating_sub(last.first_record) / n_exp * n_exp;
                if in_last == 0 {
                    return Err(malformed(format!(
                        "sample {n}: no whole cycle of the last period's {n_exp} experiments in the scan index"
                    )));
                }
                if period_count > 1 && last.first_record + in_last > planned_records {
                    return Err(unsupported(format!(
                        "sample {n}: more scans than the {planned_records} its method's periods plan"
                    )));
                }
                index.truncate(last.first_record + in_last);
                if let Some(i) = index.iter().enumerate().position(|(i, r)| {
                    let e = &mrm[i % mrm.len()];
                    r.byte_len == 0 && !e.scheduled && e.product_ion.is_none()
                }) {
                    return Err(unsupported(format!(
                        "sample {n}: record {} of unscheduled experiment {} has no data, which is not verified",
                        i + 1,
                        i % mrm.len() + 1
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
            let mut charges = HashMap::new();
            let dependent_precursors = if swath.as_ref().is_some_and(|t| t.data_dependent) {
                read_stream(&cfb, &mut f, path, &format!("{sdir}/DDERealTimeData")).ok_or_else(
                    || {
                        unsupported(format!(
                            "sample {n} of a data-dependent method has no DDERealTimeData (no precursors)"
                        ))
                    },
                )?
            } else if any_product_ion {
                // Precursors as for TOF IDA. Charge states (DDERealTimeDataEx) are verified after
                // an EMS and ER survey (PXD001824); after an MRM survey pwiz reports none on
                // PXD009850, whose DDERealTimeDataEx yields none either.
                if let Some(ex) =
                    optional_stream(&cfb, &mut f, path, &format!("{sdir}/DDERealTimeDataEx"))?
                {
                    charges = dependent_charges(&ex).into_iter().collect();
                }
                if !charges.is_empty() && !ion_trap_survey {
                    return Err(unsupported(format!(
                        "sample {n}: EPI precursor charge states (DDERealTimeDataEx) after an MRM survey are not verified"
                    )));
                }
                read_stream(&cfb, &mut f, path, &format!("{sdir}/DDERealTimeData")).ok_or_else(
                    || {
                        unsupported(format!(
                            "sample {n} of a data-dependent EPI method has no DDERealTimeData (no precursors)"
                        ))
                    },
                )?
            } else {
                Vec::new()
            };
            let mut scheduled_windows = Vec::with_capacity(mrm.len());
            for e in &mrm {
                if !e.scheduled {
                    scheduled_windows.push(Vec::new());
                    continue;
                }
                let stored = format!("{sdir}/SampleDAM/sMRMPro_adw{}/sMRMPro_adw_Times", e.number);
                if !e.method_windows.is_empty() {
                    // No fixture has both, so which one pwiz would follow is unknown.
                    if has_entry(&cfb, &stored) {
                        return Err(unsupported(format!(
                            "sample {n} experiment {}: stored scheduled windows in a method that does not announce them (sMRMEX) are not verified",
                            e.number
                        )));
                    }
                    scheduled_windows.push(e.method_windows.clone());
                    continue;
                }
                let w: Vec<(f64, f64)> = read_stream(&cfb, &mut f, path, &stored)
                    .map(|b| parse_windows(&b))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(a, b)| (f64::from(a), f64::from(b)))
                    .collect();
                if w.len() != e.targets.len() {
                    return Err(unsupported(format!(
                        "sample {n} experiment {}: {} stored scheduled windows for {} transitions",
                        e.number,
                        w.len(),
                        e.targets.len()
                    )));
                }
                scheduled_windows.push(w);
            }
            samples.push(Sample {
                number: n,
                name,
                index,
                start_time_stamp,
                adc,
                dependent_precursors,
                dependent_charges: charges,
                scheduled_windows,
                data_len,
                scan_base: 0,
                rows: OnceLock::new(),
                unreadable: None,
            });
        }
        let (component_id, serial_number) = instrument.ok_or_else(|| {
            unsupported(format!(
                "method {method} has no sample with a scan index to read"
            ))
        })?;
        let instrument_model =
            instrument_model_from_component_id(&component_id).ok_or_else(|| {
                unsupported(format!(
                    "instrument Component ID {component_id:?} has no verified instrument model mapping"
                ))
            })?;
        // EPI after an MRM survey is verified on the QTRAP 5500 (PXD009850) and 6500+ (PXD022088),
        // after an EMS and ER survey on the 4000 QTRAP (PXD001824).
        let epi_verified = if ion_trap_survey {
            instrument_model == InstrumentModel::API4000QTrap
        } else {
            matches!(
                instrument_model,
                InstrumentModel::API5500QTrap | InstrumentModel::API6500QTrap
            )
        };
        if any_product_ion && !epi_verified {
            return Err(unsupported(format!(
                "EPI (enhanced product ion) scans on {component_id:?} after this survey are not verified (after MRM on the QTRAP 5500 and 6500/6500+, after EMS and ER on the 4000 QTRAP)"
            )));
        }
        // Q1 and product ion scans: verified on the QTRAP 5500 (MTBLS15115).
        if any_grid && !any_product_ion && instrument_model != InstrumentModel::API5500QTrap {
            return Err(unsupported(format!(
                "Q1, product ion, precursor ion and neutral loss scans on {component_id:?} are not verified (QTRAP 5500 is)"
            )));
        }

        // Negative MRM: verified on the QTRAP 5500 (ZEN22807392, MTBLS15115) and 6500
        // (MTBLS14720); both, and polarity switching between experiments, on the QTRAP 6500
        // (MTBLS14720) and the Triple Quad 7500 (MTBLS14273).
        let negative = mrm.iter().any(|e| e.polarity == Polarity::Negative);
        let switching = mrm.windows(2).any(|w| w[0].polarity != w[1].polarity);
        if negative
            && !matches!(
                instrument_model,
                InstrumentModel::API5500QTrap
                    | InstrumentModel::API6500QTrap
                    | InstrumentModel::TripleQuad7500
            )
        {
            return Err(unsupported(format!(
                "negative-polarity MRM on {component_id:?} is not verified (QTRAP 5500 and 6500 and Triple Quad 7500 are)"
            )));
        }
        if switching
            && !matches!(
                instrument_model,
                InstrumentModel::API6500QTrap | InstrumentModel::TripleQuad7500
            )
        {
            return Err(unsupported(format!(
                "polarity switching on {component_id:?} is not verified (QTRAP 6500 and Triple Quad 7500 are)"
            )));
        }

        // Precursor ion and neutral loss scans: verified as methods of those scans alone
        // (MTBLS143 SGN: 50 precursor ion experiments then one neutral loss), on the QTRAP 5500.
        let pi_nl = mrm
            .iter()
            .filter(|e| {
                e.product_ion.as_ref().is_some_and(|p| {
                    matches!(p.scan, GridScan::PrecursorIon | GridScan::NeutralLoss)
                })
            })
            .count();
        if pi_nl > 0 && pi_nl != mrm.len() {
            return Err(unsupported(
                "precursor ion or neutral loss scans mixed with other scan types are not verified",
            ));
        }

        // Method shapes no oracle verifies: EPI after a scheduled MRM survey, more than one EPI
        // experiment (PXD009850 and PXD022088 hold one, after an unscheduled survey), and more
        // than one MRM experiment unless every one is scheduled (MTBLS14720).
        if any_product_ion && any_scheduled {
            return Err(unsupported(
                "EPI after a scheduled MRM survey is not verified",
            ));
        }
        let epi_count = mrm
            .iter()
            .filter(|e| e.product_ion.as_ref().is_some_and(|p| p.data_dependent))
            .count();
        if epi_count > 1 && !ion_trap_survey {
            return Err(unsupported(format!(
                "{epi_count} EPI experiments after an MRM survey are not verified (one is)"
            )));
        }
        let mrm_only: Vec<&Experiment> = mrm.iter().filter(|e| e.product_ion.is_none()).collect();
        // Unscheduled experiments after scheduled ones: MTBLS14273 (experiments 1 and 2
        // scheduled by the method's windows, 3 not).
        let scheduled_first = mrm_only[..].is_sorted_by_key(|e| !e.scheduled)
            && mrm_only
                .first()
                .is_some_and(|e| !e.method_windows.is_empty());
        if mrm_only.len() > 1 && mrm_only.iter().any(|e| !e.scheduled) && !scheduled_first {
            return Err(unsupported(
                "several MRM experiments, not all scheduled, are not verified",
            ));
        }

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
            pos = s.scan_base + s.data_len;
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
            experiments: mrm,
            periods,
            swath,
            samples,
            instrument_model,
            serial_number,
        })
    }

    /// The MRM values of every record of `sample`: one row per index record, one value per
    /// transition of the record's experiment (record `i` belongs to experiment
    /// `i % experiments`); a record without data holds zeros.
    pub(crate) fn rows<'a>(&self, sample: &'a Sample) -> Result<&'a [Vec<f32>]> {
        let rows = sample
            .rows
            .get_or_init(|| self.read_rows(sample).map_err(|e| e.to_string()));
        rows.as_deref().map_err(|e| malformed(e.clone()))
    }

    fn read_rows(&self, sample: &Sample) -> Result<Vec<Vec<f32>>> {
        let mut f = std::fs::File::open(&self.scan_path)?;
        let mut out = Vec::with_capacity(sample.index.len());
        for (i, r) in sample.index.iter().enumerate() {
            let exp = self.experiments.get(self.place(i).1);
            let n = exp.map_or(0, |e| e.targets.len());
            // An EPI record holds a grid scan, read by `grid`.
            if r.byte_len == 0 || exp.is_some_and(|e| e.product_ion.is_some()) {
                out.push(vec![0.0; n]);
                continue;
            }
            f.seek(SeekFrom::Start(sample.scan_base + u64::from(r.offset)))?;
            let mut buf = vec![0u8; r.byte_len as usize];
            f.read_exact(&mut buf)?;
            let row = expand_zero_runs(&buf, 2 * n)
                .map_err(|e| malformed(format!("sample {} cycle {}: {e}", sample.number, i + 1)))?;
            let values = match (self.layout, row.len()) {
                (Layout::MassRange, len) if len == n => row,
                // A record may hold one value per transition (MTBLS14720 e11.wiff, experiment
                // 2; MTBLS15115 samples 6 and 7, one transition each).
                (Layout::MassRangeEx, len) if len == n => row,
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

    /// The EPI grid scan of index record `record` of `sample`.
    pub(crate) fn grid(&self, sample: &Sample, record: usize) -> Result<GridSpectrum> {
        let r = sample
            .index
            .get(record)
            .ok_or_else(|| malformed(format!("no index record {record}")))?;
        let mut f = std::fs::File::open(&self.scan_path)?;
        f.seek(SeekFrom::Start(sample.scan_base + u64::from(r.offset)))?;
        let mut buf = vec![0u8; r.byte_len as usize];
        f.read_exact(&mut buf)?;
        grid_spectrum(&buf).map_err(|e| {
            malformed(format!(
                "sample {} record {}: {e}",
                sample.number,
                record + 1
            ))
        })
    }

    /// The cycle (from 0, in its period) and the experiment (position in `experiments`) of index
    /// record `record`.
    pub(crate) fn place(&self, record: usize) -> (usize, usize) {
        let Some(p) = self.periods.iter().rfind(|p| p.first_record <= record) else {
            return (0, 0);
        };
        let k = record - p.first_record;
        (k / p.experiments, p.first_experiment + k % p.experiments)
    }

    /// The cycle of index record `record` (from 0), its position among the data-dependent
    /// experiments (from 0; an ER scan is one) and their number; `None` if it is not one.
    fn dependent_slot(&self, record: usize) -> Option<(usize, usize, usize)> {
        let is_dependent =
            |e: &Experiment| e.product_ion.as_ref().is_some_and(|p| p.data_dependent);
        let (cycle, position) = self.place(record);
        is_dependent(self.experiments.get(position)?).then(|| {
            let before = self.experiments[..position]
                .iter()
                .filter(|e| is_dependent(e));
            let all = self.experiments.iter().filter(|e| is_dependent(e));
            (cycle, before.count(), all.count())
        })
    }

    /// The precursor m/z of the EPI scan in index record `record`: `DDERealTimeData` slot
    /// (cycle - 1) x dependent experiments + its position among them (every EPI spectrum of
    /// PXD009850, one EPI experiment, and PXD001824, ER and six EPI).
    pub(crate) fn product_ion_precursor(&self, sample: &Sample, record: usize) -> Result<f64> {
        let (cycle, pos, count) = self
            .dependent_slot(record)
            .ok_or_else(|| malformed(format!("index record {record} is not an EPI scan")))?;
        let slot = cycle * count + pos;
        precursor_slot(&sample.dependent_precursors, slot)
            .map(|(mz, _)| mz)
            .ok_or_else(|| {
                malformed(format!(
                    "sample {}: no precursor in DDERealTimeData slot {slot}",
                    sample.number
                ))
            })
    }

    /// The precursor charge state of the EPI scan in index record `record`, if one was stored.
    pub(crate) fn product_ion_charge(&self, sample: &Sample, record: usize) -> Option<i32> {
        let (cycle, pos, _) = self.dependent_slot(record)?;
        sample
            .dependent_charges
            .get(&(cycle as u32 + 1, pos as u32 + 1))
            .map(|&z| i32::from(z))
    }

    /// pwiz `getSampleNames`.
    pub(crate) fn sample_names(&self) -> Vec<String> {
        self.samples.iter().map(|s| s.name.clone()).collect()
    }
}

/// Where the data of the scans in `index` end, from the start of the sample's data.
fn data_end(index: &[IndexRecord]) -> u64 {
    index
        .iter()
        .map(|r| u64::from(r.offset) + u64::from(r.byte_len))
        .max()
        .unwrap_or(0)
}

/// One period of a method: its cycles of `experiments` records follow the earlier periods' in the
/// scan index.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Period {
    /// Position of its first experiment in the method's list over all periods.
    first_experiment: usize,
    experiments: usize,
    /// Position of its first index record.
    first_record: usize,
}

/// `PeriodStream`: cycles (u32 at 0x34) and experiments (u32 at 0x4A) of a period (MTBLS143 SGP:
/// 10 x 1, 10 x 2 and 20 x 27; cycle time and duration in ms are the f64 before them).
fn parse_period(b: &[u8]) -> Option<(usize, usize)> {
    Some((le_u32(b, 0x34)? as usize, le_u32(b, 0x4A)? as usize))
}

/// The MRM experiments of a method (one record each per cycle), or why it is refused. Each
/// experiment has its own polarity (negative MRM: ZEN22807392, MTBLS15115, MTBLS143; polarity
/// switching between experiments: MTBLS14720 e11.wiff) and may be scheduled.
fn open_mrm(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    method: u32,
    exp_dirs: &[String],
    in_first_period: usize,
) -> Result<(Layout, Vec<Experiment>, Vec<Option<String>>)> {
    let count = exp_dirs.len();
    // The decoder describes the first period's experiments.
    let (mut ranges, starts) = decoder_view(path, method)?;
    if ranges.len() != in_first_period {
        return Err(malformed(format!(
            "the decoder reports {} experiments, the method's first period holds {in_first_period}",
            ranges.len()
        )));
    }
    ranges.resize(count, Vec::new());
    let mut layout = None;
    let mut out = Vec::with_capacity(count);
    let mut scan_types = Vec::with_capacity(count);
    for (j, ranges) in ranges.into_iter().enumerate() {
        let number = j + 1;
        let dir = &exp_dirs[j];
        let header_bytes =
            read_stream(cfb, f, path, &format!("{dir}/ExperimentHeader")).unwrap_or_default();
        let header = parse_experiment_header(&header_bytes)
            .ok_or_else(|| malformed(format!("experiment {number} has no ExperimentHeader")))?;
        scan_types.push(header.scan_type);
        let polarity = match header.polarity {
            0 => Polarity::Positive,
            1 => Polarity::Negative,
            other => {
                return Err(unsupported(format!(
                    "experiment {number} polarity code {other} is not supported"
                )));
            }
        };
        // MRM-triggered EPI (PXD009850): an enhanced product ion experiment after the MRM
        // survey, its precursors in each sample's DDERealTimeData.
        // A method of one Q1 or product ion scan (MTBLS15115) too.
        let epi = header.scan_type == SCAN_TYPE_ENHANCED_PRODUCT_ION && j > 0;
        let single_scan =
            count == 1 && [SCAN_TYPE_Q1, SCAN_TYPE_PRODUCT_ION].contains(&header.scan_type);
        let scan = match header.scan_type {
            SCAN_TYPE_PRECURSOR_ION => GridScan::PrecursorIon,
            SCAN_TYPE_NEUTRAL_LOSS => GridScan::NeutralLoss,
            SCAN_TYPE_ENHANCED_MS | SCAN_TYPE_ENHANCED_RESOLUTION => GridScan::Survey,
            _ => GridScan::Other,
        };
        let pi_nl = matches!(scan, GridScan::PrecursorIon | GridScan::NeutralLoss);
        let survey = scan == GridScan::Survey;
        if count > in_first_period && !pi_nl {
            return Err(unsupported(format!(
                "experiment {number}: scan type {} in a method of several periods is not verified (precursor ion and neutral loss scans are)",
                header.scan_type
            )));
        }
        if epi || single_scan || pi_nl || survey {
            // Polarity as the fixtures verify it: EPI, EMS and ER positive (PXD009850, PXD022088,
            // PXD001824); Q1 and product ion scans negative (MTBLS15115); precursor ion and neutral
            // loss scans both (MTBLS143 SGN and SGP).
            let verified = if epi || survey {
                Polarity::Positive
            } else {
                Polarity::Negative
            };
            if polarity != verified && !pi_nl {
                return Err(unsupported(format!(
                    "experiment {number}: {} scans in {polarity:?} polarity are not verified",
                    if epi || survey {
                        "EPI, EMS and ER"
                    } else {
                        "Q1 and product ion"
                    }
                )));
            }
            let ms_level = if header.scan_type == SCAN_TYPE_Q1 || survey {
                1
            } else {
                2
            };
            let raw = read_stream(cfb, f, path, &format!("{dir}/MassRangeEx/MassRangeEx"))
                .ok_or_else(|| malformed(format!("experiment {number} has no MassRangeEx")))?;
            let bounds = mass_range_bounds(&raw, header.range_count as usize)
                .filter(|b| !b.is_empty())
                .ok_or_else(|| malformed(format!("experiment {number}: unreadable mass ranges")))?;
            let lo = bounds.iter().map(|b| b.0).fold(f32::INFINITY, f32::min);
            let hi = bounds.iter().map(|b| b.1).fold(f32::NEG_INFINITY, f32::max);
            let ces: Vec<Option<f32>> = ranges.iter().map(|r| r.parameter("CE")).collect();
            let ce = ces.first().copied().flatten().filter(|v| v.is_finite());
            if ms_level == 2 && !pi_nl && ce.is_none() {
                return Err(unsupported(format!(
                    "experiment {number}: a product ion scan without a collision energy"
                )));
            }
            // A survey scan stores a CE (PXD001824), which pwiz does not report.
            if ms_level == 1 && !survey && ces.iter().any(Option::is_some) {
                return Err(unsupported(format!(
                    "experiment {number}: a Q1 scan with a collision energy is not verified"
                )));
            }
            if ces.iter().any(|&c| c != ce)
                || ranges
                    .iter()
                    .any(|r| r.parameter("CES").is_some_and(|v| v != 0.0))
            {
                return Err(unsupported(format!(
                    "experiment {number}: scan mass ranges with different collision energies or a spread are not verified"
                )));
            }
            let fixed_precursor = if header.scan_type == SCAN_TYPE_PRODUCT_ION || pi_nl {
                Some(header.fixed_mz.filter(|&v| v > 0.0).ok_or_else(|| {
                    malformed(format!(
                        "experiment {number}: product ion scan without a precursor"
                    ))
                })?)
            } else {
                None
            };
            if !(lo.is_finite() && hi.is_finite() && lo < hi) {
                return Err(malformed(format!("experiment {number}: no scan range")));
            }
            out.push(Experiment {
                number: number as i32,
                polarity,
                targets: Vec::new(),
                scheduled: false,
                method_windows: Vec::new(),
                product_ion: Some(ProductIon {
                    ms_level,
                    scan_window: (f64::from(lo), f64::from(hi)),
                    collision_energy: ce.map(|c| f64::from(c.abs())),
                    fixed_precursor,
                    data_dependent: epi || header.scan_type == SCAN_TYPE_ENHANCED_RESOLUTION,
                    // A Q1 scan and a neutral loss scan report no isolation window.
                    isolation_offset: match (scan, ms_level) {
                        // The product passes Q3; only setting 1 is verified there (MTBLS143).
                        (GridScan::PrecursorIon, _) => {
                            if le_u16(&header_bytes, Q3_RESOLUTION) != Some(1) {
                                return Err(unsupported(format!(
                                    "experiment {number}: a precursor ion scan at this Q3 resolution setting is not verified"
                                )));
                            }
                            0.5
                        }
                        (GridScan::Other, 2) => {
                            isolation_offset(&header_bytes, number)?
                        }
                        _ => 0.0,
                    },
                    scan,
                }),
            });
            // A grid-scan method has no MRM layout; its ranges are in MassRangeEx.
            layout.get_or_insert(Layout::MassRangeEx);
            continue;
        }
        if header.scan_type != SCAN_TYPE_MRM {
            return Err(unsupported(format!(
                "experiment {number} scan type {} is not supported (verified: MRM experiments, EPI after an MRM survey, single Q1 and product ion scans, precursor ion and neutral loss scans, EMS and ER surveys of EPI; Q3 and SIM scans are not)",
                header.scan_type
            )));
        }
        // Scheduled MRM: sMRM flag (u32 at 0x24) 1 with a detection window in seconds at 0x28
        // (MTBLS6084 SL_ST_Blank2.wiff: 120 s). Any other set flag is refused, as is DynaMRM.
        let smrm = optional_stream(cfb, f, path, &format!("{dir}/sMRM"))?;
        let window_s = smrm.as_deref().and_then(parse_smrm_window_s);
        if window_s.is_none()
            && let Some(b) = &smrm
            && le_u32(b, 0x24) != Some(0)
        {
            return Err(unsupported(format!(
                "experiment {number}: scheduled MRM (sMRM) with this flag or without a detection window is not verified"
            )));
        }
        if let Some(b) = optional_stream(cfb, f, path, &format!("{dir}/DynaMRM"))?
            && le_u32(&b, 0x20) != Some(0)
        {
            return Err(unsupported(format!(
                "experiment {number}: scheduled MRM (DynaMRM) acquisitions are not supported"
            )));
        }
        let expected = header.range_count as usize;
        let this_layout = if has_entry(cfb, &format!("{dir}/MassRangeEx/MassRangeEx")) {
            Layout::MassRangeEx
        } else if has_entry(cfb, &format!("{dir}/MassRange/MassRange")) {
            Layout::MassRange
        } else {
            return Err(malformed(format!(
                "experiment {number} has no MassRange stream"
            )));
        };
        match layout {
            None => layout = Some(this_layout),
            Some(l) if l != this_layout => {
                return Err(unsupported(
                    "MRM experiments in different MassRange layouts are not verified",
                ));
            }
            Some(_) => {}
        }
        if count > 1 && this_layout != Layout::MassRangeEx {
            return Err(unsupported(
                "several MRM experiments in the MassRange layout are not verified",
            ));
        }
        if ranges.len() != expected || expected == 0 {
            return Err(malformed(format!(
                "experiment {number}: {} of {expected} transitions parsed",
                ranges.len()
            )));
        }
        if window_s.is_some() && this_layout != Layout::MassRangeEx {
            return Err(unsupported(
                "scheduled MRM in the MassRange layout is not verified",
            ));
        }
        // Scheduled MRM Pro: each transition's own detection window (s), an f64 at offset 2 of
        // its 30-byte `MassRangeExEx` record (MTBLS14720 e11.wiff: 60 to 1200 s, pwiz
        // "start=0.6 end=1.6" for 1.1 and 60 s); 0 there (MTBLS6084) means the experiment's.
        let own_windows = match optional_stream(
            cfb,
            f,
            path,
            &format!("{dir}/MassRangeExEx/MassRangeExEx"),
        )? {
            Some(b) if window_s.is_some() => {
                transition_windows(&b, ranges.len()).ok_or_else(|| {
                    unsupported(format!(
                        "experiment {number}: the transitions' own detection windows (MassRangeExEx) are not in the verified layout"
                    ))
                })?
            }
            _ => Vec::new(),
        };
        // `sMRMEX` u32 at 0x24: 1 where the samples store their windows and pwiz reports each
        // transition's own (MTBLS6084, MTBLS14720); 0 (ZEN7845394, MTBLS14273) or no stream
        // (PXD005017) where neither holds. There pwiz reports the experiment's window even for
        // a transition with its own, though the own window decides the chromatogram's extent.
        let stored_windows = match optional_stream(cfb, f, path, &format!("{dir}/sMRMEX"))? {
            Some(b) if window_s.is_some() => match le_u32(&b, 0x24) {
                Some(1) => true,
                Some(0) => false,
                other => {
                    return Err(unsupported(format!(
                        "experiment {number}: scheduled MRM (sMRMEX) with flag {other:?} is not verified"
                    )));
                }
            },
            _ => false,
        };
        let mut method_windows = Vec::new();
        let targets = ranges
            .iter()
            .enumerate()
            .map(|(k, r)| match window_s {
                Some(w) => {
                    let w = f64::from(w);
                    let own = own_windows.get(k).copied().filter(|v| *v > 0.0);
                    let own = own.unwrap_or(w);
                    if !stored_windows {
                        let rt = decimal(r.expected_rt_min) * 60_000.0;
                        method_windows.push((rt - own * 500.0, rt + own * 500.0));
                    }
                    scheduled_target(r, if stored_windows { own } else { w })
                }
                None => target(this_layout, r),
            })
            .collect::<Result<Vec<_>>>()?;
        if j > 0 && out.iter().any(|e| e.product_ion.is_some()) {
            return Err(unsupported(
                "MRM experiments after an EPI experiment are not verified",
            ));
        }
        out.push(Experiment {
            number: number as i32,
            polarity,
            targets,
            scheduled: window_s.is_some(),
            method_windows,
            product_ion: None,
        });
    }
    // Ion-trap surveys are verified in one method shape (PXD001824): EMS, ER, then EPI scans.
    if [SCAN_TYPE_ENHANCED_MS, SCAN_TYPE_ENHANCED_RESOLUTION]
        .iter()
        .any(|t| scan_types.contains(t))
    {
        let shape = scan_types.first() == Some(&SCAN_TYPE_ENHANCED_MS)
            && scan_types.get(1) == Some(&SCAN_TYPE_ENHANCED_RESOLUTION)
            && scan_types.len() > 2
            && scan_types[2..]
                .iter()
                .all(|&t| t == SCAN_TYPE_ENHANCED_PRODUCT_ION);
        if !shape {
            return Err(unsupported(format!(
                "a method of scan types {scan_types:?} is not verified (with ion-trap survey scans only EMS, ER, then EPI is)"
            )));
        }
    }
    let layout = layout.ok_or_else(|| malformed("the method has no experiments"))?;
    Ok((layout, out, starts))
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
        // The same "Q1 / Q3" name for an unnamed transition (MTBLS15115 sample 7: "150.0 /
        // 105.0").
        Layout::MassRangeEx => {
            let name = if r.name.is_empty() {
                format!("{q1:.1} / {q3:.1}")
            } else {
                r.name.clone()
            };
            (v4, 0.0, 0.0, name)
        }
    };
    Ok(Target {
        q1,
        q3,
        dwell_time,
        // Negative-mode methods store the CE negative; pwiz reports its magnitude
        // (ZEN22807392: -50 -> ce=50).
        collision_energy: f64::from(ce.abs()),
        start_time,
        end_time,
        compound_id,
    })
}

/// The pwiz `Target` of a scheduled transition: start and end = the expected retention time
/// -+ half the detection window (minutes), dwell time -1 (MTBLS6084 SL_ST_Blank2.wiff: expected
/// 7.7, window 120 s -> "start=6.7 end=8.7", MS_dwell_time -0.001).
fn scheduled_target(r: &MassRange, window_s: f64) -> Result<Target> {
    let ce = r.parameter("CE").ok_or_else(|| {
        unsupported(format!(
            "transition {}/{} has no CE parameter",
            r.first_mz, r.second_mz
        ))
    })?;
    let rt = decimal(r.expected_rt_min);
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
    let half = window_s / 120.0;
    Ok(Target {
        q1: decimal(r.first_mz),
        q3: decimal(r.second_mz),
        dwell_time: -1.0,
        // Negative-mode methods store the CE negative; pwiz reports its magnitude
        // (ZEN22807392: -50 -> ce=50).
        collision_energy: f64::from(ce.abs()),
        start_time: rt - half,
        end_time: rt + half,
        compound_id: r.name.clone(),
    })
}

/// Each transition's own detection window (s) in `MassRangeExEx`, 0 where the experiment's
/// applies; `None` if the stream is not one 30-byte record per transition or holds a value that
/// is no window, so that the experiment's window is never used in place of one not understood.
fn transition_windows(b: &[u8], transitions: usize) -> Option<Vec<f64>> {
    if b.len() != 32 + 30 * transitions {
        return None;
    }
    (0..transitions)
        .map(|k| le_f64(b, 32 + 30 * k + 2).filter(|v| v.is_finite() && *v >= 0.0))
        .collect()
}

/// A stream a file may lack: `None` only when it does. One that is there but cannot be read is
/// an error, not an absent setting.
fn optional_stream(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    name: &str,
) -> Result<Option<Vec<u8>>> {
    match read_stream(cfb, f, path, name) {
        None if has_entry(cfb, name) => Err(malformed(format!("{name} cannot be read"))),
        b => Ok(b),
    }
}

/// The decoder's transitions of experiment 1 and each sample's start (`SciexDataset` keeps
/// them private; its `vendor_metadata` reports them).
#[allow(clippy::type_complexity)]
fn decoder_view(path: &Path, method: u32) -> Result<(Vec<Vec<MassRange>>, Vec<Option<String>>)> {
    let ds = SciexDataset::open_method(path, method).map_err(decoder_err)?;
    let meta = ds.vendor_metadata().map_err(decoder_err)?;
    let ranges = meta["experiments"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .map(|(j, e)| {
            e["mass_ranges"]
                .as_array()
                .and_then(|a| a.iter().map(mass_range).collect::<Option<Vec<_>>>())
                .ok_or_else(|| {
                    malformed(format!(
                        "the decoder reports no readable transitions for experiment {}",
                        j + 1
                    ))
                })
        })
        .collect::<Result<Vec<_>>>()?;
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
    fn decimal_is_the_vendor_rounding() {
        for (stored, reported) in [
            (580.31, 580.31),
            (487.257, 487.257),
            (751.301_45, 751.3015),
            (430.240_84, 430.2409),
            (1_002.485_05, 1002.4851),
            (130.1, 130.10001),
            (159.076_42, 159.07642),
            (20.241_344, 20.24135),
            (12.794_949, 12.794949),
            (0.0, 0.0),
            (-430.240_84, -430.2409),
        ] {
            assert_eq!(decimal(stored), reported, "{stored}");
        }
        assert!(decimal(f32::NAN).is_nan());
        assert_eq!(decimal(f32::INFINITY), f64::INFINITY);
        assert_eq!(decimal(1e-30), f64::from(1e-30f32));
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
        assert_eq!(
            instrument_model_from_component_id("TripleTOF 5600"),
            Some(InstrumentModel::API5600TripleTOF)
        );
        assert_eq!(instrument_model_from_component_id("QTRAP 9999"), None);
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
        let t = target(Layout::MassRangeEx, &r).unwrap();
        assert_eq!(t.compound_id, "643.9 / 561.4");
        assert_eq!(t.dwell_time, 100.0);
    }

    #[test]
    fn isolation_offset_follows_q1_resolution() {
        let mut b = vec![0u8; 0x40];
        assert_eq!(isolation_offset(&b, 1).unwrap(), 1.0);
        b[Q1_RESOLUTION] = 1;
        assert_eq!(isolation_offset(&b, 1).unwrap(), 0.5);
        b[Q1_RESOLUTION] = 2;
        assert!(isolation_offset(&b, 1).is_err());
        assert!(isolation_offset(&b[..Q1_RESOLUTION], 1).is_err());
    }

    #[test]
    fn transition_window_table() {
        let mut b = vec![0u8; 32 + 30 * 2];
        b[34..42].copy_from_slice(&60f64.to_le_bytes());
        assert_eq!(transition_windows(&b, 2), Some(vec![60.0, 0.0]));
        assert_eq!(transition_windows(&b, 3), None);
        assert_eq!(transition_windows(&b[..b.len() - 1], 2), None);
        b[34..42].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(transition_windows(&b, 2), None);
        b[34..42].copy_from_slice(&(-1f64).to_le_bytes());
        assert_eq!(transition_windows(&b, 2), None);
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
        // Analyst TF (TripleTOF 5600, 5600+, 6600) and SCIEX OS (ZenoTOF 7600) are verified.
        assert!(empty_records_bpc_zero("Analyst TF 1.8.1").unwrap());
        assert!(!empty_records_bpc_zero("SCIEX OS 3.4.5").unwrap());
        // Anything else fails closed.
        assert!(empty_records_bpc_zero("Analyst 1.7.2").is_err());
        assert!(empty_records_bpc_zero("").is_err());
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
