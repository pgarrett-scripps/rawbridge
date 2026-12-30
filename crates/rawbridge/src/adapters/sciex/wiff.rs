// Consumer-side reconstruction of the pwiz `WiffFile` vendor-API answers on top of the open
// `rawbridge-sciex` decoder (a fork of OpenReadout `openreadout-sciex`, MIT OR Apache-2.0). The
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
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::{optional, warn};
use rawbridge_sciex::SciexDataset;
use rawbridge_sciex::layout::{
    IndexRecord, MassRange, SAMPLE_BLOCK_HEADER, SAMPLE_BLOCK_MAGIC, SCAN_FILE_HEADER,
    SCAN_TYPE_ENHANCED_MS, SCAN_TYPE_ENHANCED_PRODUCT_ION, SCAN_TYPE_ENHANCED_RESOLUTION,
    SCAN_TYPE_MRM, SCAN_TYPE_Q1, SCAN_TYPE_TOF_MS, SCAN_TYPE_TOF_PRODUCT, STREAM_PREAMBLE,
    decode_grid_scan, dependent_charges, expand_zero_runs, index_trailing, method_dir,
    parse_device_channels, parse_device_data, parse_experiment_header, parse_index,
    parse_smrm_window_s, parse_windows, precursor_slot, sample_strings,
    scans_without_charge_record, utf16_runs,
};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const FORMAT: &str = "sciex-wiff";
const MAX_STREAM: u64 = 1 << 30;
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
    /// Whether the method announces windows stored with each sample (`sMRMEX`).
    pub stored_windows: bool,
    /// Scheduled MRM: each transition's window (start ms, end ms) from the method, used where the
    /// samples store none; empty when nothing is scheduled.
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
    /// Isolation window offset of the precursor, or of a precursor ion scan's product, if known.
    pub isolation_offset: Option<f64>,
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
/// resolution setting: 1.0 at 0, 0.5 at 1, 0.25 at 2, 2.0 at 3. For any other pwiz writes -0.5; here the
/// width is left out with a warning.
fn isolation_offset(experiment_header: &[u8], quadrupole: usize, experiment: usize) -> Option<f64> {
    match le_u16(experiment_header, quadrupole) {
        Some(0) => Some(1.0),
        Some(1) => Some(0.5),
        Some(2) => Some(0.25),
        Some(3) => Some(2.0),
        other => {
            warn(&format!(
                "[Reader_ABI] experiment {experiment}: quadrupole resolution setting {} is unknown, so the isolation width is left out",
                other.map_or("(none)".into(), |v| v.to_string())
            ));
            None
        }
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
    /// The unit the file states, as text (`psi`, `nL/min`).
    pub unit: Option<String>,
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
    /// Per experiment, whether `scheduled_windows` holds the method's windows.
    pub windows_from_method: Vec<bool>,
    /// Scans with data of a cut last cycle, which are not in `index`.
    pub cut_cycle_scans: usize,
    /// Length of its data in the `.wiff.scan`.
    data_len: u64,
    scan_base: u64,
    rows: OnceLock<std::result::Result<Vec<Vec<f32>>, String>>,
    /// The mass spectrometer its log names.
    pub instrument: Instrument,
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
    /// The precursor m/z the method fixes for every scan of a product-ion experiment that is
    /// neither SWATH nor data-dependent (`ExperimentHeader` f64 at 0x2A).
    pub fixed_precursor: Option<f64>,
    /// Isolation window offset of a data-dependent or fixed precursor, if there is one and it is
    /// known.
    pub isolation_offset: Option<f64>,
    /// The method collision energy of a product-ion experiment; `None` when the method's is 0
    /// (rolling collision energy, not stored per scan).
    pub collision_energy: Option<f64>,
}

/// A TOF method read through the open decoder: one TOF MS experiment then TOF product-ion
/// experiments: SWATH windows (`SWATHMethod`), data-dependent (IDA) scans whose precursors are in
/// each sample's `DDERealTimeData`, or scans of one precursor each that the method fixes.
#[derive(Debug)]
pub(crate) struct Swath {
    pub experiments: Vec<SwathExperiment>,
    /// Data-dependent (IDA): the product-ion experiments' precursors come from
    /// `DDERealTimeData`.
    pub data_dependent: bool,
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
    /// Whether pwiz takes the base peaks of the experiment of index record `record` from the
    /// spectra and not from the index: its first record stores an intensity without a position.
    /// A record without data then has a BPC of 0 (else the stored intensity, which can be 1), and
    /// a record with data and no stored position gets the m/z of its first point (else that of
    /// TDC bin 0). Every such record of twelve TOF files; docs/differences/reader-sciex.md.
    pub(crate) fn base_peak_from_data(&self, sample: &Sample, record: usize) -> bool {
        sample
            .index
            .get(record % self.experiments.len())
            .is_some_and(|first| first.base_peak_x <= 0.0 && first.base_peak_intensity > 0.0)
    }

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

/// The open-decoder view of a SWATH file, or why it is refused.
fn open_swath(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    method: u32,
    experiments: usize,
) -> Result<(Swath, Vec<Option<String>>)> {
    let mdir = method_dir(cfb, method);
    let ds = SciexDataset::open_method(path, method).map_err(decoder_err)?;
    let meta = ds.vendor_metadata().map_err(decoder_err)?;
    let exps = meta["experiments"].as_array().cloned().unwrap_or_default();
    if exps.len() != experiments {
        return Err(malformed(format!(
            "the decoder reports {} experiments, the method holds {experiments}",
            exps.len()
        )));
    }
    // Analyst QS methods have no table (PXD001561, QSTAR Elite).
    let table = read_stream(cfb, f, path, &format!("{mdir}/SWATHMethod")).unwrap_or_default();
    // Data-dependent (IDA): a `DDE` method storage and a SWATHMethod table with no windows:
    // 38 bytes ending before the count (TripleTOF 5600+ and 6600, Analyst TF) or 40 with count
    // 0 at 0x26 (ZenoTOF 7600, SCIEX OS 3.4).
    let no_windows = table.len() <= 0x28 && table.get(0x26..0x28).is_none_or(|c| c == [0, 0]);
    let data_dependent = has_entry(cfb, &format!("{mdir}/DDE")) && no_windows;
    // Neither: each product-ion experiment has its own precursor in its header (PXD002537,
    // TripleTOF 6600, Analyst TF 1.7: 50 precursors).
    let fixed_precursors = !data_dependent && no_windows;
    let windows = if data_dependent || fixed_precursors {
        Vec::new()
    } else {
        parse_swath_windows(&table)?
    };
    if !data_dependent && !fixed_precursors && windows.len() + 1 != experiments {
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
        // pwiz reports the first mass range's collision energy whatever the others hold, and none
        // where it is 0 or absent (MTBLS851 edited and converted). It reports no
        // collision energy spread: IDA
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
        let stored_ce = param("CE").filter(|v| v.is_finite() && *v != 0.0);
        let (isolation, collision_energy) = if i == 0 {
            (None, None)
        } else if data_dependent {
            // The method CE as an absolute value (pwiz reports 30 for the negative 6600's -30);
            // a method CE of 0 is a rolling collision energy, of which pwiz reports none
            // (ZenoTOF 7600, PXD070374).
            (None, stored_ce.map(|ce| shortest(ce.abs() as f32)))
        } else if fixed_precursors {
            // The f32 widened (PXD002537 experiment 3: 22.39999961853).
            (None, stored_ce.map(|ce| f64::from(ce.abs() as f32)))
        } else {
            // The window's collision energy as an absolute value: fixed, or the per-window value
            // that rolling collision energy stores (PXD066161: 22.079 on window 1, as pwiz); the
            // SWATH table's spread is not reported.
            let (lo, hi, _ces) = windows[i - 1];
            // As the f32 widened, not its shortest decimal (W6 window 1: 22.07931137085).
            (
                Some((lo, hi)),
                stored_ce.map(|ce| f64::from(ce.abs() as f32)),
            )
        };
        let (offset, fixed_precursor) = if i > 0 && (data_dependent || fixed_precursors) {
            let header = read_stream(
                cfb,
                f,
                path,
                &format!("{mdir}/Period0/Experiment{i}/ExperimentHeader"),
            )
            .ok_or_else(|| malformed(format!("experiment {} has no ExperimentHeader", i + 1)))?;
            let fixed = if fixed_precursors {
                let mz = parse_experiment_header(&header)
                    .and_then(|h| h.fixed_mz)
                    .filter(|&mz| mz > 0.0);
                Some(mz.ok_or_else(|| {
                    unsupported(format!(
                        "experiment {}: neither SWATH windows nor data-dependent, and its header holds no precursor m/z",
                        i + 1
                    ))
                })?)
            } else {
                None
            };
            (isolation_offset(&header, Q1_RESOLUTION, i + 1), fixed)
        } else {
            (None, None)
        };
        out.push(SwathExperiment {
            fixed_precursor,
            isolation_offset: offset,
            number: i as i32 + 1,
            ms_level: if i == 0 { 1 } else { 2 },
            polarity,
            scan_window,
            isolation,
            collision_energy,
        });
    }
    let starts = sample_starts(&meta);
    Ok((
        Swath {
            experiments: out,
            data_dependent,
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
/// 0x16). Each sample's method, `None` for one whose record does not name a method; no table at all
/// if its method count is not `methods` (MTBLS15115, MTBLS143). pwiz fails only such a sample's run
/// (MTBLS15115 edited).
fn parse_sample_table(b: &[u8], methods: usize) -> Option<Vec<Option<u32>>> {
    let (nm, ns) = (usize::from(le_u16(b, 0x28)?), usize::from(le_u16(b, 0x2A)?));
    if nm != methods {
        return None;
    }
    Some(
        (0..ns)
            .map(|i| {
                let at = 0x30 + 30 * i;
                let (number, method) = (le_u16(b, at)?, le_u16(b, at + 0x16)?);
                (usize::from(number) == i + 1 && (1..=nm).contains(&usize::from(method)))
                    .then_some(u32::from(method))
            })
            .collect(),
    )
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

/// Where a run's scans are read from.
#[derive(Debug)]
pub(crate) enum ScanData {
    /// The `.wiff.scan` beside the `.wiff`.
    File(PathBuf),
    /// The sample's `Scan` stream in the `.wiff` itself, which has no `.wiff.scan` then
    /// (MTBLS664, QTRAP 5500); offsets count from the start of the stream.
    Stream {
        path: PathBuf,
        cfb: Box<Cfb>,
        name: String,
    },
}

/// [`ScanData`] opened for reading.
struct ScanReader<'a> {
    file: std::fs::File,
    len: u64,
    /// The compound file, its path and the stream's sectors.
    stream: Option<(&'a Cfb, &'a Path, Vec<u32>)>,
    /// A stream too short to have sectors of its own, whole.
    short: Option<Vec<u8>>,
}

impl ScanData {
    fn open(&self) -> Result<ScanReader<'_>> {
        match self {
            ScanData::File(path) => {
                let file = std::fs::File::open(path)?;
                let len = file.metadata()?.len();
                Ok(ScanReader {
                    file,
                    len,
                    stream: None,
                    short: None,
                })
            }
            ScanData::Stream { path, cfb, name } => {
                let mut file = std::fs::File::open(path)?;
                let e = cfb
                    .stream(name)
                    .ok_or_else(|| malformed(format!("no {name} stream")))?;
                let sectors = cfb.sectors(e).map_err(decoder_err)?;
                let short = match sectors {
                    Some(_) => None,
                    None => Some(
                        cfb.read(&mut file, path, e, MAX_STREAM)
                            .map_err(decoder_err)?,
                    ),
                };
                Ok(ScanReader {
                    file,
                    len: e.size,
                    stream: sectors.map(|s| (&**cfb, path.as_path(), s)),
                    short,
                })
            }
        }
    }

    fn display(&self) -> String {
        match self {
            ScanData::File(path) => path.display().to_string(),
            ScanData::Stream { path, name, .. } => format!("{name} in {}", path.display()),
        }
    }
}

impl ScanReader<'_> {
    fn read(&mut self, start: u64, len: u32) -> Result<Vec<u8>> {
        let end = start.saturating_add(u64::from(len));
        if end > self.len {
            return Err(malformed(format!(
                "scan data of {len} bytes at {start} run past the end ({} bytes; truncated)",
                self.len
            )));
        }
        if let Some(all) = &self.short {
            return Ok(all
                .get(start as usize..end as usize)
                .unwrap_or_default()
                .to_vec());
        }
        if let Some((cfb, path, sectors)) = &self.stream {
            return cfb
                .read_range(
                    &mut self.file,
                    path,
                    sectors,
                    self.len,
                    start,
                    u64::from(len),
                )
                .map_err(decoder_err);
        }
        self.file.seek(SeekFrom::Start(start))?;
        let mut buf = vec![0u8; len as usize];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }
}

/// An open `.wiff` with its scans.
#[derive(Debug)]
pub(crate) struct WiffFile {
    pub scan_data: ScanData,
    pub layout: Layout,
    /// The MRM experiments, one record each per cycle; empty in a TOF file.
    pub experiments: Vec<Experiment>,
    /// The method's periods; pwiz numbers the experiments through them and calls every one
    /// period 1 (MTBLS143 SGP).
    periods: Vec<Period>,
    /// The SWATH method, when the file is one.
    pub swath: Option<Swath>,
    /// The run's sample.
    pub sample: Sample,
    pub sample_count: usize,
    /// The sample's acquisition method, counted from 1.
    method: u32,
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
/// one rounding: 430.2408447 gives .240845, .24085, then 430.2409.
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

/// The name fragments that decide a model, in the order they are looked for; a name is compared in
/// upper case without spaces. Found by writing 96 names into the log of MTBLS14720 e11.wiff and
/// converting each copy with pwiz 3.0.26121 (docs/differences/reader-sciex.md, "Instruments"): the
/// first fragment a name holds wins, so "QTRAP 4000" is an API 4000 and "Triple Quad 3500" an API
/// 350, as pwiz writes them.
const MODEL_FRAGMENTS: &[(&str, InstrumentModel)] = {
    use InstrumentModel::*;
    &[
        ("2000QTRAP", API2000QTrap),
        // pwiz writes "2000 QTRAP" for a 2500 too.
        ("2500QTRAP", API2000QTrap),
        ("3200QTRAP", API3200QTrap),
        ("3500QTRAP", API3500QTrap),
        ("4000QTRAP", API4000QTrap),
        ("2000", API2000),
        ("3000", API3000),
        ("3200", API3200),
        ("4000", API4000),
        ("5000", API5000),
        ("QTRAP4500", API4500QTrap),
        ("4500", API4500),
        ("QTRAP5500", API5500QTrap),
        ("5500", API5500),
        ("QTRAP6500", API6500QTrap),
        ("6500", API6500),
        ("TRIPLEQUAD7500", TripleQuad7500),
        ("QTRAP", GenericQTrap),
        ("TRIPLETOF4600", API4600TripleTOF),
        ("TRIPLETOF5600", API5600TripleTOF),
        ("TRIPLETOF6600", API6600TripleTOF),
        ("NLXTOF", NlxTof),
        ("ZENOTOF7600", ZenoTOF7600),
        ("X500QTOF", X500QTOF),
        ("QSTARPULSAR", QStarPulsarI),
        ("QSTARXL", QStarXL),
        ("QSTARELITE", QStarElite),
        ("QSTAR", QStar),
        ("100LC", API100LC),
        ("100", API100),
        ("150MCA", API150MCA),
        ("150EX", API150EX),
        ("165", API165),
        ("300", API300),
        ("350", API350),
        ("365", API365),
    ]
};

/// The model of the instrument a sample log names, or `None` for one pwiz does not know either.
fn instrument_model(name: &str) -> Option<InstrumentModel> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    MODEL_FRAGMENTS
        .iter()
        .find(|(fragment, _)| name.contains(fragment))
        .map(|&(_, model)| model)
}

/// The mass spectrometer a sample log names.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Instrument {
    /// The text after "Mass Spectrometer:", up to the next comma or colon; `None` when no line
    /// has it. pwiz takes the model from there, not from the Component ID beside it.
    pub name: Option<String>,
    /// `None` when the log holds none; pwiz writes "N/A".
    pub serial_number: Option<String>,
}

impl Instrument {
    pub(crate) fn model(&self) -> Option<InstrumentModel> {
        instrument_model(self.name.as_deref()?)
    }
}

fn log_instrument(log: &[String]) -> Instrument {
    let after = |line: &str, key: &str| -> Option<String> {
        let at = line.to_ascii_lowercase().find(key)? + key.len();
        let rest = line.get(at..)?;
        let end = rest.find([',', ':']).unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    };
    let spectrometer = "mass spectrometer:";
    let serial = "serial number:";
    let own_line = |l: &&String| l.to_ascii_lowercase().contains(spectrometer);
    // LC devices have serial numbers too: the spectrometer's line first, then the line with the
    // first Component ID.
    let serial_number = log
        .iter()
        .filter(own_line)
        .find_map(|l| after(l, serial))
        .or_else(|| {
            log.iter()
                .find(|l| l.to_ascii_lowercase().contains("component id:"))
                .and_then(|l| after(l, serial))
        });
    Instrument {
        name: log.iter().find_map(|l| after(l, spectrometer)),
        serial_number,
    }
}

/// Child storages and streams of `SampleSubtree/SampleN` the reader knows: read, or without data of
/// their own. A sample with another one is read without it and a warning names it (diode array data,
/// for example, which pwiz writes as a "TWC" chromatogram).
const SAMPLE_CHILDREN: &[&str] = &[
    "DDERealTimeData",
    "DDERealTimeDataEx",
    "Devices",
    "Idx",
    "Itc",
    "Log",
    "PeakDataHeader",
    "PeakFinder",
    "RealTimeSettings",
    "Rsrc",
    "SampleDABE",
    "Scan",
    "SampleDAM",
    "SampleDAMEx",
    "TDCInfo",
    "TDCStatistics",
    "TOFCalibrationData",
    "Wiff2SampleInfo",
];

impl WiffFile {
    /// Instrument, software, start time and acquisition type of a sample of the file at `path`.
    pub(crate) fn run_info(&self, path: &Path, sample: usize) -> rawbridge_core::RunInfo {
        use rawbridge_core::AcquisitionType::{Dda, Dia};
        // The decoder has what msconvert does not write, such as the version of Analyst.
        let mut info = SciexDataset::open_method(path, self.method)
            .map(|ds| ds.sample_info(sample))
            .unwrap_or_else(|e| {
                warn(&format!(
                    "[Reader_ABI] the start time and the software are missing from the run information: {e}"
                ));
                rawbridge_core::RunInfo::default()
            });
        let instrument = &self.sample.instrument;
        info.instrument_model.clone_from(&instrument.name);
        info.serial_number.clone_from(&instrument.serial_number);
        if let Some(tof) = &self.swath {
            let ms2 = || tof.experiments.iter().filter(|e| e.ms_level == 2);
            if tof.data_dependent {
                info.acquisition = Dda;
            } else if ms2().next().is_some() && ms2().all(|e| e.isolation.is_some()) {
                info.acquisition = Dia;
            }
        }
        info
    }

    /// The file described by the acquisition method of run `run` (0-based sample position).
    /// A file may hold several methods, each sample naming its own in `SampleTable`
    /// (MTBLS15115: 7 samples over 7 single-experiment methods).
    pub(crate) fn open_run(path: &Path, run: usize) -> Result<WiffFile> {
        let (cfb, mut f) = open_compound(path)?;
        let scan_stream = format!("SampleSubtree/Sample{}/Scan", run + 1);
        let scan_path = find_scan_file(path);
        if scan_path.is_none() && cfb.stream(&scan_stream).is_none() {
            return Err(unsupported(format!(
                "{} has no .wiff.scan companion beside it, and sample {} holds no scans itself",
                path.display(),
                run + 1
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
            .map_or(Some(1), |m| m.get(run).copied().flatten())
            .ok_or_else(|| {
                malformed(format!(
                    "SampleTable names no acquisition method for sample {}",
                    run + 1
                ))
            })?;
        let mdir = method_dir(&cfb, method);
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
        // Samples: the run's own is read, of the others only the names. A sample that cannot be read
        // fails its own run only, as in pwiz.
        let names = sample_names(&cfb, &mut f, path)?;
        let number = u32::try_from(run + 1).unwrap_or(u32::MAX);
        if run >= names.len() {
            return Err(malformed(format!(
                "no sample {} ({} samples)",
                run + 1,
                names.len()
            )));
        }
        let method_view = MethodView {
            experiments: &mrm,
            swath: swath.as_ref(),
            swath_experiments: experiments,
            periods: &periods,
            planned_records,
        };
        let mut sample = open_sample(&cfb, &mut f, path, number, &method_view, &starts)?;
        sample.name.clone_from(&names[run]);
        if sample.name.is_empty() {
            warn(&format!("[Reader_ABI] sample {number} has no name"));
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

        let any_scheduled = mrm.iter().any(|e| e.scheduled);
        let any_product_ion = mrm
            .iter()
            .any(|e| e.product_ion.as_ref().is_some_and(|p| p.data_dependent));
        let ion_trap_survey = mrm.iter().any(|e| {
            e.product_ion
                .as_ref()
                .is_some_and(|p| p.scan == GridScan::Survey)
        });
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
                .is_some_and(|e| e.scheduled && !e.stored_windows);
        if mrm_only.len() > 1 && mrm_only.iter().any(|e| !e.scheduled) && !scheduled_first {
            return Err(unsupported(
                "several MRM experiments, not all scheduled, are not verified",
            ));
        }

        let Some(scan_path) = scan_path else {
            // The stream's preamble, then the scans the index points to.
            let scan_data = ScanData::Stream {
                path: path.to_path_buf(),
                cfb: Box::new(cfb),
                name: scan_stream,
            };
            let len = scan_data.open()?.len;
            sample.scan_base = STREAM_PREAMBLE as u64;
            let data_end = sample.scan_base.saturating_add(sample.data_len);
            if data_end > len {
                return Err(malformed(format!(
                    "the scan index points to data of sample {number} past the end of {} ({len} bytes; truncated)",
                    scan_data.display()
                )));
            }
            return Ok(WiffFile {
                scan_data,
                layout,
                experiments: mrm,
                periods,
                swath,
                sample,
                sample_count: names.len(),
                method,
            });
        };

        // `.wiff.scan`: one block per sample, a 24-byte header (u32 0x11111111, u32, u32 sample
        // number, 12 zero bytes) then the scans its index points to. `SampleIdxTable` holds where
        // each block starts.
        let table = read_stream(&cfb, &mut f, path, "SampleSubtree/SampleIdxTable");
        let first = SCAN_FILE_HEADER - SAMPLE_BLOCK_HEADER;
        let start = table
            .as_deref()
            .and_then(|b| block_start(b, number))
            .or((number == 1).then_some(first))
            .ok_or_else(|| {
                malformed(format!(
                    "SampleIdxTable does not say where the data of sample {number} are"
                ))
            })?;
        let mut h = std::fs::File::open(&scan_path)?;
        let scan_len = h.metadata()?.len();
        let past_end = |what: &str| {
            malformed(format!(
                "{what} of sample {number} past the end of {} ({scan_len} bytes; truncated)",
                scan_path.display()
            ))
        };
        let mut head = [0u8; 12];
        h.seek(SeekFrom::Start(start))?;
        if h.read_exact(&mut head).is_err() {
            return Err(past_end("the data"));
        }
        if le_u32(&head, 0) != Some(SAMPLE_BLOCK_MAGIC) || le_u32(&head, 8) != Some(number) {
            return Err(malformed(format!(
                "the data of sample {number} are not where SampleIdxTable says ({start})"
            )));
        }
        sample.scan_base = start + SAMPLE_BLOCK_HEADER;
        let data_end = sample.scan_base.saturating_add(sample.data_len);
        if data_end > scan_len {
            return Err(past_end("the scan index points to data"));
        }
        // The index covers its sample's block to the last byte in every file seen (over 30).
        let block_end = table
            .as_deref()
            .and_then(|b| block_start(b, number + 1))
            .unwrap_or(scan_len);
        if data_end < block_end {
            warn(&format!(
                "[Reader_ABI] sample {number}: the scan index leaves out the last {} bytes of the sample's data; scans may be missing",
                block_end - data_end
            ));
        }

        Ok(WiffFile {
            scan_data: ScanData::File(scan_path),
            layout,
            experiments: mrm,
            periods,
            swath,
            sample,
            sample_count: names.len(),
            method,
        })
    }

    /// pwiz `getSampleNames`: every sample's name, whatever its method or state.
    pub(crate) fn sample_names(path: &Path) -> Result<Vec<String>> {
        let (cfb, mut f) = open_compound(path)?;
        sample_names(&cfb, &mut f, path)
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
        let mut f = self.scan_data.open()?;
        let mut out = Vec::with_capacity(sample.index.len());
        for (i, r) in sample.index.iter().enumerate() {
            let exp = self.experiments.get(self.place(i).1);
            let n = exp.map_or(0, |e| e.targets.len());
            // An EPI record holds a grid scan, read by `grid`.
            if r.byte_len == 0 || exp.is_some_and(|e| e.product_ion.is_some()) {
                out.push(vec![0.0; n]);
                continue;
            }
            let buf = f.read(sample.scan_base + u64::from(r.offset), r.byte_len)?;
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
        let buf = self
            .scan_data
            .open()?
            .read(sample.scan_base + u64::from(r.offset), r.byte_len)?;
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
}

/// The compound file of a `.wiff`.
fn open_compound(path: &Path) -> Result<(Cfb, std::fs::File)> {
    let mut f = std::fs::File::open(path)?;
    let cfb = Cfb::open(&mut f, path, FORMAT).map_err(decoder_err)?;
    if !cfb.problems.is_empty() {
        return Err(malformed(format!(
            "compound file problems: {}",
            cfb.problems.join("; ")
        )));
    }
    Ok((cfb, f))
}

/// Every sample's name, empty (with a warning) where the file stores none.
fn sample_names(cfb: &Cfb, f: &mut std::fs::File, path: &Path) -> Result<Vec<String>> {
    let names: Vec<Option<String>> = (1..=4096u32)
        .take_while(|&n| has_entry(cfb, &format!("SampleSubtree/Sample{n}")))
        .map(|n| {
            read_stream(
                cfb,
                f,
                path,
                &format!("SampleSubtree/Sample{n}/SampleDABE/DATA"),
            )
            .and_then(|b| sample_strings(&b).into_iter().next())
        })
        .collect();
    if names.is_empty() {
        return Err(malformed(
            "no SampleSubtree/Sample1 storage: not a WIFF data file",
        ));
    }
    Ok(names.into_iter().map(Option::unwrap_or_default).collect())
}

/// What [`open_sample`] needs to know of the method.
struct MethodView<'a> {
    experiments: &'a [Experiment],
    swath: Option<&'a Swath>,
    /// Experiments of a TOF method (`experiments` is empty then).
    swath_experiments: usize,
    periods: &'a [Period],
    planned_records: usize,
}

/// Sample `n` (1-based) of a method, but its name and where its data start.
fn open_sample(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    n: u32,
    method: &MethodView,
    starts: &[Option<String>],
) -> Result<Sample> {
    let sdir = format!("SampleSubtree/Sample{n}");
    let mrm = method.experiments;
    let idx = read_stream(cfb, f, path, &format!("{sdir}/Idx")).ok_or_else(|| {
        malformed(format!(
            "sample {n} has no scan index (Idx); pwiz cannot open this run either"
        ))
    })?;
    let mut unknown: Vec<&str> = cfb
        .entries
        .iter()
        .filter_map(|e| e.path.strip_prefix(&format!("{sdir}/")))
        .filter_map(|rest| rest.split('/').next())
        .filter(|child| {
            !SAMPLE_CHILDREN
                .iter()
                .any(|c| c.eq_ignore_ascii_case(child))
        })
        .collect();
    unknown.sort_unstable();
    unknown.dedup();
    if !unknown.is_empty() {
        warn(&format!(
            "[Reader_ABI] sample {n}: {} not read (unknown data, e.g. of a diode array detector)",
            unknown.join(", ")
        ));
    }
    if index_trailing(idx.len()) != 0 {
        return Err(malformed(format!(
            "sample {n}: the scan index ends part-way through a record (truncated)"
        )));
    }
    let mut index = parse_index(&idx);
    // The next sample's block follows all of this one's data, a cut last cycle included.
    let data_len = data_end(&index);
    // An acquisition stopped mid-cycle leaves a partial last cycle; pwiz lists neither its
    // spectra nor its TIC/BPC points: SWATH and IDA (MTBLS11360 Col-0-1_N.wiff: 13768 records,
    // 1059 whole cycles of 13, TIC 13767 points, last spectrum cycle 1059; PXD066161: 87965
    // records, 870 cycles of 101, 87870 spectra), and methods of several MRM or grid-scan
    // experiments (MTBLS14720 e11.wiff: 4195 records, 2078 of them empty, TIC 4194 points). A
    // record without data (an experiment with nothing scheduled in that cycle) counts as zeros,
    // also in an unscheduled method (ZEN22807392 edited).
    // Of several periods all but the last must be whole, which no shorter run contradicts or
    // confirms.
    let (first_record, n_exp) = match (method.swath, method.periods.last()) {
        (None, Some(last)) => (last.first_record, last.experiments),
        _ => (0, method.swath_experiments),
    };
    let in_last = index.len().saturating_sub(first_record) / n_exp.max(1) * n_exp;
    if in_last == 0 {
        return Err(malformed(format!(
            "sample {n}: no whole cycle of {n_exp} experiments in the scan index"
        )));
    }
    if method.periods.len() > 1 && first_record + in_last > method.planned_records {
        return Err(unsupported(format!(
            "sample {n}: more scans than the {} its method's periods plan",
            method.planned_records
        )));
    }
    let cut = index.split_off(first_record + in_last);
    let cut_cycle_scans = cut.iter().filter(|r| r.byte_len > 0).count();

    let log: Vec<String> = read_stream(cfb, f, path, &format!("{sdir}/Log"))
        .map(|b| utf16_runs(&b, 2))
        .unwrap_or_default();
    let start_time_stamp = start_time_stamp(starts.get(n as usize - 1).and_then(Option::as_deref))
        .unwrap_or_else(|| {
            warn(&format!(
                "[Reader_ABI] sample {n}: no usable acquisition start time; it is left out"
            ));
            String::new()
        });
    let adc = read_adc(cfb, f, path, &sdir);
    let epi = mrm
        .iter()
        .any(|e| e.product_ion.as_ref().is_some_and(|p| p.data_dependent));
    let mut charges = HashMap::new();
    let mut dependent_precursors = Vec::new();
    if epi || method.swath.is_some_and(|t| t.data_dependent) {
        dependent_precursors = read_stream(cfb, f, path, &format!("{sdir}/DDERealTimeData"))
            .ok_or_else(|| {
                unsupported(format!(
                    "sample {n} of a data-dependent method has no DDERealTimeData (no precursors)"
                ))
            })?;
    }
    if epi {
        // Charge states: PXD001824 (after EMS and ER), and PXD022088 (after MRM) edited to hold
        // some. pwiz reports none for the TOF files.
        let name = format!("{sdir}/DDERealTimeDataEx");
        if has_entry(cfb, &name) {
            // one that cannot be read lacks every record
            let table = read_stream(cfb, f, path, &name).unwrap_or_default();
            charges = dependent_charges(&table).into_iter().collect();
            let is_dependent =
                |e: &Experiment| e.product_ion.as_ref().is_some_and(|p| p.data_dependent);
            let dependent: Vec<usize> = (0..mrm.len()).filter(|&i| is_dependent(&mrm[i])).collect();
            let scans: Vec<(u32, u32)> = index
                .iter()
                .enumerate()
                .filter(|(_, r)| r.byte_len > 0)
                .filter_map(|(i, _)| {
                    let position = dependent.iter().position(|&d| d == i % mrm.len())?;
                    Some(((i / mrm.len()) as u32 + 1, position as u32 + 1))
                })
                .collect();
            let missing = scans_without_charge_record(&table, &scans);
            if missing > 0 {
                warn(&format!(
                    "[Reader_ABI] sample {n}: the precursor charge of {missing} of {} data-dependent scans is missing (DDERealTimeDataEx is cut short)",
                    scans.len()
                ));
            }
        }
    }
    let mut scheduled_windows = Vec::with_capacity(mrm.len());
    let mut windows_from_method = vec![false; mrm.len()];
    let mut warned = false;
    for (e, from_method) in mrm.iter().zip(&mut windows_from_method) {
        if !e.scheduled {
            scheduled_windows.push(Vec::new());
            continue;
        }
        // The samples' own windows count only where the method announces them (`sMRMEX`): with the
        // flag cleared pwiz leaves them aside (MTBLS14720 e11.wiff edited).
        let stored = format!("{sdir}/SampleDAM/sMRMPro_adw{}/sMRMPro_adw_Times", e.number);
        let stored = match e.stored_windows {
            true => read_stream(cfb, f, path, &stored),
            false => None,
        };
        let Some(stored) = stored else {
            if e.stored_windows && !warned {
                warned = true;
                warn(&format!(
                    "[Reader_ABI] sample {n}: no stored windows of the scheduled transitions; the method's are used"
                ));
            }
            scheduled_windows.push(e.method_windows.clone());
            *from_method = true;
            continue;
        };
        let w: Vec<(f64, f64)> = parse_windows(&stored)
            .into_iter()
            .map(|(a, b)| (f64::from(a), f64::from(b)))
            .collect();
        // pwiz fails the run too (a table cut to 40 of 78 windows).
        if w.len() != e.targets.len() {
            return Err(malformed(format!(
                "sample {n} experiment {}: {} stored scheduled windows for {} transitions",
                e.number,
                w.len(),
                e.targets.len()
            )));
        }
        scheduled_windows.push(w);
    }
    Ok(Sample {
        number: n,
        name: String::new(),
        index,
        start_time_stamp,
        adc,
        dependent_precursors,
        dependent_charges: charges,
        scheduled_windows,
        windows_from_method,
        cut_cycle_scans,
        data_len,
        scan_base: 0,
        rows: OnceLock::new(),
        instrument: log_instrument(&log),
    })
}

/// Where the block of sample `number` starts in the `.wiff.scan`, from `SampleIdxTable`: from 0x20
/// one 16-byte record per sample, its number (u32) and the block's offset (u64).
fn block_start(table: &[u8], number: u32) -> Option<u64> {
    table
        .get(STREAM_PREAMBLE..)?
        .as_chunks::<16>()
        .0
        .iter()
        .find(|r| le_u32(&r[..], 0) == Some(number))
        .and_then(|r| Some(u64::from_le_bytes(r[4..12].try_into().ok()?)))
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
            // pwiz reports the first mass range's collision energy whatever the others hold, no
            // spread, and nothing where it is absent (PXD022088 edited).
            let ce = ranges
                .first()
                .and_then(|r| r.parameter("CE"))
                .filter(|v| v.is_finite() && *v != 0.0);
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
                stored_windows: false,
                method_windows: Vec::new(),
                product_ion: Some(ProductIon {
                    ms_level,
                    scan_window: (f64::from(lo), f64::from(hi)),
                    collision_energy: ce.map(|c| f64::from(c.abs())),
                    fixed_precursor,
                    data_dependent: epi || header.scan_type == SCAN_TYPE_ENHANCED_RESOLUTION,
                    // A Q1 scan and a neutral loss scan report no isolation window.
                    isolation_offset: match (scan, ms_level) {
                        // The product passes Q3, whose setting means the same (MTBLS143 SGP edited).
                        (GridScan::PrecursorIon, _) => {
                            isolation_offset(&header_bytes, Q3_RESOLUTION, number)
                        }
                        (GridScan::Other, 2) => {
                            isolation_offset(&header_bytes, Q1_RESOLUTION, number)
                        }
                        _ => None,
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
            // Any value but 0 means the same (2 tried on MTBLS14720 e11.wiff).
            Some(b) if window_s.is_some() => le_u32(&b, 0x24).is_some_and(|v| v != 0),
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
                    let rt = decimal(r.expected_rt_min) * 60_000.0;
                    method_windows.push((rt - own * 500.0, rt + own * 500.0));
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
            stored_windows,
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
    let ce = transition_ce(r);
    let v4 = r
        .parameter("dwell_ms")
        .map(f64::from)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let q1 = decimal(r.first_mz);
    let q3 = decimal(r.second_mz);
    let name = transition_name(r, q1, q3);
    let (dwell_time, start_time, end_time, compound_id) = match layout {
        Layout::MassRange => (-1.0, v4, v4, name),
        Layout::MassRangeEx => (v4, 0.0, 0.0, name),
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

/// A transition's collision energy, 0 where the method stores none, as pwiz writes it (ZEN22807392
/// edited).
fn transition_ce(r: &MassRange) -> f32 {
    r.parameter("CE").filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// A transition's name; an unnamed one is "Q1 / Q3" to one decimal ("580.3 / 674.4"; MTBLS15115
/// sample 7: "150.0 / 105.0"; scheduled: MTBLS14720 e11.wiff edited, "173.0 / 131.0").
fn transition_name(r: &MassRange, q1: f64, q3: f64) -> String {
    if r.name.is_empty() {
        format!("{q1:.1} / {q3:.1}")
    } else {
        r.name.clone()
    }
}

/// The pwiz `Target` of a scheduled transition: start and end = the expected retention time
/// -+ half the detection window (minutes), dwell time -1 (MTBLS6084 SL_ST_Blank2.wiff: expected
/// 7.7, window 120 s -> "start=6.7 end=8.7", MS_dwell_time -0.001).
fn scheduled_target(r: &MassRange, window_s: f64) -> Result<Target> {
    let ce = transition_ce(r);
    let rt = decimal(r.expected_rt_min);
    if !rt.is_finite() {
        return Err(unsupported(format!(
            "scheduled transition {}/{} has no expected retention time",
            r.first_mz, r.second_mz
        )));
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
        compound_id: transition_name(r, decimal(r.first_mz), decimal(r.second_mz)),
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
            // A value that is not finite is null here; only that parameter is unknown then.
            .filter_map(|(k, x)| Some((k.clone(), x.as_f64()? as f32)))
            .collect(),
    })
}

/// `encode_xml_datetime` of sample `n`'s acquisition start: pwiz writes the local clock with
/// "Z" (both fixtures: 2007-09-18T21:59:06Z). The decoder reports the local clock with the
/// computer's UTC offset when it can infer one (`2007-09-18T21:59:06.000-07:00`); the offset
/// is dropped. `None` where the decoder reports none (a clock before 1990) and after 2037.
fn start_time_stamp(started_at: Option<&str>) -> Option<String> {
    let s = started_at?;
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
    // The clock is a signed 32-bit number of seconds to pwiz, which ends in January 2038.
    clock
        .filter(|c| zone_ok && c.get(..4).is_some_and(|year| year < "2038"))
        .map(|c| format!("{c}Z"))
}

/// LC device channels of a sample (`Devices/Device_K/{Channel,DevData}`), in device then channel
/// order, as pwiz numbers its ADC traces ("Column Pressure" in psi and "Pump A/B Flowrate" in
/// nL/min at 2 Hz on every file seen). The values are reported unscaled at time index/rate, whatever
/// unit and rate the channel names; a cut last row is dropped (PXD022088 edited). A device that
/// cannot be read is left out with a warning.
fn read_adc(cfb: &Cfb, f: &mut std::fs::File, path: &Path, sdir: &str) -> Vec<AdcTrace> {
    let mut out = Vec::new();
    for k in 0..64u32 {
        let ddir = format!("{sdir}/Devices/Device_{k}");
        if !has_entry(cfb, &ddir) {
            break;
        }
        let traces = optional(
            &format!("[Reader_ABI] the traces of {ddir}"),
            read_device(cfb, f, path, &ddir),
        );
        out.extend(traces.into_iter().flatten());
    }
    out
}

fn read_device(
    cfb: &Cfb,
    f: &mut std::fs::File,
    path: &Path,
    ddir: &str,
) -> std::result::Result<Vec<AdcTrace>, String> {
    let ch = read_stream(cfb, f, path, &format!("{ddir}/Channel")).ok_or("no Channel stream")?;
    let declared = le_u16(&ch, STREAM_PREAMBLE + 4).unwrap_or(0) as usize;
    let channels = parse_device_channels(&ch);
    if channels.len() != declared || declared == 0 {
        return Err(format!(
            "{} of {declared} channels readable",
            channels.len()
        ));
    }
    let data = read_stream(cfb, f, path, &format!("{ddir}/DevData")).ok_or("no DevData stream")?;
    if let Some(c) = channels
        .iter()
        .find(|c| !(c.rate_hz.is_finite() && c.rate_hz > 0.0))
    {
        return Err(format!("channel {:?} has no sampling rate", c.name));
    }
    let values = parse_device_data(&data, declared);
    Ok(channels
        .into_iter()
        .zip(values)
        .map(|(c, values)| AdcTrace {
            name: c.name,
            unit: c.unit,
            rate_hz: c.rate_hz,
            values,
        })
        .collect())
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
        let i = log_instrument(&log);
        assert_eq!(i.name.as_deref(), Some("4000 Q TRAP"));
        assert_eq!(i.serial_number.as_deref(), Some("U016980608"));
        assert_eq!(i.model(), Some(InstrumentModel::API4000QTrap));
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
        let mut at = |v: u8| {
            b[Q1_RESOLUTION] = v;
            isolation_offset(&b, Q1_RESOLUTION, 1)
        };
        assert_eq!(
            [at(0), at(1), at(2), at(3), at(4)],
            [Some(1.0), Some(0.5), Some(0.25), Some(2.0), None]
        );
        assert_eq!(isolation_offset(&[], Q1_RESOLUTION, 1), None);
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
    fn sciex_os_log_line() {
        let log = vec![
            "Mass Spectrometer: ZenoTOF 7600 System,Firmware Version: AION_QTOF_ICX Version: 0 05 (0 05),Component Name: ZenoTOF 7600 System,Component Id: ZenoTOF 7600 System,Manufacturer: AB Sciex Instruments,Serial Number: FB23022206".to_string(),
        ];
        let i = log_instrument(&log);
        assert_eq!(i.serial_number.as_deref(), Some("FB23022206"));
        assert_eq!(i.model(), Some(InstrumentModel::ZenoTOF7600));
        assert_eq!(log_instrument(&[]), Instrument::default());
    }

    #[test]
    fn start_time_stamp_drops_the_offset() {
        assert_eq!(
            start_time_stamp(Some("2007-09-18T21:59:06.000-07:00")).as_deref(),
            Some("2007-09-18T21:59:06Z")
        );
        assert_eq!(
            start_time_stamp(Some("2007-09-18T21:59:06-07:00")).as_deref(),
            Some("2007-09-18T21:59:06Z")
        );
        assert!(start_time_stamp(Some("2007-09-18T21:59:06.500-07:00")).is_none());
        assert_eq!(
            start_time_stamp(Some("2019-03-29T11:53:15")).as_deref(),
            Some("2019-03-29T11:53:15Z")
        );
        assert!(start_time_stamp(Some("2097-08-05T09:04:00")).is_none());
        assert!(start_time_stamp(None).is_none());
        assert!(start_time_stamp(Some("2019-03-29")).is_none());
    }

    /// Names as pwiz maps them (each written into a file's log and converted).
    #[test]
    fn instrument_names_map_as_in_pwiz() {
        use InstrumentModel::*;
        for (name, model) in [
            ("TripleTOF 6600+", Some(API6600TripleTOF)),
            ("TripleTOF 5600+", Some(API5600TripleTOF)),
            ("Triple TOF 5600", Some(API5600TripleTOF)),
            ("TripleTOF 4600", Some(API4600TripleTOF)),
            ("ZenoTOF 7600+ system", Some(ZenoTOF7600)),
            ("X500 QTOF System", Some(X500QTOF)),
            ("QTRAP 6500+ Low Mass", Some(API6500QTrap)),
            ("QTRAP 5500+", Some(API5500QTrap)),
            ("qtrap 5500", Some(API5500QTrap)),
            ("Triple Quad 6500+ Low Mass", Some(API6500)),
            ("SCIEX Triple Quad 5500+", Some(API5500)),
            ("Triple Quad 4500", Some(API4500)),
            ("SCIEX Triple Quad 7500+", Some(TripleQuad7500)),
            ("Triple Quad 3500", Some(API350)),
            ("API 4000 QTRAP", Some(API4000QTrap)),
            ("2500 Q TRAP", Some(API2000QTrap)),
            ("4500 Q TRAP", Some(API4500)),
            ("QTRAP 4000", Some(API4000)),
            ("QTRAP 3500", Some(GenericQTrap)),
            ("QTRAP 7500", Some(GenericQTrap)),
            ("QTRAP 55000", Some(API5000)),
            ("QTRAP 6500 5500", Some(API5500)),
            ("API 100LC", Some(API100LC)),
            ("API 150EX", Some(API150EX)),
            ("API 3000", Some(API3000)),
            ("QSTAR Pulsar i", Some(QStarPulsarI)),
            ("QSTAR", Some(QStar)),
            ("NLX TOF", Some(NlxTof)),
            ("X500R QTOF", None),
            ("ZenoTOF 8600", None),
            ("SCIEX 7500+ System", None),
            ("7500", None),
            ("TripleTOF", None),
        ] {
            assert_eq!(instrument_model(name), model, "{name}");
        }
    }
}
