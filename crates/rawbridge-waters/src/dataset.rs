//! The dataset of Waters MassLynx `.raw` directories: text metadata (`_HEADER.TXT`,
//! `_extern.inf`, `_INLET.INF`), the per-function scan index (`_FUNCnnn.IDX`), full-scan spectra
//! (12-byte values; 6- and 8-byte values as documented by rainbow), MRM/SIR intensities (4- and
//! 2-byte values) as tables, per-scan statistics (`_FUNCnnn.STS`) and analog channels
//! (`_CHROnnn.DAT`, `_CHROMS.INF`).
//! Vocabulary and derivation: OpenReadout's `docs/formats/waters-raw.md`, `docs/provenance/waters-raw.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rawbridge_core::bytes::{latin1, le_f32, le_u16, le_u32, read_range};
use rawbridge_core::source::{Fs, Input};
use rawbridge_core::{
    AcquisitionType, Error, Result, RunInfo, SignalChannelInfo, Software, SpectraInfo, Spectrum,
    Trace, TraceInfo,
};
use serde_json::{Value, json};

use crate::WATERS_ID;
use crate::drift::{
    DRIFT_INDEX_HEADER, DriftIndex, decode_drift_scan, is_stored_sum, parse_drift_index, sum_bins,
};
use crate::layout::{
    CHRO_HEADER, Calibration, ExternInfo, FLAG_WIDE_CALIBRATED, FUNCTION_DAUGHTER, FUNCTION_MRM,
    FUNCTION_MS2, FUNCTION_PDA, FUNCTION_SCAN, FUNCTION_SIR, FUNCTION_TOF_MS, FUNCTION_TOF_MSMS,
    FunctionBlock, ScanIndex, StatsLayout, decode_packed16, decode_packed32, decode_value6,
    decode_value8, decode_value12, header_datetime, idx_record_len_for, parse_chroms, parse_extern,
    parse_functions, parse_header_txt, parse_idx, parse_stats_layout, value8_has_unknown_bits,
    value12_has_unknown_bits,
};

/// Largest `.INF`/`.TXT` sidecar of a `.raw` folder that is read (they are a few KB).
const MAX_SIDECAR: u64 = 16 << 20;
/// The largest stored value of a scan, in bytes.
const MAX_BYTES_PER_VALUE: u64 = 12;
/// Largest `_FUNCnnn.IDX` / `_FUNCnnn.STS` loaded whole.
const MAX_INDEX: u64 = 1 << 30;
/// Largest single scan read from a DAT file.
const MAX_SCAN_BYTES: u64 = 1 << 30;

/// An analog channel (`_CHROnnn.DAT` with its `_CHROMS.INF` description).
#[derive(Debug, Clone)]
pub struct AnalogChannel {
    /// Channel number (`nnn`).
    pub number: u32,
    /// File name of the channel's `_CHROnnn.DAT`.
    pub file: String,
    /// Description from `_CHROMS.INF`.
    pub description: Option<String>,
    /// Unit from the `$CC$` string.
    pub unit: Option<String>,
    /// The `$CC$,...` conversion string after the description, verbatim.
    pub conversion: Option<String>,
    /// (time in minutes, value) pairs.
    pub points: Vec<(f32, f32)>,
    /// Bytes after the header that do not form a whole pair.
    pub trailing: u64,
}

/// A function: `_FUNCnnn.IDX` + `_FUNCnnn.DAT` (+ `_FUNCnnn.STS`).
#[derive(Debug, Clone)]
pub struct WatersFunction {
    /// Function number (`nnn`, from 1).
    pub number: u32,
    /// The scan index.
    pub scans: Vec<ScanIndex>,
    /// Size of `_FUNCnnn.IDX`.
    pub idx_len: u64,
    /// Bytes per index record (22 or 30).
    pub idx_record_len: usize,
    /// Size of `_FUNCnnn.DAT`, when present.
    pub dat_len: Option<u64>,
    /// DAT bytes per stored value (DAT length / total values), when whole.
    pub bytes_per_value: Option<u64>,
    /// The function's `_FUNCTNS.INF` block.
    pub block: Option<FunctionBlock>,
    /// `positive` / `negative`, from `_extern.inf` or the function code.
    pub polarity: Option<String>,
    /// The function's type as `_extern.inf` names it (`TOF MS FUNCTION`, `REFERENCE`, …).
    pub kind: Option<String>,
    /// `Data Format` of the function in `_extern.inf` (`Centroid`, `Continuum`).
    pub data_format: Option<String>,
    /// The `Cal Function n` line of `_HEADER.TXT`.
    pub calibration: Option<Calibration>,
    /// Layout of `_FUNCnnn.STS`, when present and self-consistent.
    pub stats_layout: Option<StatsLayout>,
    /// MSe high-energy function: its `_extern.inf` section ramps a high collision energy.
    pub high_energy: bool,
    /// The function has drift-resolved data (`_funcNNN.cdt` + `.ind`, ion mobility or SONAR
    /// quadrupole bins); the `.DAT` spectra are those bins summed.
    pub drift_resolved: bool,
    /// The parsed `_funcNNN.ind` and the name of the `_funcNNN.cdt`, when both are present and
    /// the index parses.
    pub drift: Option<(DriftIndex, String)>,
    /// Bytes of `_FUNCnnn.STS`.
    pub stats: Vec<u8>,
}

impl WatersFunction {
    fn label(&self) -> String {
        format!("FUNC{:03}", self.number)
    }
    /// Channel names of the stored values (MRM transitions / SIR masses), when every scan
    /// stores as many values as the function block lists masses.
    fn value_names(&self) -> Option<Vec<String>> {
        let b = self.block.as_ref()?;
        let n = self.scans.first()?.count as usize;
        if n == 0 || b.set_mz.len() != n || self.scans.iter().any(|s| s.count as usize != n) {
            return None;
        }
        Some(
            (0..n)
                .map(|i| match b.second_mz.get(i) {
                    Some(p) => format!("{} > {}", b.set_mz[i], p),
                    None => format!("{}", b.set_mz[i]),
                })
                .collect(),
        )
    }
    /// Values that decode as table columns: 4-byte (MRM) or 2-byte (SIR) layouts.
    fn decodable(&self) -> bool {
        matches!(self.bytes_per_value, Some(4 | 2)) && self.value_names().is_some()
    }
    /// A scanning function whose values are (mass, intensity) pairs.
    fn is_spectral(&self) -> bool {
        matches!(self.bytes_per_value, Some(12 | 8 | 6))
            && !self.is_pda()
            && (self.is_reference()
                || self
                    .block
                    .as_ref()
                    .is_none_or(|b| scan_ms_level(b.function_type()).is_some()))
    }
    /// A photodiode-array (UV/Vis) function: block type 0x0C, or a PDA/UV type text.
    fn is_pda(&self) -> bool {
        self.block
            .as_ref()
            .is_some_and(|b| b.function_type() == FUNCTION_PDA)
            || self.kind.as_deref().is_some_and(|k| {
                let k = k.to_ascii_uppercase();
                k.contains("PDA") || k.contains("UV") || k.contains("DIODE")
            })
    }
    /// MS level: from the function type of the `_FUNCTNS.INF` block (TOF MS/MS and product-ion
    /// scans are MS2; an MSe high-energy TOF MS function, one whose `_extern.inf` section ramps
    /// a high collision energy, is MS2 of the whole scan window), else from the `_extern.inf`
    /// type text (`MSMS` → 2). The type text alone misleads: fast-DDA acquisitions name their
    /// MS/MS function `TOF SURVEY FUNCTION`.
    fn ms_level(&self) -> u32 {
        if let Some(b) = &self.block
            && !self.is_reference()
        {
            return match b.function_type() {
                FUNCTION_TOF_MS if self.high_energy => 2,
                t => scan_ms_level(t).unwrap_or(1),
            };
        }
        match self.kind.as_deref().map(str::to_ascii_uppercase) {
            Some(k) if k.contains("MSMS") || k.contains("DAUGHTER") || k.contains("MS/MS") => 2,
            _ => 1,
        }
    }
    /// The lock-spray reference function (block code bit 0x8000, or `REFERENCE` in its type).
    fn is_reference(&self) -> bool {
        self.block
            .as_ref()
            .is_some_and(FunctionBlock::is_reference_code)
            || self
                .kind
                .as_deref()
                .is_some_and(|k| k.to_ascii_uppercase().contains("REFERENCE"))
    }
    /// A multiple reaction monitoring function.
    fn is_mrm(&self) -> bool {
        self.block
            .as_ref()
            .is_some_and(|b| b.function_type() == FUNCTION_MRM)
    }
    /// Values stored already calibrated (flag 0x100 on the index records).
    fn stored_calibrated(&self) -> bool {
        self.scans
            .first()
            .is_some_and(|s| s.flags & FLAG_WIDE_CALIBRATED != 0)
    }
    fn stat(&self, scan: usize, name: &str) -> Option<f64> {
        let l = self.stats_layout.as_ref()?;
        let f = l.named_field(name)?;
        l.value(&self.stats, scan, f).filter(|v| v.is_finite())
    }
    fn scan_window(&self) -> Option<[f64; 2]> {
        let b = self.block.as_ref()?;
        let lo = f64::from(*b.set_mz.first()?);
        let hi = f64::from(*b.second_mz.first()?);
        (hi > lo && b.set_mz.len() == 1).then_some([lo, hi])
    }
}

/// One scan as stored: (mass, intensity) pairs and, for 12-byte values, each point's flags.
type RawScan = (Vec<(f64, f64)>, Vec<u16>);

/// The points of one scan in storage order, from [`WatersRawDataset::raw_points`].
///
/// Nothing is sorted, dropped, rounded to single precision or lock-mass corrected; the vectors
/// have one entry per stored value (`flags` is empty unless the function stores 12-byte values).
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct RawPoints {
    /// Mass as stored in `_FUNCnnn.DAT`.
    pub mass: Vec<f64>,
    /// `mass` with the function's `Cal Function n` polynomial applied, as the spectra use it;
    /// equal to `mass` when the index flags the values as stored calibrated (0x100) or the
    /// polynomial is the identity. Double precision.
    pub mz: Vec<f64>,
    /// Intensity as stored.
    pub intensity: Vec<f64>,
    /// Point flags of the 12-byte layout ([`crate::layout::value12_flags`]:
    /// [`crate::layout::FLAG_LOCK_MASS_PEAK`] marks the lock-mass peak of a lock-spray scan).
    pub flags: Vec<u16>,
}

/// What a trace index refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TraceKind {
    Function(usize),
    Analog(usize),
    /// A photodiode-array function: time, then one channel per wavelength.
    Pda(usize),
    Tic,
    Bpc,
}

/// An opened `.raw` directory.
#[derive(Debug)]
pub struct WatersRawDataset {
    path: PathBuf,
    /// Where the directory is read from.
    fs: Fs,
    files: Vec<(String, u64)>,
    header: Vec<(String, String)>,
    extern_info: ExternInfo,
    functions: Vec<WatersFunction>,
    /// What was left out at open, and why.
    warnings: Vec<String>,
    /// Lock mass reference functions left out at open: number and scans.
    left_out_references: Vec<(u32, usize)>,
    analog: Vec<AnalogChannel>,
    /// Spectral scans merged by retention time: (function position, scan position).
    order: Vec<(usize, usize)>,
    /// The scans of `order` whose function has drift data, in the same order: (function
    /// position, scan position, first run-1 spectrum index, run-0 spectrum index). Run 1 lists
    /// one spectrum per drift bin.
    drift_order: Vec<(usize, usize, u64, u64)>,
    /// The last scan whose drift bins were decoded: (function, scan) → per bin (m/z, intensity).
    drift_cache: Option<((usize, usize), DriftSpectra)>,
}

/// One scan's drift bins as spectra: per bin, m/z and intensity arrays.
type DriftSpectra = Vec<(Vec<f64>, Vec<f32>)>;

/// Is `path` a MassLynx `.raw` directory (has `_HEADER.TXT` or a `_FUNCnnn.IDX`)?
pub fn is_waters_dir(path: &Path) -> bool {
    is_waters_dir_in(&Fs::local(), path)
}

/// [`is_waters_dir`] in the namespace `fs`.
pub fn is_waters_dir_in(fs: &Fs, path: &Path) -> bool {
    if !fs.is_dir(path) {
        return false;
    }
    let Ok(rd) = fs.read_dir(path) else {
        return false;
    };
    rd.filter_map(std::result::Result::ok).any(|e| {
        let n = e.file_name().to_string_lossy().to_ascii_uppercase();
        n == "_HEADER.TXT"
            || (n.starts_with("_FUNC")
                && Path::new(&n)
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("idx")))
    })
}

fn find(files: &[(String, u64)], name: &str) -> Option<String> {
    files
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(n, _)| n.clone())
}

/// A sidecar's bytes; an error when it is unreadable or larger than [`MAX_SIDECAR`].
fn read_sidecar(fs: &Fs, p: &Path) -> Result<Vec<u8>> {
    rawbridge_core::bytes::read_file_capped_in(fs, p, MAX_SIDECAR, WATERS_ID, "sidecar")
}

fn read_text(fs: &Fs, p: &Path) -> Result<String> {
    let b = read_sidecar(fs, p)?;
    Ok(latin1(&b).replace('\r', ""))
}

/// A value that decides m/z, intensity or precursor is missing or unexpected.
fn unverified(feature: String) -> Error {
    Error::unsupported(
        WATERS_ID,
        feature,
        "Reading on would give wrong values without an error.",
    )
}

/// A file that ends before what the other files say it holds.
fn cut_short(file: &str, lost: &str, what: &str) -> Error {
    Error::corrupt(
        WATERS_ID,
        format!("{file} is cut short, so {lost}: {what}. Copy the run again"),
    )
}

/// MS level of a scanning function type, `None` for types without mass spectra (MRM, neutral loss
/// and gain, diode array) or that msconvert does not know. From msconvert 3.0.26121 on copies of
/// 091204_NFDM_008.raw with the type code of one function changed.
fn scan_ms_level(function_type: u16) -> Option<u32> {
    match function_type {
        // Scan, SIR, Parents, Q1F, TOF, TOF Survey, MALDI TOF, TOF MS, TOF Parent
        FUNCTION_SCAN | FUNCTION_SIR | 5 | 10 | 13 | 15 | 17 | FUNCTION_TOF_MS | 19 => Some(1),
        // Daughters, MS2, TOF Daughter, Auto Daughters
        FUNCTION_DAUGHTER | FUNCTION_MS2 | FUNCTION_TOF_MSMS | 24 => Some(2),
        _ => None,
    }
}

/// Refuses a function whose files would otherwise be read with a default in place of a value
/// that decides its m/z, intensities or precursors. No file of the corpus is refused
/// (`docs/differences/reader-waters.md`, "Missing or unexpected values").
fn check_function(f: &WatersFunction, stats_file: Option<&str>) -> Result<()> {
    check_index_is_whole(f)?;
    check_scan_steps(f)?;
    let block_type = f.block.as_ref().map(FunctionBlock::function_type);
    // The statistics give the precursors and, for function 2, the MS level.
    let level = block_type.map_or_else(|| Some(f.ms_level()), scan_ms_level);
    if let Some(name) = stats_file
        && f.is_spectral()
        && !f.is_reference()
        && (level == Some(2) || f.number == 2)
    {
        check_stats(f, name)?;
    }
    // The precursor of a TOF MS/MS scan is its Set Mass statistic.
    if block_type == Some(FUNCTION_TOF_MSMS)
        && f.is_spectral()
        && f.stats_layout
            .as_ref()
            .is_none_or(|l| l.set_mass_field().is_none())
    {
        return Err(unverified(format!(
            "_FUNC{:03}.STS: no Set Mass, so the precursors of function {} are unknown",
            f.number, f.number
        )));
    }
    Ok(())
}

/// Refuses a function whose m/z calibration is unknown.
fn check_calibration(f: &WatersFunction, cal_line: Option<&str>) -> Result<()> {
    if !f.is_spectral() {
        return Ok(());
    }
    let n = f.number;
    let block_type = f.block.as_ref().map(FunctionBlock::function_type);
    // The storage layout and the calibration are taken from the first scan's flags.
    if f.scans.iter().any(|s| s.flags != f.scans[0].flags) {
        return Err(unverified(format!(
            "_FUNC{n:03}.IDX: the index flags differ between scans"
        )));
    }
    // Quadrupole functions without a line are on the calibrated scale already
    // (160109_Mix1_calcurve_070.raw functions 13-24 match pwiz); no such TOF file is known.
    let needs_line = matches!(block_type, None | Some(13..=19));
    let unknown = match cal_line {
        Some(_) => f.calibration.as_ref().is_none_or(|c| !c.is_usable()),
        None => needs_line,
    };
    if unknown && !f.stored_calibrated() {
        return Err(unverified(format!(
            "_HEADER.TXT: Cal Function {n} is {}, so the m/z calibration is unknown",
            cal_line.map_or_else(|| "missing".into(), |v| format!("\"{v}\""))
        )));
    }
    Ok(())
}

/// Scans must step through the DAT file by count × bytes per value. A truncated DAT keeps the
/// steps; an index read with the wrong record length or value size does not.
fn check_scan_steps(f: &WatersFunction) -> Result<()> {
    let Some(bpv) = f.bytes_per_value else {
        return Ok(());
    };
    let mut at = 0u64;
    for (i, s) in f.scans.iter().enumerate().filter(|(_, s)| s.count > 0) {
        if s.offset != at {
            return Err(unverified(format!(
                "_FUNC{:03}.IDX: scan {} starts at byte {} of the data, not {at}",
                f.number,
                i + 1,
                s.offset
            )));
        }
        at = at.saturating_add(bpv.saturating_mul(u64::from(s.count)));
    }
    Ok(())
}

/// The index must end with a whole record and its scans must account for the whole DAT file: the
/// scans that a cut index lacks are otherwise missing without a word. A shorter DAT file is an
/// error of the scans it lacks.
fn check_index_is_whole(f: &WatersFunction) -> Result<()> {
    let cut = |what: String| {
        let file = format!("_FUNC{:03}.IDX", f.number);
        Err(cut_short(&file, "scans are missing", &what))
    };
    let rest = f.idx_len % f.idx_record_len as u64;
    if rest != 0 {
        return cut(format!(
            "{rest} bytes follow the last whole {}-byte record",
            f.idx_record_len
        ));
    }
    let Some(dat) = f.dat_len else {
        return Ok(());
    };
    let values: u64 = f.scans.iter().map(|s| u64::from(s.count)).sum();
    // The size of a value is DAT bytes over values, and only the steps of two scans confirm it
    // (`check_scan_steps`): one scan left of several gives a size that no function has.
    let confirmed = f.scans.iter().filter(|s| s.count > 0).nth(1).is_some();
    let bpv = f
        .bytes_per_value
        .filter(|b| confirmed || *b <= MAX_BYTES_PER_VALUE);
    let described = values.saturating_mul(bpv.unwrap_or(0));
    if described < dat {
        return cut(format!(
            "its {} scans do not account for the {dat} bytes of _FUNC{:03}.DAT",
            f.scans.len(),
            f.number
        ));
    }
    Ok(())
}

/// The drift index of a function from the bytes of its `.ind` file `name`, one entry per scan:
/// scans without an entry are otherwise missing from the drift spectra without a word. `None` when
/// its header is of an unknown shape.
fn whole_drift_index(b: &[u8], name: &str, scans: usize) -> Result<Option<DriftIndex>> {
    let cut = |what: String| Err(cut_short(name, "drift data are missing", &what));
    if scans == 0 {
        return Ok(parse_drift_index(b));
    }
    if b.len() < DRIFT_INDEX_HEADER {
        return cut(format!("it has {} bytes", b.len()));
    }
    let Some(index) = parse_drift_index(b) else {
        return Ok(None);
    };
    if index.scans.len() != scans || index.trailing != 0 {
        return cut(format!(
            "it describes {} scans and {} bytes more, and the function has {scans} scans",
            index.scans.len(),
            index.trailing
        ));
    }
    Ok(Some(index))
}

/// Whether the statistics of `f` have fewer records than the function has scans.
fn stats_are_short(f: &WatersFunction) -> bool {
    f.stats_layout
        .as_ref()
        .map_or(0, |l| l.record_count(f.stats.len()))
        < f.scans.len()
}

/// Every scan must have a readable Set Mass and Collision Energy when the statistics file `name`
/// describes them.
fn check_stats(f: &WatersFunction, name: &str) -> Result<()> {
    let fail = |what: String| Err(unverified(format!("{name}: {what}")));
    let Some(l) = &f.stats_layout else {
        return fail("the header does not describe the records".into());
    };
    if stats_are_short(f) {
        return fail("fewer records than scans".into());
    }
    for field in [l.set_mass_field(), l.collision_energy_field()]
        .into_iter()
        .flatten()
    {
        let readable = |i| l.value(&f.stats, i, field).is_some_and(f64::is_finite);
        if !(0..f.scans.len()).all(readable) {
            return fail(format!("\"{}\" is not a readable number", field.name));
        }
    }
    Ok(())
}

fn number_in(name: &str, prefix: &str, suffix: &str) -> Option<u32> {
    let u = name.to_ascii_uppercase();
    u.strip_prefix(prefix)?.strip_suffix(suffix)?.parse().ok()
}

/// Evenly spaced times: `(first, step)` when every step is within 1 % of the mean step.
fn uniform_times(t: &[f64]) -> Option<(f64, f64)> {
    if t.len() < 2 {
        return None;
    }
    let step = (t[t.len() - 1] - t[0]) / (t.len() - 1) as f64;
    if step.is_nan() || step <= 0.0 {
        return None;
    }
    let ok = t
        .windows(2)
        .all(|w| ((w[1] - w[0]) - step).abs() <= 0.01 * step);
    ok.then_some((t[0], step))
}

/// DAT bytes per stored value: DAT length / Σ counts when whole; otherwise (a cut-off DAT)
/// the spacing of the first two consecutive scans that hold values.
fn infer_bytes_per_value(scans: &[ScanIndex], dat_len: Option<u64>) -> Option<u64> {
    let total: u64 = scans.iter().map(|s| u64::from(s.count)).sum();
    if let Some(l) = dat_len
        && total > 0
        && l % total == 0
    {
        return Some(l / total);
    }
    dat_len?;
    scans.windows(2).find_map(|w| {
        let n = u64::from(w[0].count);
        let d = w[1].offset.checked_sub(w[0].offset)?;
        // `then`, not `then_some`: the quotient must not be evaluated when `n` is 0.
        (n > 0 && d % n == 0 && matches!(d / n, 2 | 4 | 6 | 8 | 12)).then(|| d / n)
    })
}

/// Round to 12 significant digits (hides f32→f64 noise in derived rates and axes).
fn tidy(v: f64) -> f64 {
    if !v.is_finite() || v == 0.0 {
        return v;
    }
    let mag = v.abs().log10().floor() as i32;
    let p = 10f64.powi(11 - mag);
    if !p.is_finite() || p == 0.0 {
        return v;
    }
    (v * p).round() / p
}

fn read_capped(fs: &Fs, path: &Path, what: &str) -> Result<Vec<u8>> {
    rawbridge_core::bytes::read_file_capped_in(fs, path, MAX_INDEX, WATERS_ID, what)
}

impl WatersRawDataset {
    /// Open a `.raw` directory.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_input(&Input::local(path.as_ref()))
    }

    /// Open an [`Input`]: a local `.raw` directory, or one held in memory or by the host.
    pub fn open_input(input: &Input) -> Result<Self> {
        let (path, fs) = (input.path(), input.fs());
        if !fs.is_dir(path) {
            return Err(Error::Usage(format!(
                "{} is not a directory: open the whole MassLynx .raw directory",
                path.display()
            )));
        }
        let mut files: Vec<(String, u64)> = fs
            .read_dir(path)
            .map_err(|e| Error::io(path, e))?
            .filter_map(std::result::Result::ok)
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                m.is_file()
                    .then(|| (e.file_name().to_string_lossy().into_owned(), m.len()))
            })
            .collect();
        files.sort();
        let header = find(&files, "_HEADER.TXT")
            .map(|n| read_text(fs, &path.join(n)))
            .transpose()?
            .map(|t| parse_header_txt(&t))
            .unwrap_or_default();
        let mut warnings = Vec::new();
        let mut left_out_references = Vec::new();
        let extern_inf = find(&files, "_extern.inf").and_then(|n| {
            read_text(fs, &path.join(&n))
                .map_err(|e| warnings.push(format!("{n} is not used: {e}")))
                .ok()
        });
        let extern_info = extern_inf.as_deref().map(parse_extern).unwrap_or_default();
        let functions_inf = find(&files, "_FUNCTNS.INF");
        let blocks = functions_inf
            .as_ref()
            .map(|n| read_sidecar(fs, &path.join(n)))
            .transpose()?
            .map(|b| parse_functions(&b))
            .unwrap_or_default();
        let cal_lines: BTreeMap<u32, &str> = header
            .iter()
            .filter_map(|(k, v)| {
                let n = k.strip_prefix("Cal Function ")?.trim().parse().ok()?;
                Some((n, v.as_str()))
            })
            .collect();
        let mut functions = Vec::new();
        for (name, len) in &files {
            let Some(n) = number_in(name, "_FUNC", ".IDX") else {
                continue;
            };
            if n == 0 {
                continue;
            }
            let b = read_capped(fs, &path.join(name), "scan index")?;
            let dat = find(&files, &format!("_FUNC{n:03}.DAT"));
            let dat_len = dat.and_then(|d| files.iter().find(|(f, _)| *f == d).map(|(_, s)| *s));
            let record_len = idx_record_len_for(&b, dat_len);
            let scans = parse_idx(&b, record_len);
            let bytes_per_value = infer_bytes_per_value(&scans, dat_len);
            let ext = extern_info.functions.get(&n);
            let block = blocks.get(n as usize - 1).cloned();
            if let (None, Some(name), false) = (&block, &functions_inf, scans.is_empty()) {
                return Err(cut_short(
                    name,
                    "the type of a function is unknown",
                    &format!("it has no record of function {n}"),
                ));
            }
            // Polarity: the function's section, the acquisition-wide line, then the function
            // code (0x20 set in negative-ion functions).
            let polarity = ext
                .and_then(|e| e.polarity.clone())
                .or_else(|| extern_info.polarity.clone())
                .or_else(|| {
                    block.as_ref().map(|b| {
                        if b.code & 0x20 != 0 {
                            "negative".to_string()
                        } else {
                            "positive".to_string()
                        }
                    })
                });
            let stats_file = find(&files, &format!("_FUNC{n:03}.STS"));
            let (stats_layout, stats) = match &stats_file {
                Some(s) => {
                    let b = read_capped(fs, &path.join(s), "scan statistics")?;
                    (parse_stats_layout(&b), b)
                }
                None => (None, Vec::new()),
            };
            // MSe high energy: the function's section ramps a high collision energy.
            let high_energy = ext.is_some_and(|e| {
                e.parameters.iter().any(|(k, _)| {
                    let k = k.to_ascii_uppercase();
                    k.starts_with("RAMP HIGH ENERGY") || k.contains("COLLISION ENERGY HIGH")
                })
            });
            let cdt = find(&files, &format!("_func{n:03}.cdt"));
            let drift_resolved = cdt.is_some();
            let ind = find(&files, &format!("_func{n:03}.ind"));
            let drift = match (&cdt, &ind) {
                (Some(cdt), Some(ind)) => read_capped(fs, &path.join(ind), "drift index")
                    .ok()
                    .map(|b| whole_drift_index(&b, ind, scans.len()))
                    .transpose()?
                    .flatten()
                    .map(|index| (index, cdt.clone())),
                _ => None,
            };
            if drift.is_none() && dat_len.is_some() && !scans.is_empty() {
                let missing = match (&cdt, &ind) {
                    (Some(_), _) => Some(("ind", "missing or not readable")),
                    (None, Some(_)) => Some(("cdt", "missing")),
                    (None, None) => None,
                };
                if let Some((file, state)) = missing {
                    warnings.push(format!(
                        "_func{n:03}.{file} is {state}: function {n} gives its {} drift-summed scans, without drift times",
                        scans.len()
                    ));
                }
            }
            let cal_line = cal_lines.get(&n).copied();
            let function = WatersFunction {
                number: n,
                high_energy,
                drift_resolved,
                drift,
                scans,
                idx_len: *len,
                idx_record_len: record_len,
                dat_len,
                bytes_per_value,
                block,
                polarity,
                kind: ext.and_then(|e| e.kind.clone()),
                data_format: ext.and_then(|e| e.data_format.clone()),
                calibration: cal_line.and_then(Calibration::parse),
                stats_layout,
                stats,
            };
            check_function(&function, stats_file.as_deref())?;
            // check_function refuses the run where the MS level or the precursors need them
            if let Some(name) = &stats_file
                && stats_are_short(&function)
            {
                warnings.push(format!(
                    "{name} is cut short: scans of function {n} have no scan statistics"
                ));
            }
            match check_calibration(&function, cal_line) {
                // no spectrum of another function needs the lock-spray reference
                Err(e) if function.is_reference() => {
                    warnings.push(format!(
                        "function {n} (lock mass reference, {} scans) is left out: {e}",
                        function.scans.len()
                    ));
                    left_out_references.push((n, function.scans.len()));
                }
                r => {
                    r?;
                    functions.push(function);
                }
            }
        }
        functions.sort_by_key(|f| f.number);
        let chroms_inf = find(&files, "_CHROMS.INF");
        let chroms = chroms_inf
            .as_ref()
            .and_then(|n| read_sidecar(fs, &path.join(n)).ok())
            .map(|b| parse_chroms(&b))
            .unwrap_or_default();
        let mut analog = Vec::new();
        for (name, len) in &files {
            let Some(n) = number_in(name, "_CHRO", ".DAT") else {
                continue;
            };
            if *len > MAX_INDEX || n == 0 {
                continue;
            }
            // an unreadable trace stays a channel without samples
            let b = fs.read(&path.join(name)).unwrap_or_default();
            let body = b.get(CHRO_HEADER..).unwrap_or(&[]);
            if b.len() < CHRO_HEADER || !body.len().is_multiple_of(8) {
                warnings.push(format!(
                    "{name} is cut short or not readable: samples of analog channel {n} are missing"
                ));
            }
            let points = body
                .as_chunks::<8>()
                .0
                .iter()
                .filter_map(|c| Some((le_f32(c, 0)?, le_f32(c, 4)?)))
                .collect();
            let (description, unit, conversion) =
                chroms.get(n as usize - 1).cloned().unwrap_or_default();
            analog.push(AnalogChannel {
                number: n,
                file: name.clone(),
                description,
                unit,
                conversion,
                points,
                trailing: (body.len() % 8) as u64,
            });
        }
        analog.sort_by_key(|a| a.number);
        if let Some(name) = &chroms_inf {
            let unnamed = analog
                .iter()
                .filter(|a| a.number as usize > chroms.len())
                .count();
            if unnamed > 0 {
                warnings.push(format!(
                    "{name} is cut short or not readable: {unnamed} analog channels have no name or unit"
                ));
            }
        }
        if functions.is_empty() && header.is_empty() {
            return Err(Error::corrupt(
                WATERS_ID,
                "no _HEADER.TXT and no _FUNCnnn.IDX in this directory",
            ));
        }
        // Spectral scans of all functions, merged by retention time (ties: function number).
        let mut order: Vec<(usize, usize)> = functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.is_spectral())
            .flat_map(|(fi, f)| (0..f.scans.len()).map(move |si| (fi, si)))
            .collect();
        order.sort_by(|a, b| {
            let ra = functions[a.0].scans[a.1].rt_min;
            let rb = functions[b.0].scans[b.1].rt_min;
            ra.total_cmp(&rb)
                .then(functions[a.0].number.cmp(&functions[b.0].number))
                .then(a.1.cmp(&b.1))
        });
        let mut drift_order = Vec::new();
        let mut next = 0u64;
        for (run0, &(fi, si)) in order.iter().enumerate() {
            if let Some((ix, _)) = &functions[fi].drift
                && si < ix.scans.len()
            {
                drift_order.push((fi, si, next, run0 as u64));
                next += ix.bins as u64;
            }
        }
        Ok(WatersRawDataset {
            drift_order,
            drift_cache: None,
            path: path.to_path_buf(),
            fs: fs.clone(),
            files,
            header,
            extern_info,
            functions,
            warnings,
            left_out_references,
            analog,
            order,
        })
    }

    /// What was left out when the run was opened, and why: a lock-spray reference function without
    /// a known calibration, an unreadable `_extern.inf`.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The lock-spray reference functions left out for want of a known calibration (see
    /// [`warnings`](Self::warnings)): function number and number of scans.
    pub fn left_out_references(&self) -> &[(u32, usize)] {
        &self.left_out_references
    }

    /// The functions, in number order.
    pub fn functions(&self) -> &[WatersFunction] {
        &self.functions
    }

    /// The points of scan `scan` (0-based) of the function at position `function` in
    /// [`Self::functions`], in storage order: stored mass, calibrated m/z, intensity and the
    /// 12-byte point flags. For callers that apply their own rules (lock-mass correction,
    /// dropped points, rounding); spectra from [`WatersRawDataset::read_spectrum`] are sorted by m/z,
    /// single precision for 12-byte values and lock-mass corrected on request.
    ///
    /// Errors: [`Error::Usage`] for a function or scan that does not exist; unsupported for
    /// functions whose values are not (mass, intensity) pairs (2- and 4-byte MRM/SIR values);
    /// I/O and corrupt (a scan running past the end of its DAT file) as for spectra.
    pub fn raw_points(&self, function: usize, scan: usize) -> Result<RawPoints> {
        let f = self.functions.get(function).ok_or_else(|| {
            Error::Usage(format!(
                "function position {function} does not exist ({} functions)",
                self.functions.len()
            ))
        })?;
        let s = f.scans.get(scan).ok_or_else(|| {
            Error::Usage(format!(
                "{} has no scan {scan} ({} scans)",
                f.label(),
                f.scans.len()
            ))
        })?;
        let (pairs, flags) = self.raw_pairs(f, s)?;
        let cal = f
            .calibration
            .as_ref()
            .filter(|c| !f.stored_calibrated() && !c.is_identity());
        let (mass, intensity): (Vec<f64>, Vec<f64>) = pairs.into_iter().unzip();
        let mz = mass
            .iter()
            .map(|&m| cal.map_or(m, |c| c.apply(m)))
            .collect();
        Ok(RawPoints {
            mass,
            mz,
            intensity,
            flags,
        })
    }

    fn dat_path(&self, number: u32) -> PathBuf {
        let want = format!("_FUNC{number:03}.DAT");
        self.path.join(find(&self.files, &want).unwrap_or(want))
    }

    fn header_value(&self, key: &str) -> Option<String> {
        self.header
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    }

    /// Model and serial number: `Instrument` is `MODEL#SERIAL` on Xevo and SYNAPT systems
    /// (`XEVO-TQS#WAA049`); `NotSet` is the software's placeholder for a serial never entered.
    fn instrument(&self) -> (Option<String>, Option<String>) {
        let text = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        let Some(value) = self.header_value("Instrument") else {
            return (None, None);
        };
        match value.split_once('#') {
            Some((model, serial)) => (
                text(model),
                text(serial).filter(|s| !s.eq_ignore_ascii_case("notset")),
            ),
            None => (text(&value), None),
        }
    }

    fn base_extra(&self) -> BTreeMap<String, Value> {
        let mut m = BTreeMap::new();
        for (key, ours) in [
            ("Acquired Name", "sample_name"),
            ("Sample Description", "description"),
            ("SampleID", "sample_id"),
            ("User Name", "operator"),
            ("Job Code", "job_code"),
            ("Bottle Number", "vial"),
            ("MS Method", "method"),
            ("Inlet Method", "inlet_method"),
            ("Tune Method", "tune_method"),
            ("Version", "header_version"),
        ] {
            if let Some(v) = self.header_value(key) {
                m.insert(ours.into(), json!(v));
            }
        }
        let (model, serial) = self.instrument();
        for (key, v) in [("instrument", model), ("instrument_serial", serial)] {
            if let Some(v) = v {
                m.insert(key.into(), json!(v));
            }
        }
        if let Some(iso) = self.acquired_at() {
            m.insert("acquired_at".into(), json!(iso));
        }
        m
    }

    /// `Acquired Date` (`16-Jun-2021`) + `Acquired Time` (`22:01:20`) as ISO-8601.
    fn acquired_at(&self) -> Option<String> {
        let d = self.header_value("Acquired Date")?;
        let t = self
            .header_value("Acquired Time")
            .unwrap_or_else(|| "00:00:00".into());
        header_datetime(&d, &t)
    }

    fn function_trace(&self, index: u32, f: &WatersFunction) -> Option<TraceInfo> {
        let times: Vec<f64> = f.scans.iter().map(|s| f64::from(s.rt_min) * 60.0).collect();
        let (first, step) = uniform_times(&times)?;
        let mut extra = self.base_extra();
        extra.insert("function".into(), json!(f.number));
        extra.insert("x_start_min".into(), json!(tidy(first / 60.0)));
        extra.insert(
            "x_end_min".into(),
            json!(tidy(times[times.len() - 1] / 60.0)),
        );
        extra.insert(
            "axis".into(),
            json!({"quantity": "retention_time", "unit": "min", "first": tidy(first / 60.0), "step": tidy(step / 60.0)}),
        );
        extra.insert(
            "sampling".into(),
            json!("scan times evenly spaced within 1 % (actual times: _FUNCnnn.IDX)"),
        );
        if let Some(p) = &f.polarity {
            extra.insert("polarity".into(), json!(p));
        }
        if let Some(b) = f.bytes_per_value {
            extra.insert("bytes_per_value".into(), json!(b));
        }
        if let Some(k) = &f.kind {
            extra.insert("function_kind".into(), json!(k));
        }
        let mut channels = vec![SignalChannelInfo {
            index: 0,
            name: "TIC (stored)".into(),
            unit: Some("counts".into()),
            dtype: "float32".into(),
            scale: 1.0,
            offset: 0.0,
            extra: BTreeMap::new(),
        }];
        if f.decodable()
            && let Some(names) = f.value_names()
        {
            let b = f.block.as_ref().expect("value_names needs a block");
            for (i, n) in names.into_iter().enumerate() {
                let mut e = BTreeMap::new();
                e.insert("set_mz".into(), json!(f64::from(b.set_mz[i])));
                if let Some(p) = b.second_mz.get(i) {
                    e.insert("second_mz".into(), json!(f64::from(*p)));
                }
                channels.push(SignalChannelInfo {
                    index: i as u32 + 1,
                    name: n,
                    unit: Some("counts".into()),
                    dtype: if f.bytes_per_value == Some(2) {
                        "uint16"
                    } else {
                        "uint32"
                    }
                    .into(),
                    scale: 1.0,
                    offset: 0.0,
                    extra: e,
                });
            }
        } else {
            extra.insert("values_decoded".into(), json!(false));
        }
        Some(TraceInfo {
            index,
            name: Some(f.label()),
            sample_rate_hz: tidy(1.0 / step),
            sample_count: f.scans.len() as u64,
            sweep_count: 1,
            channels,
            start_s: Some(tidy(first)),
            extra,
        })
    }

    /// The wavelength grid (nm) of a PDA function: its first scan's 6-byte values, when every
    /// scan stores as many values.
    fn pda_wavelengths(&self, f: &WatersFunction) -> Option<Vec<f64>> {
        if f.bytes_per_value != Some(6) {
            return None;
        }
        let first = f.scans.first()?;
        if first.count == 0 || f.scans.iter().any(|s| s.count != first.count) {
            return None;
        }
        let (pairs, _) = self.raw_pairs(f, first).ok()?;
        Some(pairs.iter().map(|p| tidy(p.0)).collect())
    }

    fn pda_trace(&self, index: u32, f: &WatersFunction) -> Option<TraceInfo> {
        let wl = self.pda_wavelengths(f)?;
        let chan = |i: usize, name: String, unit: &str| SignalChannelInfo {
            index: i as u32,
            name,
            unit: Some(unit.into()),
            dtype: "float64".into(),
            scale: 1.0,
            offset: 0.0,
            extra: BTreeMap::new(),
        };
        let mut channels = vec![chan(0, "time".into(), "s")];
        for (k, w) in wl.iter().enumerate() {
            let mut c = chan(k + 1, format!("{w} nm"), "counts");
            c.extra.insert("wavelength_nm".into(), json!(w));
            channels.push(c);
        }
        let mut extra = self.base_extra();
        extra.insert("function".into(), json!(f.number));
        extra.insert("detector".into(), json!("photodiode array"));
        extra.insert("wavelength_range_nm".into(), json!([wl.first(), wl.last()]));
        extra.insert(
            "values".into(),
            json!("the stored signed absorbance counts of the 6-byte values (unscaled)"),
        );
        extra.insert(
            "irregular_sampling".into(),
            json!("sample_rate_hz is 0: channel `time` holds each sample's time in seconds"),
        );
        Some(TraceInfo {
            index,
            name: Some(format!("PDA ({})", f.label())),
            sample_rate_hz: 0.0,
            sample_count: f.scans.len() as u64,
            sweep_count: 1,
            channels,
            start_s: f.scans.first().map(|s| f64::from(s.rt_min) * 60.0),
            extra,
        })
    }

    fn analog_trace(&self, index: u32, a: &AnalogChannel) -> Option<TraceInfo> {
        let times: Vec<f64> = a.points.iter().map(|p| f64::from(p.0) * 60.0).collect();
        let (first, step) = uniform_times(&times)?;
        let mut extra = self.base_extra();
        extra.insert("analog_channel".into(), json!(a.number));
        extra.insert("file".into(), json!(a.file));
        extra.insert("x_start_min".into(), json!(tidy(first / 60.0)));
        extra.insert(
            "x_end_min".into(),
            json!(tidy(times[times.len() - 1] / 60.0)),
        );
        extra.insert(
            "axis".into(),
            json!({"quantity": "retention_time", "unit": "min", "first": tidy(first / 60.0), "step": tidy(step / 60.0)}),
        );
        let name = a
            .description
            .clone()
            .unwrap_or_else(|| format!("CHRO{:03}", a.number));
        Some(TraceInfo {
            index,
            name: Some(name.clone()),
            sample_rate_hz: tidy(1.0 / step),
            sample_count: a.points.len() as u64,
            sweep_count: 1,
            channels: vec![SignalChannelInfo {
                index: 0,
                name,
                unit: a.unit.clone(),
                dtype: "float32".into(),
                scale: 1.0,
                offset: 0.0,
                extra: BTreeMap::new(),
            }],
            start_s: Some(tidy(first)),
            extra,
        })
    }

    fn ms_trace(&self, index: u32, bpc: bool) -> TraceInfo {
        let chan = |i: u32, name: &str, unit: &str| SignalChannelInfo {
            index: i,
            name: name.into(),
            unit: Some(unit.into()),
            dtype: "float64".into(),
            scale: 1.0,
            offset: 0.0,
            extra: BTreeMap::new(),
        };
        let mut extra = self.base_extra();
        extra.insert(
            "kind".into(),
            json!(if bpc {
                "base peak"
            } else {
                "total ion current"
            }),
        );
        extra.insert(
            "source".into(),
            json!(if bpc {
                "the most intense value of each decoded spectrum"
            } else {
                "the TIC stored in _FUNCnnn.IDX"
            }),
        );
        extra.insert("irregular_sampling".into(), json!(true));
        extra.insert(
            "spectra".into(),
            json!("every spectrum of run 0, all functions"),
        );
        TraceInfo {
            index,
            name: Some(if bpc { "BPC" } else { "TIC" }.into()),
            sample_rate_hz: 0.0,
            sample_count: self.order.len() as u64,
            sweep_count: 1,
            channels: vec![chan(0, "time", "s"), chan(1, "intensity", "counts")],
            start_s: self
                .order
                .first()
                .map(|&(f, s)| f64::from(self.functions[f].scans[s].rt_min) * 60.0),
            extra,
        }
    }

    /// Stored TIC and (when decodable) the MRM/SIR values of scans `[a, a + count)`, column-major.
    fn function_values(&self, f: &WatersFunction, a: usize, count: usize) -> Result<Vec<Vec<f64>>> {
        let scans = &f.scans[a..a + count];
        let mut channels = vec![
            scans
                .iter()
                .map(|scan| f64::from(scan.stored_tic))
                .collect::<Vec<_>>(),
        ];
        if f.decodable() {
            let bpv = f.bytes_per_value.unwrap_or(4);
            let width = f.scans[0].count as usize;
            let mut cols = vec![Vec::with_capacity(count); width];
            if let (Some(first), Some(last)) = (scans.first(), scans.last()) {
                let dat = self.dat_path(f.number);
                let mut file = self.fs.open(&dat).map_err(|e| Error::io(&dat, e))?;
                let start = first.offset;
                let end = last.offset + bpv * u64::from(last.count);
                let bytes = read_range(&mut file, &dat, start, end.saturating_sub(start))?;
                for scan in scans {
                    for (c, col) in cols.iter_mut().enumerate() {
                        let pos = (scan.offset.saturating_sub(start) + bpv * c as u64) as usize;
                        let value = if bpv == 2 {
                            le_u16(&bytes, pos).map(decode_packed16)
                        } else {
                            le_u32(&bytes, pos).map(decode_packed32)
                        };
                        col.push(value.ok_or_else(|| {
                            Error::corrupt_at(
                                WATERS_ID,
                                scan.offset,
                                "scan values run past the end of the DAT file (truncated)",
                            )
                        })?);
                    }
                }
            }
            channels.extend(cols);
        }
        Ok(channels)
    }

    /// Trace index → what it reads: uniformly sampled functions, analog channels, then TIC and
    /// BPC over all spectra.
    fn trace_map(&self) -> Vec<TraceKind> {
        let mut out = Vec::new();
        for (i, f) in self.functions.iter().enumerate() {
            let times: Vec<f64> = f.scans.iter().map(|s| f64::from(s.rt_min)).collect();
            if uniform_times(&times).is_some() {
                out.push(TraceKind::Function(i));
            }
        }
        for (i, a) in self.analog.iter().enumerate() {
            let times: Vec<f64> = a.points.iter().map(|p| f64::from(p.0)).collect();
            if uniform_times(&times).is_some() {
                out.push(TraceKind::Analog(i));
            }
        }
        for (i, f) in self.functions.iter().enumerate() {
            if f.is_pda() && self.pda_wavelengths(f).is_some() {
                out.push(TraceKind::Pda(i));
            }
        }
        if !self.order.is_empty() {
            out.push(TraceKind::Tic);
            out.push(TraceKind::Bpc);
        }
        out
    }

    /// (stored mass, intensity) pairs of one scan, as stored, and (12-byte layout only) each
    /// point's flags ([`crate::layout::value12_flags`]; empty for other layouts).
    fn raw_pairs(&self, f: &WatersFunction, s: &ScanIndex) -> Result<RawScan> {
        let bpv = f.bytes_per_value.unwrap_or(0);
        let len = bpv * u64::from(s.count);
        if len > MAX_SCAN_BYTES {
            return Err(Error::unsupported(
                WATERS_ID,
                format!("a scan of {len} bytes"),
                "Scans above 1 GiB are not read.",
            ));
        }
        let dat = self.dat_path(f.number);
        let mut h = self.fs.open(&dat).map_err(|e| Error::io(&dat, e))?;
        let bytes = read_range(&mut h, &dat, s.offset, len)?;
        if (bytes.len() as u64) < len {
            return Err(Error::corrupt_at(
                WATERS_ID,
                s.offset,
                format!(
                    "{}: scan values run past the end of the DAT file (truncated)",
                    f.label()
                ),
            ));
        }
        let step = bpv as usize;
        let decode: fn(&[u8]) -> Option<(f64, f64)> = match bpv {
            12 => decode_value12,
            8 => decode_value8,
            6 => decode_value6,
            _ => {
                return Err(Error::unsupported(
                    WATERS_ID,
                    format!("{bpv}-byte values as spectra"),
                    "Only the 6-, 8- and 12-byte layouts hold (mass, intensity) pairs.",
                ));
            }
        };
        let unknown_bits: fn(&[u8]) -> bool = match bpv {
            12 => value12_has_unknown_bits,
            8 => value8_has_unknown_bits,
            _ => |_| false,
        };
        if let Some(k) = bytes.chunks_exact(step).position(unknown_bits) {
            return Err(unverified(format!(
                "{}: value {} of the scan at byte {} sets bits of unknown meaning",
                f.label(),
                k + 1,
                s.offset
            )));
        }
        let flags = if bpv == 12 {
            bytes
                .chunks_exact(step)
                .map(crate::layout::value12_flags)
                .collect()
        } else {
            Vec::new()
        };
        Ok((bytes.chunks_exact(step).filter_map(decode).collect(), flags))
    }

    /// Function and scan position of spectrum `index`.
    fn locate(&self, index: u64) -> Result<(usize, usize)> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.order.get(i))
            .copied()
            .ok_or_else(|| {
                Error::Usage(format!(
                    "spectrum {index} does not exist ({} spectra)",
                    self.order.len()
                ))
            })
    }

    /// Metadata of spectrum `index` from the function's index, `.STS` statistics and header
    /// alone (no scan values read); TIC and base peak are left to the caller.
    fn meta_at(&self, index: u64) -> Result<Spectrum> {
        let (fi, si) = self.locate(index)?;
        let f = &self.functions[fi];
        let s = &f.scans[si];
        let calibrate = !f.stored_calibrated();
        let cal = f
            .calibration
            .as_ref()
            .filter(|c| calibrate && !c.is_identity());
        let ms_level = f.ms_level();
        let ms2 = ms_level >= 2;
        let mut extra = BTreeMap::new();
        extra.insert("function".into(), json!(f.number));
        if let Some(k) = &f.kind {
            extra.insert("function_kind".into(), json!(k));
        }
        if f.is_reference() {
            extra.insert("lock_mass_reference".into(), json!(true));
        }
        extra.insert("stored_tic".into(), json!(f64::from(s.stored_tic)));
        extra.insert(
            "calibration".into(),
            json!(match (f.stored_calibrated(), cal) {
                (true, _) => "stored calibrated (index flag 0x100)".to_string(),
                (false, Some(c)) => format!(
                    "Cal Function {} ({})",
                    f.number,
                    match c.kind {
                        crate::layout::CalibrationKind::Linear => "T0",
                        crate::layout::CalibrationKind::SquareRoot => "T1",
                    }
                ),
                (false, None) => "none".to_string(),
            }),
        );
        for (name, key) in [
            ("Cone", "cone_v"),
            ("Collision Energy2", "collision_energy2"),
        ] {
            if let Some(v) = f.stat(si, name) {
                extra.insert(key.into(), json!(v));
            }
        }
        // Precursor: a product-ion scan's block set mass; a TOF MS/MS scan's `Set Mass`
        // statistic; an MSe high-energy scan fragments its whole scan window (reported as that
        // window, centred, as the vendor library's conversions do).
        let block_type = f.block.as_ref().map(FunctionBlock::function_type);
        let mut isolation = None;
        let precursor = if !ms2 {
            None
        } else if matches!(block_type, Some(FUNCTION_DAUGHTER | FUNCTION_MS2)) {
            f.block
                .as_ref()
                .map(|b| f64::from(b.set_mass))
                .filter(|v| v.is_finite() && *v > 0.0)
        } else if block_type == Some(FUNCTION_TOF_MS) && f.high_energy {
            isolation = f.scan_window();
            isolation.map(|[a, b]| f64::midpoint(a, b))
        } else {
            f.stat(si, "Set Mass").filter(|&v| v > 0.0)
        };
        if f.high_energy && ms2 {
            extra.insert("mse_high_energy".into(), json!(true));
        }
        if f.drift_resolved {
            extra.insert(
                "drift_bins".into(),
                json!(if f.drift.is_some() {
                    "summed: the stored sum of the scan's drift bins; run 1 lists one spectrum per bin"
                } else {
                    "summed: the stored sum of the scan's drift bins; the drift index (_funcNNN.ind) is missing or unreadable, so the bins are not listed"
                }),
            );
        }
        Ok(Spectrum {
            index,
            scan_number: si as u64 + 1,
            ms_level,
            rt_s: Some(f64::from(s.rt_min) * 60.0),
            polarity: f.polarity.clone().unwrap_or_else(|| "unknown".into()),
            centroided: f.bytes_per_value == Some(12)
                || f.data_format
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("centroid")),
            precursor_mz: precursor,
            precursor_charge: None,
            scan_filter: None,
            total_ion_current: None,
            native_id: Some(format!("function={} process=0 scan={}", f.number, si + 1)),
            base_peak_mz: None,
            base_peak_intensity: None,
            precursor_intensity: None,
            isolation_window_mz: isolation,
            // The collision cells of Waters TOF instruments fragment by beam-type CID
            // (MS:1000422, the term our mzML writer uses for `HCD`), as the exports record.
            activation: ms2.then(|| "HCD".to_string()),
            collision_energy: f.stat(si, "Collision Energy").filter(|_| ms2),
            inverse_reduced_mobility: None,
            scan_window_mz: f.scan_window(),
            extra,
            mz: Vec::new(),
            intensity: Vec::new(),
        })
    }

    fn spectrum_at(&self, index: u64) -> Result<Spectrum> {
        let (fi, si) = self.locate(index)?;
        let mut sp = self.meta_at(index)?;
        let f = &self.functions[fi];
        let s = &f.scans[si];
        let (pairs, flags) = self.raw_pairs(f, s)?;
        let calibrate = !f.stored_calibrated();
        let cal = f
            .calibration
            .as_ref()
            .filter(|c| calibrate && !c.is_identity());
        // The 12-byte layout is validated bit for bit with the calibrated mass rounded to single
        // precision; the 6- and 8-byte layouts keep double precision.
        let round32 = f.bytes_per_value == Some(12);
        let mut pts: Vec<(f64, f32)> = pairs
            .iter()
            .map(|&(m, i)| {
                let m = cal.map_or(m, |c| c.apply(m));
                let m = if round32 { f64::from(m as f32) } else { m };
                (m, i as f32)
            })
            .collect();
        // Flagged points: the lock-mass peak of a reference scan (0x40), others counted.
        let lock_peaks: Vec<f64> = flags
            .iter()
            .zip(&pts)
            .filter(|(fl, _)| **fl & crate::layout::FLAG_LOCK_MASS_PEAK != 0)
            .map(|(_, p)| p.0)
            .collect();
        if !lock_peaks.is_empty() {
            sp.extra
                .insert("lock_mass_peak_mz".into(), json!(lock_peaks));
        }
        let other_flags = flags
            .iter()
            .filter(|fl| **fl & !crate::layout::FLAG_LOCK_MASS_PEAK != 0)
            .count();
        if other_flags > 0 {
            sp.extra.insert("flagged_points".into(), json!(other_flags));
        }
        if !pts.windows(2).all(|w| w[0].0 <= w[1].0) {
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let tic: f64 = pts.iter().map(|p| f64::from(p.1)).sum();
        let base = pts
            .iter()
            .copied()
            .fold(None::<(f64, f32)>, |acc, p| match acc {
                Some(a) if a.1 >= p.1 => Some(a),
                _ => Some(p),
            });
        sp.total_ion_current = Some(tic);
        sp.base_peak_mz = base.map(|b| b.0);
        sp.base_peak_intensity = base.map(|b| f64::from(b.1));
        sp.mz = pts.iter().map(|p| p.0).collect();
        sp.intensity = pts.iter().map(|p| p.1).collect();
        Ok(sp)
    }

    /// Spectra in run 1: one per drift bin of every drift-resolved scan.
    fn drift_count(&self) -> u64 {
        self.drift_order.last().map_or(0, |&(fi, _, start, _)| {
            start
                + self.functions[fi]
                    .drift
                    .as_ref()
                    .map_or(0, |(ix, _)| ix.bins as u64)
        })
    }

    /// Run-1 spectrum `k`: its entry in `drift_order` and its drift bin.
    fn drift_locate(&self, k: u64) -> Result<(usize, usize)> {
        let n = self.drift_count();
        if k >= n {
            return Err(Error::Usage(format!(
                "spectrum {k} of run 1 does not exist ({n} drift-bin spectra)"
            )));
        }
        let i = self
            .drift_order
            .partition_point(|&(_, _, start, _)| start <= k)
            .saturating_sub(1);
        let start = self.drift_order[i].2;
        Ok((i, usize::try_from(k - start).unwrap_or(usize::MAX)))
    }

    /// Header of run-1 spectrum `k`, without its points: the drift-summed scan's metadata with
    /// the bin's number, native id and drift time.
    fn drift_meta(&self, k: u64) -> Result<Spectrum> {
        let (i, bin) = self.drift_locate(k)?;
        let (fi, si, _, run0) = self.drift_order[i];
        let f = &self.functions[fi];
        let bins = f.drift.as_ref().map_or(0, |(ix, _)| ix.bins);
        let mut sp = self.meta_at(run0)?;
        sp.index = k;
        // The vendor library numbers a drift-resolved function's spectra per bin.
        sp.scan_number = (si * bins + bin + 1) as u64;
        sp.native_id = Some(format!(
            "function={} process=0 scan={}",
            f.number, sp.scan_number
        ));
        sp.extra.remove("drift_bins");
        sp.extra.remove("stored_tic");
        sp.extra.insert("scan".into(), json!(si + 1));
        if self.extern_info.sonar {
            sp.extra.insert("sonar_bin".into(), json!(bin));
        } else {
            sp.extra.insert("drift_bin".into(), json!(bin));
            // A bin lasts `ADC Pushes Per IMS Increment` pusher periods.
            if let (Some(hz), Some(pushes)) = (
                f.stat(si, "Pusher Frequency").filter(|&v| v > 0.0),
                self.extern_info.pushes_per_drift_bin.filter(|&p| p > 0),
            ) {
                sp.extra.insert(
                    "drift_time_ms".into(),
                    json!(tidy(bin as f64 * f64::from(pushes) * 1000.0 / hz)),
                );
            }
        }
        Ok(sp)
    }

    /// Decode the drift bins of one scan. Each time-of-flight index takes the m/z of the
    /// drift-summed spectrum's point of the same rank, after checking that the bins sum to that
    /// spectrum point for point.
    fn decode_drift(&self, fi: usize, si: usize, run0: u64) -> Result<DriftSpectra> {
        let f = &self.functions[fi];
        let Some((ix, cdt)) = &f.drift else {
            return Err(Error::Usage(format!("{} has no drift index", f.label())));
        };
        let ds = ix.scans.get(si).ok_or_else(|| {
            Error::Usage(format!("{} scan {} has no drift data", f.label(), si + 1))
        })?;
        let len = ds.byte_len();
        if len > MAX_SCAN_BYTES {
            return Err(Error::unsupported(
                WATERS_ID,
                format!("drift data of {len} bytes in one scan"),
                "Scans above 1 GiB are not read.",
            ));
        }
        let path = self.path.join(cdt);
        let mut h = self.fs.open(&path).map_err(|e| Error::io(&path, e))?;
        let bytes = read_range(&mut h, &path, ds.offset, len)?;
        if (bytes.len() as u64) < len {
            return Err(Error::corrupt_at(
                WATERS_ID,
                ds.offset,
                format!(
                    "{cdt}: scan {} runs past the end of the file (truncated)",
                    si + 1
                ),
            ));
        }
        let what = format!("drift bins of {} scan {}", f.label(), si + 1);
        let bins = decode_drift_scan(&bytes, ds).map_err(|e| {
            Error::unsupported(
                WATERS_ID,
                format!("{what}: {e}"),
                "Read the drift-summed spectra of run 0 instead.",
            )
        })?;
        let summed = self.spectrum_at(run0)?;
        let stored: Vec<(f64, f32)> = summed
            .mz
            .iter()
            .zip(&summed.intensity)
            .filter(|(_, i)| **i != 0.0)
            .map(|(&m, &i)| (m, i))
            .collect();
        let sums = sum_bins(&bins);
        if sums.len() != stored.len()
            || sums
                .values()
                .zip(&stored)
                .any(|(&s, &(_, i))| !is_stored_sum(s, f64::from(i)))
        {
            return Err(Error::unsupported(
                WATERS_ID,
                format!(
                    "{what}: the bins ({} points) do not sum to the stored drift-summed spectrum ({} points)",
                    sums.len(),
                    stored.len()
                ),
                "Read the drift-summed spectra of run 0 instead.",
            ));
        }
        let mz_of: BTreeMap<u64, f64> = sums
            .keys()
            .copied()
            .zip(stored.iter().map(|p| p.0))
            .collect();
        Ok(bins
            .iter()
            .map(|b| {
                (
                    b.tof.iter().filter_map(|t| mz_of.get(t).copied()).collect(),
                    b.intensity.iter().map(|&v| v as f32).collect(),
                )
            })
            .collect())
    }

    /// Run-1 spectrum `k`: one drift bin of a scan, with its points.
    fn drift_spectrum(&mut self, k: u64) -> Result<Spectrum> {
        let mut sp = self.drift_meta(k)?;
        let (i, bin) = self.drift_locate(k)?;
        let (fi, si, _, run0) = self.drift_order[i];
        if self
            .drift_cache
            .as_ref()
            .is_none_or(|(key, _)| *key != (fi, si))
        {
            let d = self.decode_drift(fi, si, run0)?;
            self.drift_cache = Some(((fi, si), d));
        }
        let (mz, intensity) = self
            .drift_cache
            .as_ref()
            .and_then(|(_, d)| d.get(bin))
            .cloned()
            .unwrap_or_default();
        let tic: f64 = intensity.iter().map(|&v| f64::from(v)).sum();
        let base = mz
            .iter()
            .zip(&intensity)
            .fold(None::<(f64, f32)>, |acc, (&m, &v)| match acc {
                Some(a) if a.1 >= v => Some(a),
                _ => Some((m, v)),
            });
        sp.total_ion_current = Some(tic);
        sp.base_peak_mz = base.map(|b| b.0);
        sp.base_peak_intensity = base.map(|b| f64::from(b.1));
        sp.mz = mz;
        sp.intensity = intensity;
        Ok(sp)
    }

    /// Run 1: the drift bins of every drift-resolved scan, one spectrum each.
    fn drift_spectra_info(&self) -> SpectraInfo {
        let mut info = self.spectra_info();
        let funcs: Vec<&WatersFunction> = self
            .functions
            .iter()
            .filter(|f| f.is_spectral() && f.drift.is_some())
            .collect();
        info.index = 1;
        info.name = Some("drift bins".into());
        info.scan_count = self.drift_count();
        info.ms_levels = funcs
            .iter()
            .map(|f| f.ms_level())
            .collect::<BTreeSet<u32>>()
            .into_iter()
            .collect();
        let rts: Vec<f64> = self
            .drift_order
            .iter()
            .map(|&(fi, si, _, _)| f64::from(self.functions[fi].scans[si].rt_min) * 60.0)
            .collect();
        info.rt_range_s = match (rts.first(), rts.last()) {
            (Some(&a), Some(&b)) => Some([a, b]),
            _ => None,
        };
        info.extra.remove("stored_spectra");
        info.extra.insert(
            "drift_resolved".into(),
            json!(if self.extern_info.sonar {
                "SONAR quadrupole steps"
            } else {
                "ion mobility drift time"
            }),
        );
        info.extra.insert(
            "functions".into(),
            json!(
                funcs
                    .iter()
                    .map(|f| json!({
                        "function": f.number,
                        "kind": f.kind,
                        "ms_level": f.ms_level(),
                        "scans": f.drift.as_ref().map_or(0, |(ix, _)| ix.scans.len()),
                        "bins_per_scan": f.drift.as_ref().map_or(0, |(ix, _)| ix.bins),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        info
    }

    fn spectra_info(&self) -> SpectraInfo {
        let rts: Vec<f64> = self
            .order
            .iter()
            .map(|&(f, s)| f64::from(self.functions[f].scans[s].rt_min) * 60.0)
            .collect();
        let rt_range_s = match (rts.first(), rts.last()) {
            (Some(&a), Some(&b)) => Some([a, b]),
            _ => None,
        };
        let spectral: Vec<&WatersFunction> =
            self.functions.iter().filter(|f| f.is_spectral()).collect();
        let levels: BTreeSet<u32> = spectral.iter().map(|f| f.ms_level()).collect();
        let mut extra = self.base_extra();
        let pols: BTreeSet<String> = spectral
            .iter()
            .map(|f| f.polarity.clone().unwrap_or_else(|| "unknown".into()))
            .collect();
        extra.insert("polarities".into(), json!(pols));
        extra.insert(
            "functions".into(),
            json!(
                spectral
                    .iter()
                    .map(|f| json!({
                        "function": f.number,
                        "kind": f.kind,
                        "ms_level": f.ms_level(),
                        "scans": f.scans.len(),
                        "bytes_per_value": f.bytes_per_value,
                        "lock_mass_reference": f.is_reference(),
                        "scan_window_mz": f.scan_window(),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        if let Some(m) = self.extern_info.lock_mass {
            extra.insert("lock_mass".into(), json!(m));
        }
        extra.insert(
            "stored_spectra".into(),
            json!(if spectral.iter().all(|f| f.bytes_per_value == Some(12)) {
                "centroid"
            } else {
                "mixed"
            }),
        );
        extra.insert(
            "method_summary".into(),
            json!({
                "instrument_method": self.header_value("MS Method"),
                "inlet_method": self.header_value("Inlet Method"),
            }),
        );
        SpectraInfo {
            index: 0,
            name: self.header_value("Acquired Name").or_else(|| {
                self.path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
            }),
            scan_count: self.order.len() as u64,
            ms_levels: levels.into_iter().collect(),
            rt_range_s,
            extra,
        }
    }
}

impl WatersRawDataset {
    /// Instrument, software, start time and acquisition type, as the file states them.
    pub fn info(&self) -> RunInfo {
        let (instrument_model, serial_number) = self.instrument();
        let mass: Vec<&WatersFunction> = self
            .functions
            .iter()
            .filter(|f| !f.is_reference() && !f.is_pda())
            .collect();
        let mut info = RunInfo::default();
        info.instrument_model = instrument_model;
        info.serial_number = serial_number;
        info.start_time = self.acquired_at();
        info.software = vec![Software::new(
            "MassLynx",
            self.extern_info.software_version.clone(),
        )];
        if !mass.is_empty() && mass.iter().all(|f| f.is_mrm()) {
            info.acquisition = AcquisitionType::Srm;
        }
        info
    }

    /// Number of spectra [`read_spectrum`](Self::read_spectrum) gives in run 0 (the drift bins of run 1 are the
    /// same data, split). This counts native reads,
    /// not the spectra of the `rawbridge` crate.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// True when there is no spectrum to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Run 0, the spectra of the scanning functions merged by time, and run 1, their drift bins
    /// when the data are drift-resolved. Empty when no function is a scanning one.
    pub fn runs(&self) -> Vec<SpectraInfo> {
        let mut runs = Vec::new();
        if !self.order.is_empty() {
            runs.push(self.spectra_info());
            if self.drift_count() > 0 {
                runs.push(self.drift_spectra_info());
            }
        }
        runs
    }

    /// The sampled signals: functions with evenly spaced scans, analog channels, photodiode
    /// arrays, and TIC and base peak over run 0.
    pub fn traces(&self) -> Vec<TraceInfo> {
        self.trace_map()
            .iter()
            .enumerate()
            .filter_map(|(t, k)| match *k {
                TraceKind::Function(i) => self.function_trace(t as u32, &self.functions[i]),
                TraceKind::Analog(i) => self.analog_trace(t as u32, &self.analog[i]),
                TraceKind::Pda(i) => self.pda_trace(t as u32, &self.functions[i]),
                TraceKind::Tic => Some(self.ms_trace(t as u32, false)),
                TraceKind::Bpc => Some(self.ms_trace(t as u32, true)),
            })
            .collect()
    }

    /// Samples `first_sample..` (at most `max_samples`) of trace `index` of [`traces`](Self::traces);
    /// `sweep` is 0. The first channel is the time in seconds where a trace has one.
    pub fn read_trace(
        &mut self,
        index: u32,
        sweep: u32,
        first_sample: u64,
        max_samples: u64,
    ) -> Result<Trace> {
        let map = self.trace_map();
        let &kind = map.get(index as usize).ok_or_else(|| {
            Error::Usage(format!("trace {index} out of range ({} traces)", map.len()))
        })?;
        if sweep != 0 {
            return Err(Error::Usage(format!(
                "sweep {sweep} out of range (one sweep)"
            )));
        }
        let total = match kind {
            TraceKind::Function(i) => self.functions[i].scans.len(),
            TraceKind::Analog(i) => self.analog[i].points.len(),
            TraceKind::Pda(i) => self.functions[i].scans.len(),
            TraceKind::Tic | TraceKind::Bpc => self.order.len(),
        } as u64;
        if first_sample > total {
            return Err(Error::Usage(format!(
                "first sample {first_sample} past the end ({total})"
            )));
        }
        let n = max_samples.min(total - first_sample) as usize;
        let a = first_sample as usize;
        let channels = match kind {
            TraceKind::Analog(i) => {
                vec![
                    self.analog[i].points[a..a + n]
                        .iter()
                        .map(|p| f64::from(p.1))
                        .collect(),
                ]
            }
            TraceKind::Function(i) => {
                let f = self.functions[i].clone();
                self.function_values(&f, a, n)?
            }
            TraceKind::Pda(i) => {
                let f = &self.functions[i];
                let width = self.pda_wavelengths(f).map_or(0, |w| w.len());
                let mut ch = vec![Vec::with_capacity(n); width + 1];
                for s in &f.scans[a..a + n] {
                    ch[0].push(f64::from(s.rt_min) * 60.0);
                    let (pairs, _) = self.raw_pairs(f, s)?;
                    for (k, c) in ch.iter_mut().skip(1).enumerate() {
                        c.push(pairs.get(k).map_or(f64::NAN, |p| p.1));
                    }
                }
                ch
            }
            TraceKind::Tic => {
                let rows = &self.order[a..a + n];
                vec![
                    rows.iter()
                        .map(|&(f, s)| f64::from(self.functions[f].scans[s].rt_min) * 60.0)
                        .collect(),
                    rows.iter()
                        .map(|&(f, s)| f64::from(self.functions[f].scans[s].stored_tic))
                        .collect(),
                ]
            }
            TraceKind::Bpc => {
                let mut t = Vec::with_capacity(n);
                let mut v = Vec::with_capacity(n);
                for i in a..a + n {
                    let sp = self.spectrum_at(i as u64)?;
                    // every MassLynx scan index row stores its time
                    t.push(sp.rt_s.unwrap_or(f64::NAN));
                    v.push(sp.base_peak_intensity.unwrap_or(0.0));
                }
                vec![t, v]
            }
        };
        Ok(Trace {
            trace: index,
            sweep: 0,
            first_sample,
            channels,
        })
    }

    /// Spectrum `spectrum` (0-based) of run `index` of [`runs`](Self::runs).
    pub fn read_spectrum(&mut self, index: u32, spectrum: u64) -> Result<Spectrum> {
        if index == 1 && self.drift_count() > 0 {
            return self.drift_spectrum(spectrum);
        }
        if index != 0 || self.order.is_empty() {
            return Err(Error::Usage(if self.order.is_empty() {
                "this .raw directory holds no scanning (full-scan) function; MRM/SIR values are tables".to_string()
            } else {
                format!(
                    "run {index} does not exist (run 0: spectra; run 1, when the data are drift-resolved: drift bins)"
                )
            }));
        }
        self.spectrum_at(spectrum)
    }

    /// Index of the spectrum with scan number `scan_number` in run `run`.
    pub fn find_spectrum(&mut self, run: u32, scan_number: u64) -> Result<Option<u64>> {
        if run == 1 {
            // Per-bin scan numbers count within a function; the lowest-numbered one wins.
            let Some(&(first, ..)) = self
                .drift_order
                .iter()
                .min_by_key(|e| self.functions[e.0].number)
            else {
                return Ok(None);
            };
            let bins = self.functions[first]
                .drift
                .as_ref()
                .map_or(0, |(ix, _)| ix.bins) as u64;
            if bins == 0 || scan_number == 0 {
                return Ok(None);
            }
            let (si, bin) = ((scan_number - 1) / bins, (scan_number - 1) % bins);
            return Ok(self
                .drift_order
                .iter()
                .find(|&&(f, s, _, _)| f == first && s as u64 == si)
                .map(|&(_, _, start, _)| start + bin));
        }
        if run != 0 {
            return Ok(None);
        }
        // Scan numbers count per function; the lowest-numbered spectral function wins.
        let Some(first) = self.functions.iter().position(WatersFunction::is_spectral) else {
            return Ok(None);
        };
        Ok(self
            .order
            .iter()
            .position(|&(f, s)| f == first && s as u64 + 1 == scan_number)
            .map(|i| i as u64))
    }
}
