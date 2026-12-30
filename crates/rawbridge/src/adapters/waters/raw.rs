// The answers pwiz gets from the MassLynx raw data API (pwiz `RawData`, `Info`, `Reader`,
// `ChromatogramReader`), reconstructed from the Waters `.raw` directory files. The file layouts
// come from rawbridge-waters, a fork of OpenReadout openreadout-waters (MIT OR Apache-2.0), whose
// `WatersRawDataset::raw_points` gives each scan's stored points. Everything else here is reconstructed from black-box study
// of the pwiz corpus files and msconvert 3.0.26121 output; every rule names the fixture it was
// verified on in docs/differences/reader-waters.md. Rules outside the verified conditions fail
// closed with `rawbridge_msdata::io::Error::Unsupported`.

//! The MassLynx data the Waters reader needs, read from the `.raw` directory.

use crate::adapters::waters::detail;
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::warn;
use rawbridge_waters::drift::{DriftBin, decode_drift_scan, is_stored_sum, sum_bins};
use rawbridge_waters::layout::{CHRO_HEADER, FLAG_WIDE_CALIBRATED, parse_chroms};
use rawbridge_waters::{
    Calibration, FUNCTION_MRM, WatersFunction, WatersRawDataset, decode_packed16, decode_packed32,
    decode_value6, parse_extern, parse_header_txt,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Bytes of one `_FUNCTNS.INF` function record.
const FUNCTION_RECORD: usize = 416;

/// Index flag bit seen only on the `_FUNCnnn.IDX` records of MassLynx-SDK-written fixtures
/// (flags 0x101, DDA_IsolationWindow.raw and Minimal_DDA.raw). The vendor library drops the
/// first stored point of those scans.
const FLAG_SDK_FIRST_POINT_DROPPED: u16 = 0x001;

/// Points of one spectrum as the vendor library returns them (single precision).
pub(crate) type Points = (Vec<f32>, Vec<f32>);

pub(crate) fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}

pub(crate) fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

/// `--ddaProcessing` merge distance (m/z): between 1.5e-5 (merged) and 3.1e-5 (kept apart) on
/// ATEHLSTLSEK_LM_684.3469.raw; see `RawData::read_dda_merged_scan`.
pub(crate) const DDA_MERGE_MZ: f64 = 2e-5;
/// `--ddaProcessing` intensity floor of merged spectra: between 1.33 (reported as 0) and 2.36
/// (kept) on ATEHLSTLSEK_LM_684.3469.raw.
pub(crate) const DDA_MIN_INTENSITY: f32 = 2.0;

/// Lock mass scans within this time (min) of one are summed to measure its lock mass peak.
const LOCK_MASS_WINDOW_MIN: f32 = 5.0;
/// Part of a lock mass peak's height above its foot that is left out of its centroid.
const LOCK_MASS_CENTROID_CUT: f64 = 0.2;
/// pwiz gives no factor for a weak lock mass peak. Its limit is not known exactly: summed peaks up
/// to `LOCK_MASS_IGNORED` counts were always left out, and peaks of at least half of
/// `LOCK_MASS_ACCEPTED` counts per summed scan always used. A peak in between is refused.
const LOCK_MASS_IGNORED: f64 = 900.0;
const LOCK_MASS_ACCEPTED: f64 = 2200.0;

/// Retention time (min) and factor (reference / measured m/z) of the lock mass scans.
#[derive(Debug)]
pub(crate) struct LockMassFactors(Vec<(f32, f32)>);

impl LockMassFactors {
    /// `scans`: retention time and the points around the reference of every lock mass scan. A
    /// scan without a peak in its window, or with a weak one, gets no factor.
    fn new(
        scans: &[(f32, Vec<(f64, f64)>)],
        reference: f32,
    ) -> std::result::Result<LockMassFactors, String> {
        let mut factors = Vec::new();
        for &(rt, _) in scans {
            let mut sum: BTreeMap<u64, f64> = BTreeMap::new();
            let mut summed = 0u32;
            for (t, points) in scans {
                if (t - rt).abs() <= LOCK_MASS_WINDOW_MIN {
                    summed += 1;
                    for &(mz, intensity) in points {
                        // positive numbers sort like their bits
                        *sum.entry(mz.to_bits()).or_default() += intensity;
                    }
                }
            }
            let sum: Vec<(f64, f64)> = sum.iter().map(|(&m, &i)| (f64::from_bits(m), i)).collect();
            let Some((mz, height)) = lock_mass_centroid(&sum) else {
                continue;
            };
            if height <= LOCK_MASS_IGNORED {
                continue;
            }
            if height < LOCK_MASS_ACCEPTED * f64::from(summed) {
                return Err(format!(
                    "the lock mass peak at {rt} min is weak ({height} counts in {summed} scans); whether pwiz uses it is unverified"
                ));
            }
            // the measured m/z is rounded to single precision first
            factors.push((rt, reference / mz as f32));
        }
        Ok(LockMassFactors(factors))
    }

    /// The factor at `rt` (min): linear between the lock mass scans around it, in single
    /// precision; the first or last one's outside them.
    pub(crate) fn at(&self, rt: f32) -> f32 {
        let k = self.0.partition_point(|p| p.0 <= rt);
        if k == 0 {
            return self.0[0].1;
        }
        let (t0, f0) = self.0[k - 1];
        let Some(&(t1, f1)) = self.0.get(k) else {
            return f0;
        };
        let (t0, f0, t1, f1) = (f64::from(t0), f64::from(f0), f64::from(t1), f64::from(f1));
        (f0 + (f1 - f0) * (f64::from(rt) - t0) / (t1 - t0)) as f32
    }
}

/// The m/z and height of the tallest peak of `points` (ascending m/z). The m/z is the mean of the contiguous points
/// higher than a fifth of the way from the peak's foot to its top, weighted by their height above
/// that level. The foot is the lower of the two points where the peak stops falling. `None`
/// when the tallest point is not a local maximum.
fn lock_mass_centroid(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut top = 0;
    for (k, p) in points.iter().enumerate() {
        if p.1 > points[top].1 {
            top = k;
        }
    }
    if top == 0 || top + 1 >= points.len() || points[top].1 <= 0.0 {
        return None;
    }
    let (mut a, mut b) = (top, top);
    while a > 0 && points[a - 1].1 <= points[a].1 {
        a -= 1;
    }
    while b + 1 < points.len() && points[b + 1].1 <= points[b].1 {
        b += 1;
    }
    let foot = points[a].1.min(points[b].1);
    let level = foot + LOCK_MASS_CENTROID_CUT * (points[top].1 - foot);
    let (mut a, mut b) = (top, top);
    while a > 0 && points[a - 1].1 > level {
        a -= 1;
    }
    while b + 1 < points.len() && points[b + 1].1 > level {
        b += 1;
    }
    let (mut weighted, mut weight) = (0.0, 0.0);
    for &(mz, intensity) in &points[a..=b] {
        weighted += mz * (intensity - level);
        weight += intensity - level;
    }
    (weight > 0.0).then(|| (weighted / weight, points[top].1))
}

/// How many times the span of a scan's non-zero points its grid line may be extended to the
/// farthest stored point. Stored masses are within 0.02 of an index, so a line extended this far
/// stays well within half an index and cannot place a point on a neighbouring one.
const MAX_GRID_REACH: f64 = 10.0;

/// The line that maps the square root of a stored mass to a time-of-flight index.
#[derive(Debug, Clone, Copy, PartialEq)]
struct IndexGrid {
    /// An index on the line and the square root of its stored mass.
    index: f64,
    root: f64,
    /// Square root of the stored mass per index.
    slope: f64,
}

impl IndexGrid {
    fn index_of(&self, stored: f64) -> f64 {
        self.index + (stored.sqrt() - self.root) / self.slope
    }

    fn stored_mass(&self, index: f64) -> f64 {
        (self.root + self.slope * (index - self.index)).powi(2)
    }
}

/// One scan's drift bins and drift-summed points.
struct DriftScanData {
    bins: Vec<DriftBin>,
    /// (stored mass, calibrated m/z, intensity)
    summed: Vec<(f64, f64, f64)>,
    /// Position in `summed` and time-of-flight index of each non-zero point.
    nonzero: Vec<(usize, i64)>,
}

impl DriftScanData {
    /// The bins' non-zero points only.
    fn nonzero_bins(&self) -> Vec<Points> {
        let mz_of: BTreeMap<i64, f64> = self
            .nonzero
            .iter()
            .map(|&(k, t)| (t, self.summed[k].1))
            .collect();
        self.bins
            .iter()
            .map(|b| {
                b.tof
                    .iter()
                    .zip(&b.intensity)
                    .filter_map(|(&t, &v)| Some((*mz_of.get(&(t as i64))? as f32, v as f32)))
                    .unzip()
            })
            .collect()
    }

    /// The line through the scan's first and last non-zero points, whose indices the bins give,
    /// and how far it must be extended to reach every stored point, in spans of those two points.
    /// The first stored point frames the bins and is not used, as when it has no intensity.
    fn own_grid(&self) -> Option<(IndexGrid, f64)> {
        let on_grid = self.nonzero.iter().find(|p| p.0 > 0);
        let (&(kl, tl), &(kh, th)) = (on_grid?, self.nonzero.last()?);
        let root = |k: usize| self.summed[k].0.sqrt();
        let (lo, hi) = (root(kl), root(kh));
        if th <= tl || hi <= lo {
            return None;
        }
        let grid = IndexGrid {
            index: tl as f64,
            root: lo,
            slope: (hi - lo) / (th as f64 - tl as f64),
        };
        let beyond = (root(self.summed.len() - 1) - hi).max(lo - root(0));
        Some((grid, beyond / (hi - lo)))
    }

    /// The time-of-flight index of every summed point: the square root of the stored mass is
    /// linear in the index, and a point must lie within 0.05 of one (SONAR_Short.raw needs more
    /// than 0.01). The first point is the start of the acquisition range: it has index 0
    /// (within 0.01 on the grid in 545 scans of every local ion mobility run).
    fn place(&self, grid: &IndexGrid) -> std::result::Result<Vec<i64>, String> {
        let mut tof_of: Vec<i64> = vec![0; self.summed.len()];
        let mut nonzero = self.nonzero.iter().peekable();
        if let Some(&(_, index)) = nonzero.next_if(|p| p.0 == 0)
            && index != 0
        {
            return Err(format!("the first stored point has index {index}, not 0"));
        }
        for (k, point) in self.summed.iter().enumerate().skip(1) {
            let x = grid.index_of(point.0);
            let t = x.round();
            if !x.is_finite() || (x - t).abs() > 0.05 {
                return Err(format!(
                    "stored mass {} is off the square-root index grid (index {x})",
                    point.0
                ));
            }
            let t = t as i64;
            if let Some(&(_, index)) = nonzero.next_if(|p| p.0 == k)
                && index != t
            {
                return Err(format!(
                    "the non-zero point at index {index} does not fit between its neighbours"
                ));
            }
            if tof_of[k - 1] >= t {
                return Err(format!("summed point {k} does not follow index {t}"));
            }
            tof_of[k] = t;
        }
        Ok(tof_of)
    }
}

fn drift_error(function: i32, block: usize, what: String) -> Error {
    unsupported(format!(
        "[Reader_Waters] drift bins of function {} scan {}: {what}",
        function + 1,
        block + 1
    ))
}

/// One acquisition function (an entry of pwiz `FunctionIndexList()`).
#[derive(Debug)]
pub(crate) struct Function {
    /// 1-based function number (`_FUNCnnn`).
    pub number: u32,
    /// Index into `WatersRawDataset::functions()`.
    wf: usize,
    /// First word of the `_FUNCTNS.INF` record.
    pub code: u16,
    /// Acquisition mass range (`_FUNCTNS.INF` +0xA0 and +0x120, f32).
    pub mass_range: (f32, f32),
    /// `IsContinuum`: profile spectra.
    pub continuum: bool,
    /// Drift bins per scan (`GetDriftScanCount`); 0 for functions without drift data.
    pub drift_bins: usize,
}

impl Function {
    /// The MassLynx function type: the low 5 bits of the record code.
    pub fn function_type(&self) -> u16 {
        self.code & 0x1F
    }
    /// `GetIonMode` polarity: bit 0x20 of the record code marks negative-ion functions.
    pub fn is_negative(&self) -> bool {
        self.code & 0x20 != 0
    }
}

/// The decoded drift bins of one block: (m/z, intensity) per bin.
type DriftBlock = Arc<Vec<Points>>;

/// pwiz `RawData` for one `.raw` directory.
pub(crate) struct RawData {
    dir: PathBuf,
    ds: WatersRawDataset,
    /// pwiz `FunctionIndexList()`: functions with an index and a data file, in number order.
    pub functions: Vec<Function>,
    header: Vec<(String, String)>,
    /// `TryGetLockMassFunction` (0-based): the record whose code has bit 0x8000.
    pub lockmass_function: Option<i32>,
    /// `HasSONAR`.
    pub sonar: bool,
    /// The `_sonar.inf` quadrupole calibration, for SONAR acquisitions.
    sonar_calibration: Option<SonarCalibration>,
    /// The `mob_cal.csv` CCS calibration, where verified (`HasCcsCalibration`).
    pub ccs_calibration: Option<CcsCalibration>,
    /// Bytes 16..22 of every index record, per function (base peak, see `base_peak`).
    idx_tail: Vec<Vec<[u8; 6]>>,
    drift_cache: Mutex<Option<((usize, usize), DriftBlock)>>,
    /// The index grid of each function (by position) that has a scan too narrow to give its own;
    /// `None` when no scan of the function gives one.
    drift_grids: Mutex<BTreeMap<usize, Option<IndexGrid>>>,
    /// Lock mass factors by (reference m/z, tolerance), see `lock_mass_factors`.
    lock_masses: Mutex<BTreeMap<(u32, u32), Arc<LockMassFactors>>>,
    /// `_FUNCTNS.INF`.
    records: Vec<u8>,
    /// Pusher period (ms) per function, checked constant over the function's scans.
    pusher_period: Mutex<BTreeMap<i32, Option<f32>>>,
    /// Warnings given while spectra are read, each once.
    warned: Mutex<BTreeSet<String>>,
    /// Scans of functions that are not in `functions`, and why.
    pub(crate) left_out: Vec<(String, usize)>,
}

/// One warning that names the functions whose scans cannot be read because `_FUNCnnn.DAT` or
/// `_FUNCnnn.IDX` is missing. A function without scans or data loses nothing. msconvert leaves
/// out a function without its DAT file without a word, and fails without the IDX file.
fn warn_missing_files(dir: &Path, ds: &WatersRawDataset) -> Result<()> {
    let mut lost: BTreeMap<u32, String> = ds
        .functions()
        .iter()
        .filter(|f| f.dat_len.is_none() && !f.scans.is_empty())
        .map(|f| {
            let (n, scans) = (f.number, f.scans.len());
            (
                n,
                format!("function {n} ({scans} scans, no _FUNC{n:03}.DAT)"),
            )
        })
        .collect();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_uppercase();
        let number = name
            .strip_prefix("_FUNC")
            .and_then(|n| n.strip_suffix(".DAT"))
            .and_then(|n| n.parse::<u32>().ok());
        if let Some(n) = number
            && find_file(dir, &format!("_FUNC{n:03}.IDX")).is_none()
            && entry.metadata()?.len() > 0
        {
            let why = format!("function {n} (unknown number of scans, no _FUNC{n:03}.IDX)");
            lost.insert(n, why);
        }
    }
    if !lost.is_empty() {
        let lost: Vec<String> = lost.into_values().collect();
        warn(&format!(
            "[Reader_Waters] files are missing, and the scans that need them are left out: {}",
            lost.join(", ")
        ));
    }
    Ok(())
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.file_name()
                    .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
        })
}

fn read_range(path: &Path, offset: u64, len: u64) -> Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    // Check the claimed range against the file before allocating for it: a corrupt index can
    // claim gigabytes.
    let size = f.metadata()?.len();
    if offset.checked_add(len).is_none_or(|end| end > size) {
        return Err(malformed(format!(
            "[Reader_Waters] {}: {len} bytes at {offset} run past the end of the file",
            path.display()
        )));
    }
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take(len).read_to_end(&mut buf)?;
    if (buf.len() as u64) < len {
        return Err(malformed(format!(
            "[Reader_Waters] {}: {len} bytes at {offset} run past the end of the file",
            path.display()
        )));
    }
    Ok(buf)
}

fn le_f32(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The `%g` string a `_FUNCnnn.STS` value travels through.
pub(crate) fn sts_stat_value(v: f32) -> f64 {
    rawbridge_msdata::model::lexical::format_g_msvc(f64::from(v), 6)
        .parse()
        .unwrap_or(f64::from(v))
}

/// The string an index-held `GetScanStat` value travels through: the vendor library prints the stored
/// single-precision value with six decimals (base peak m/z 785.834961 for the stored
/// 785.8349609375, MSe_Short.raw function 3).
pub(crate) fn scan_stat_value(v: f32) -> f64 {
    rawbridge_msdata::model::lexical::format_f_msvc(f64::from(v), 6)
        .parse()
        .unwrap_or(f64::from(v))
}

impl RawData {
    /// What the decoder reads of the instrument, software, start time and acquisition type.
    pub(crate) fn info(&self) -> rawbridge_core::RunInfo {
        self.ds.info()
    }

    /// Whether `_extern.inf` names a data-dependent function (`TOF FAST DDA FUNCTION`).
    pub(crate) fn has_dda_function(&self) -> bool {
        let mut kinds = self.ds.functions().iter().filter_map(|f| f.kind.as_deref());
        kinds.any(|kind| kind.contains(" DDA "))
    }

    pub(crate) fn open(dir: &Path) -> Result<RawData> {
        let ds = WatersRawDataset::open(dir).map_err(|e| {
            let msg = format!("[Reader_Waters] unable to open {}: {e}", dir.display());
            match e {
                rawbridge_waters::Error::Unsupported { .. } => unsupported(msg),
                _ => malformed(msg),
            }
        })?;
        let header = find_file(dir, "_HEADER.TXT")
            .map(std::fs::read)
            .transpose()?
            .map(|b| parse_header_txt(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        // `analog_channels` has its own rules, and its own warnings, for `_CHRO*` files
        let analog = |w: &str| w.to_ascii_uppercase().starts_with("_CHRO");
        for w in ds.warnings().iter().filter(|w| !analog(w)) {
            warn(&format!("[Reader_Waters] {w}"));
        }
        // an unreadable file is among the warnings above
        let extern_text = find_file(dir, "_extern.inf")
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let extern_info = extern_text.as_deref().map(parse_extern).unwrap_or_default();
        let has_drift = ds.functions().iter().any(|f| f.drift.is_some());
        if has_drift {
            check_sonar_mode(
                extern_text.as_deref(),
                find_file(dir, "_sonar.inf").is_some(),
            )?;
        }
        let records = find_file(dir, "_FUNCTNS.INF")
            .map(std::fs::read)
            .transpose()?
            .unwrap_or_default();
        let record = |n: u32| -> Option<&[u8]> {
            let at = (n as usize).checked_sub(1)? * FUNCTION_RECORD;
            records.get(at..at + FUNCTION_RECORD)
        };

        let lockmass_function = (1..=(records.len() / FUNCTION_RECORD) as u32)
            .find(|&n| record(n).is_some_and(|r| u16::from_le_bytes([r[0], r[1]]) & 0x8000 != 0))
            .map(|n| n as i32 - 1);

        let mut left_out: Vec<(String, usize)> = ds
            .left_out_references()
            .iter()
            .map(|&(_, scans)| {
                let why = "Waters lock mass scans of a function without a known calibration";
                (why.into(), scans)
            })
            .collect();
        warn_missing_files(dir, &ds)?;
        let mut functions = Vec::new();
        let mut idx_tail = Vec::new();
        for (wf, f) in ds.functions().iter().enumerate() {
            if f.dat_len.is_none() {
                left_out.push((
                    "Waters scans of a function without its _FUNCnnn.DAT file".into(),
                    f.scans.len(),
                ));
                continue;
            }
            let Some(r) = record(f.number) else {
                return Err(malformed(format!(
                    "[Reader_Waters] _FUNC{:03}.DAT has no _FUNCTNS.INF record",
                    f.number
                )));
            };
            let code = u16::from_le_bytes([r[0], r[1]]);
            let mass_range = (le_f32(r, 0xA0), le_f32(r, 0x120));
            // Without its `.cdt` and `.ind` files the function gives its drift-summed scans, as in
            // msconvert; the decoder's warnings say so.
            let drift_bins = f.drift.as_ref().map_or(0, |(ix, _)| ix.bins);
            if f.scans.is_empty() {
                warn(&format!(
                    "[Reader_Waters] function {} has no scans",
                    f.number
                ));
            }
            if detail::translate_function_type(code & 0x1F).is_none() {
                warn(&format!(
                    "[Reader_Waters] Unable to translate function type \"{}\": function {} ({} scans) is left out",
                    detail::untranslated_name(code & 0x1F),
                    f.number,
                    f.scans.len()
                ));
            }
            // Without scan statistics pwiz's MSe rule (the collision energy of function 2)
            // cannot tell MS2 from MS1.
            if f.number == 2
                && matches!(code & 0x1F, 0 | 18)
                && lockmass_function != Some(1)
                && f.stats_layout.is_none()
            {
                return Err(unsupported(
                    "[Reader_Waters] _FUNC002.STS is missing, so the MS level of function 2 is unknown",
                ));
            }
            let idx = find_file(dir, &format!("_FUNC{:03}.IDX", f.number))
                .map(std::fs::read)
                .transpose()?
                .unwrap_or_default();
            let tails = (0..f.scans.len())
                .map(|i| {
                    let at = i * f.idx_record_len + 16;
                    idx.get(at..at + 6)
                        .map(|b| b.try_into().expect("6 bytes"))
                        .unwrap_or([0; 6])
                })
                .collect();
            idx_tail.push(tails);
            functions.push(Function {
                number: f.number,
                wf,
                code,
                mass_range,
                continuum: is_continuum(f),
                drift_bins,
            });
        }
        let synapt_g2_si = header
            .iter()
            .any(|(k, v)| k == "Instrument" && v.starts_with("SYNAPTG2-Si#"));
        let ccs_calibration = (synapt_g2_si && !extern_info.sonar)
            .then(|| CcsCalibration::read(dir))
            .flatten();
        Ok(RawData {
            dir: dir.to_path_buf(),
            ds,
            functions,
            header,
            lockmass_function,
            sonar: extern_info.sonar,
            sonar_calibration: if extern_info.sonar {
                SonarCalibration::read(dir)
                    .map_err(|e| warn(&format!("{e} and left out")))
                    .ok()
            } else {
                None
            },
            ccs_calibration,
            idx_tail,
            drift_cache: Mutex::new(None),
            drift_grids: Mutex::new(BTreeMap::new()),
            lock_masses: Mutex::new(BTreeMap::new()),
            records,
            pusher_period: Mutex::new(BTreeMap::new()),
            warned: Mutex::new(BTreeSet::new()),
            left_out,
        })
    }

    fn warn_once(&self, msg: String) {
        let mut warned = self.warned.lock().expect("warnings");
        if !warned.contains(&msg) {
            warn(&msg);
            warned.insert(msg);
        }
    }

    /// Position in `functions` of the 0-based function number pwiz passes around.
    fn pos(&self, function: i32) -> Result<usize> {
        self.functions
            .iter()
            .position(|f| f.number as i32 == function + 1)
            .ok_or_else(|| malformed(format!("[Reader_Waters] no function {}", function + 1)))
    }

    pub(crate) fn function(&self, function: i32) -> Result<&Function> {
        Ok(&self.functions[self.pos(function)?])
    }

    fn wf(&self, function: i32) -> Result<&WatersFunction> {
        Ok(&self.ds.functions()[self.function(function)?.wf])
    }

    /// `GetHeaderProp`.
    pub(crate) fn header_prop(&self, name: &str) -> String {
        self.header
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// `Info.GetScansInFunction`.
    pub(crate) fn scans_in_function(&self, function: i32) -> Result<usize> {
        Ok(self.wf(function)?.scans.len())
    }

    /// `Info.GetRetentionTime` (minutes, single precision as stored in `_FUNCnnn.IDX`).
    pub(crate) fn retention_time(&self, function: i32, scan: usize) -> Result<f32> {
        self.wf(function)?
            .scans
            .get(scan)
            .map(|s| s.rt_min)
            .ok_or_else(|| {
                malformed(format!(
                    "[Reader_Waters] function {} has no scan {}",
                    function + 1,
                    scan + 1
                ))
            })
    }

    /// `TimesByFunctionIndex()[function]` and `TicByFunctionIndex()[function]`.
    pub(crate) fn times_and_tics(&self, function: i32) -> Result<(Vec<f32>, Vec<f32>)> {
        let f = self.wf(function)?;
        Ok(f.scans.iter().map(|s| (s.rt_min, s.stored_tic)).unzip())
    }

    /// The total ion current that [`index_stats`](Self::index_stats) rounds.
    pub(crate) fn stored_tic(&self, function: i32, scan: usize) -> Option<f32> {
        Some(self.wf(function).ok()?.scans.get(scan)?.stored_tic)
    }

    fn sdk_first_point_dropped(f: &WatersFunction) -> bool {
        f.scans
            .first()
            .is_some_and(|s| s.flags & FLAG_SDK_FIRST_POINT_DROPPED != 0)
    }

    /// The calibration applied to stored masses (none when the index flags the values as
    /// stored calibrated, or the polynomial is the identity).
    fn calibration(f: &WatersFunction) -> Option<&Calibration> {
        let stored_calibrated = f
            .scans
            .first()
            .is_some_and(|s| s.flags & FLAG_WIDE_CALIBRATED != 0);
        f.calibration
            .as_ref()
            .filter(|c| !stored_calibrated && !c.is_identity())
    }

    /// `GetScanStat` for the index-held items: TOTAL_ION_CURRENT, BASE_PEAK_MASS,
    /// BASE_PEAK_INTENSITY and PEAKS_IN_SCAN.
    pub(crate) fn index_stats(&self, function: i32, scan: usize) -> Result<IndexStats> {
        let p = self.pos(function)?;
        let f = &self.ds.functions()[self.functions[p].wf];
        let s = f.scans.get(scan).ok_or_else(|| {
            malformed(format!(
                "[Reader_Waters] function {} has no scan {}",
                function + 1,
                scan + 1
            ))
        })?;
        // Base peak: the six bytes after the retention time hold a 6-byte value (23-bit mass
        // base, 5-bit mass power, 4-bit intensity power, 16-bit intensity base), calibrated
        // like the scan's points (MSe_Short.raw, DDA_IsolationWindow.raw).
        if f.bytes_per_value == Some(2) {
            // MRM: bytes 0-1 are the stored word of the base-peak transition (bits 16-19 its
            // 1-based number), decoded like the MRM values, at m/z 0 (pwiz 3.0.26121
            // --srmAsSpectra on 160109_Mix1_calcurve_070 and public MTBLS209 QC10: all 7240
            // spectra equal).
            let t = &self.idx_tail[p][scan];
            let word = u16::from_le_bytes([t[0], t[1]]);
            let dropped = usize::from(Self::sdk_first_point_dropped(f));
            return Ok(IndexStats {
                tic: scan_stat_value(s.stored_tic.round_ties_even()),
                base_peak: Some((0.0, scan_stat_value(decode_packed16(word) as f32))),
                peaks: (s.count as usize).saturating_sub(dropped),
            });
        }
        let (mass, intensity) = decode_value6(&self.idx_tail[p][scan]).unwrap_or((0.0, 0.0));
        if intensity < 0.0 {
            self.warn_once(format!(
                "[Reader_Waters] function {}: a stored base peak intensity is negative; such scans get no base peak",
                function + 1
            ));
        }
        // Functions stored as 6-byte values keep 8 more fraction bits in the index's base peak
        // mass (160109_Mix1_calcurve_070.raw function 13: stored 0.9547160 -> 244.407257;
        // QC_LCMS2-2_23_268-1-1.raw function 3: 1.5310664 -> 391.953003 nm), scaled before the
        // calibration (public MTBLS209 QC10 function 10, calibration constant 0.0627: 162.870789).
        let mass = if f.bytes_per_value == Some(6) {
            mass * 256.0
        } else {
            mass
        };
        let mass = Self::calibration(f).map_or(mass, |c| c.apply(mass));
        let dropped = usize::from(Self::sdk_first_point_dropped(f));
        Ok(IndexStats {
            // The vendor library reports the TIC rounded to an integer, ties to even
            // (091204_NFDM_008.raw: 1478.5627 -> 1479; ATEHLSTLSEK_LM_684.3469.raw: 163408.5
            // -> 163408).
            tic: scan_stat_value(s.stored_tic.round_ties_even()),
            base_peak: (intensity >= 0.0).then(|| {
                (
                    scan_stat_value(mass as f32),
                    scan_stat_value(intensity as f32),
                )
            }),
            peaks: (s.count as usize).saturating_sub(dropped),
        })
    }

    /// `GetScanStat` for a `_FUNCnnn.STS` item, `None` when the function has no such item
    /// (the vendor library returns an empty string). Set Mass falls back to the unnamed item
    /// 77 of SDK-written files (DDA_IsolationWindow.raw), and it and Collision Energy to the names
    /// without a space of files of 2001 (MSV000069968). The value travels as `%g` text (six
    /// significant digits: set mass 1229.81 in 091204_NFDM_008.raw).
    pub(crate) fn sts_stat(&self, function: i32, scan: usize, name: &str) -> Result<Option<f64>> {
        Ok(self.stored_stat(function, scan, name)?.map(sts_stat_value))
    }

    /// The value [`sts_stat`](Self::sts_stat) rounds.
    pub(crate) fn stored_stat(
        &self,
        function: i32,
        scan: usize,
        name: &str,
    ) -> Result<Option<f32>> {
        let f = self.wf(function)?;
        let Some(l) = f.stats_layout.as_ref() else {
            return Ok(None);
        };
        Ok(l.named_field(name)
            .and_then(|x| l.value(&f.stats, scan, x))
            .map(|v| v as f32))
    }

    /// The stored single-precision Set Mass of a scan, as the MassLynx DDA processor reports it
    /// (`GetDDAScanInfo`): not rounded through `%g` text (ATEHLSTLSEK_LM_684.3469.raw function 2:
    /// 608.320617675781, where `GetScanStat` gives 608.321). `None` without the item.
    pub(crate) fn sts_set_mass(&self, function: i32, scan: usize) -> Result<Option<f32>> {
        let f = self.wf(function)?;
        let Some(l) = f.stats_layout.as_ref() else {
            return Ok(None);
        };
        Ok(l.set_mass_field()
            .and_then(|x| l.value(&f.stats, scan, x))
            .map(|v| v as f32))
    }

    /// `GetIsolationWindow`: the `[IsolationWindow]` `lowerOffset` and `upperOffset` of
    /// `_dda.inf` (DDA_IsolationWindow.raw: 1.05 and 2.30), `None` without the file or the
    /// section. A section without both numbers fails closed.
    pub(crate) fn dda_isolation_window(&self) -> Result<Option<(f32, f32)>> {
        let Some(path) = find_file(&self.dir, "_dda.inf") else {
            return Ok(None);
        };
        let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
        let mut section = String::new();
        let (mut lower, mut upper, mut seen) = (None, None, false);
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.to_string();
                seen |= section == "IsolationWindow";
            } else if section == "IsolationWindow"
                && let Some((key, value)) = line.split_once('=')
            {
                let value = value.trim().parse::<f32>().ok();
                match key.trim() {
                    "lowerOffset" => lower = value,
                    "upperOffset" => upper = value,
                    _ => {}
                }
            }
        }
        match (lower, upper) {
            (Some(l), Some(u)) => Ok(Some((l, u))),
            (None, None) if !seen => Ok(None),
            _ => {
                self.warn_once(format!(
                    "[Reader_Waters] {}: no lowerOffset and upperOffset under [IsolationWindow]; the isolation window offsets are left out",
                    path.display()
                ));
                Ok(None)
            }
        }
    }

    /// The set mass of a quadrupole product-ion (Daughters) function: the f32 at +0x18 of its
    /// `_FUNCTNS.INF` record, as `%g` text (160109_Mix1_calcurve_070.raw function 17: 602.795).
    pub(crate) fn daughter_set_mass(&self, function: i32) -> Result<f64> {
        Ok(sts_stat_value(self.stored_daughter_set_mass(function)?))
    }

    /// The value [`daughter_set_mass`](Self::daughter_set_mass) rounds.
    pub(crate) fn stored_daughter_set_mass(&self, function: i32) -> Result<f32> {
        let f = self.function(function)?;
        let at = (f.number as usize - 1) * FUNCTION_RECORD;
        Ok(le_f32(&self.records[at..at + FUNCTION_RECORD], 0x18))
    }

    /// The stored points of one scan as (stored mass, calibrated m/z, intensity), in double
    /// precision, sorted by m/z, without the first point the vendor library drops from
    /// SDK-written scans.
    fn decode_points(&self, function: i32, scan: usize) -> Result<Vec<(f64, f64, f64)>> {
        let fun = self.function(function)?;
        let f = &self.ds.functions()[fun.wf];
        if f.scans.get(scan).is_some_and(|s| s.count == 0) {
            return Ok(Vec::new());
        }
        if !matches!(f.bytes_per_value, Some(6 | 8 | 12)) {
            return Err(unsupported(format!(
                "[Reader_Waters] function {}: {:?}-byte values are not (mass, intensity) pairs",
                f.number, f.bytes_per_value
            )));
        }
        let raw = self.ds.raw_points(fun.wf, scan).map_err(|e| {
            malformed(format!(
                "[Reader_Waters] function {} scan {}: {e}",
                function + 1,
                scan + 1
            ))
        })?;
        let mut pts: Vec<(f64, f64, f64)> = raw
            .mass
            .into_iter()
            .zip(raw.mz)
            .zip(raw.intensity)
            .map(|((m, z), i)| (m, z, i))
            .collect();
        if !pts.windows(2).all(|w| w[0].1 <= w[1].1) {
            pts.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        if Self::sdk_first_point_dropped(f) && !pts.is_empty() {
            pts.remove(0);
        }
        Ok(pts)
    }

    /// `ReadScan(function, scan)` without centroiding.
    pub(crate) fn read_scan(&self, function: i32, scan: usize) -> Result<Points> {
        let points = self.decode_points(function, scan)?;
        Ok(drop_repeated_mz(
            points.into_iter().map(|(_, m, i)| (m as f32, i as f32)),
        ))
    }

    /// `GetDDAScan`: scans `first..=last` of `function` as the MassLynx DDA processor reports
    /// them. Several scans are merged, reconstructed from ATEHLSTLSEK_LM_684.3469.raw function
    /// 2 scans 1-5 (8328 points to 8306, all equal to the reference) and Minimal_DDA: the scans'
    /// points sorted by m/z; a point less than [`DDA_MERGE_MZ`] above the previous one is added
    /// to it and the sum takes its m/z (four pairs one ulp apart below m/z 256, 1.5e-5; pairs
    /// 3.1e-5 apart stay separate); intensities are summed in single precision. Then the floor
    /// [`DDA_MIN_INTENSITY`] applies to every spectrum, merged or not: in centroid data a value
    /// below it is reported as 0 (ATEHLSTLSEK 988.508: 1.33 becomes 0, 2.36 at 870.405 is
    /// kept); in profile data see [`dda_profile_floor`]. Both thresholds are bracketed, not known.
    pub(crate) fn read_dda_scan(
        &self,
        function: i32,
        first: usize,
        last: usize,
        continuum: bool,
    ) -> Result<Points> {
        let mut all: Vec<(f32, f32)> = Vec::new();
        for scan in first..=last {
            let (mz, intensity) = self.read_scan(function, scan)?;
            all.extend(mz.into_iter().zip(intensity));
        }
        let points = if last > first {
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f32, f32)> = Vec::with_capacity(all.len());
            for (mz, intensity) in all {
                match merged.last_mut() {
                    Some(prev) if f64::from(mz) - f64::from(prev.0) < DDA_MERGE_MZ => {
                        *prev = (mz, prev.1 + intensity);
                    }
                    _ => merged.push((mz, intensity)),
                }
            }
            merged
        } else {
            all
        };
        Ok(if continuum {
            dda_profile_floor(points)
        } else {
            points
                .into_iter()
                .map(|(mz, i)| (mz, if i < DDA_MIN_INTENSITY { 0.0 } else { i }))
                .collect()
        }
        .into_iter()
        .unzip())
    }

    /// `GetDriftTime(function, bin)` in milliseconds: the bin number times the pusher period
    /// (1000 / `Pusher Frequency` of the scan), in single precision (HDMSe_Short_noLM.raw,
    /// 0.069252081215 ms per bin at 14440 Hz). `ADC Pushes Per IMS Increment` of `_extern.inf` plays
    /// no part: msconvert 3.0.26121 gives the same times with 1, 2, 3 or no such line. `None`, with
    /// a warning, when the pusher period is unknown.
    pub(crate) fn drift_time(&self, function: i32, bin: usize) -> Result<Option<f64>> {
        let period = self.pusher_period(function)?;
        Ok(period.map(|p| f64::from(bin as f32 * p)))
    }

    /// 1000 / `Pusher Frequency`, which must be the same in every scan of the function (the
    /// vendor call takes no scan).
    fn pusher_period(&self, function: i32) -> Result<Option<f32>> {
        if let Some(&p) = self
            .pusher_period
            .lock()
            .expect("pusher cache")
            .get(&function)
        {
            return Ok(p);
        }
        let mut hz: std::result::Result<Option<f64>, &str> = Ok(None);
        for scan in 0..self.scans_in_function(function)? {
            let v = self
                .sts_stat(function, scan, "Pusher Frequency")?
                .filter(|&v| v.is_finite() && v > 0.0);
            hz = match (hz, v) {
                (Ok(Some(h)), Some(v)) if h != v => {
                    Err("the Pusher Frequency changes between scans")
                }
                (Ok(_), Some(v)) => Ok(Some(v)),
                (Ok(_), None) => Err("a scan has no Pusher Frequency"),
                (Err(e), _) => Err(e),
            };
            if hz.is_err() {
                break;
            }
        }
        let period = match hz {
            Ok(hz) => hz.map(|h| 1000.0f32 / h as f32),
            Err(why) => {
                self.warn_once(format!(
                    "[Reader_Waters] function {}: {why}; its spectra get no drift time",
                    function + 1
                ));
                None
            }
        };
        self.pusher_period
            .lock()
            .expect("pusher cache")
            .insert(function, period);
        Ok(period)
    }

    /// `GetCompressedDataClusterForBlock(function, block).ReadScan(function, block, bin)` for
    /// every bin of the block.
    ///
    /// `_funcNNN.cdt` holds only the non-zero points of each bin as time-of-flight indices;
    /// their m/z is the m/z of the drift-summed `_FUNCnnn.DAT` point with the same index. The
    /// vendor library pads each run of consecutive indices with a zero-intensity point on
    /// each side (one shared point when two runs are two indices apart) and frames a
    /// non-empty bin with the summed spectrum's first point and the index after its last
    /// point (HDMSe_Short_noLM.raw: 353 of 400 bins non-empty, all framed by 49.979782 and
    /// 2000.115967; also HDDDA_Short_noLM, HDMRM_Short_noLM and SONAR_Short). Zero points come
    /// from the summed spectrum; the closing frame point's m/z comes from the fitted index
    /// line (within the 1e-5 tolerance, not bit for bit). The first point has index 0: a run that
    /// starts there has no zero point before it, and one from index 1 shares it (public
    /// MSV000094672). Where the zero points cannot be placed, the scan's bins hold their non-zero
    /// points only, with a warning.
    pub(crate) fn drift_block(&self, function: i32, block: usize) -> Result<DriftBlock> {
        let p = self.pos(function)?;
        let key = (p, block);
        if let Some((k, d)) = self.drift_cache.lock().expect("drift cache").as_ref()
            && *k == key
        {
            return Ok(d.clone());
        }
        let d = Arc::new(self.decode_drift_block(function, block)?);
        *self.drift_cache.lock().expect("drift cache") = Some((key, d.clone()));
        Ok(d)
    }

    /// The drift bins of a scan and its drift-summed DAT points, checked against each other.
    fn drift_scan(&self, function: i32, block: usize) -> Result<DriftScanData> {
        let f = self.wf(function)?;
        let fail = |what: String| drift_error(function, block, what);
        let Some((ix, cdt)) = &f.drift else {
            return Err(fail("no drift index".into()));
        };
        let ds = ix
            .scans
            .get(block)
            .ok_or_else(|| fail("the drift index has no entry for this scan".into()))?;
        let bytes = read_range(&self.dir.join(cdt), ds.offset, ds.byte_len())?;
        let bins = decode_drift_scan(&bytes, ds).map_err(fail)?;

        // Map time-of-flight index -> m/z from the drift-summed spectrum.
        let summed = self.decode_points(function, block)?;
        let sums = sum_bins(&bins);
        let nonzero: Vec<usize> = (0..summed.len()).filter(|&k| summed[k].2 != 0.0).collect();
        if nonzero.len() != sums.len()
            || nonzero
                .iter()
                .zip(sums.values())
                .any(|(&k, &s)| !is_stored_sum(s, summed[k].2))
        {
            return Err(fail(format!(
                "the bins ({} points) do not sum to the drift-summed spectrum ({} points)",
                sums.len(),
                nonzero.len()
            )));
        }
        let nonzero = nonzero
            .iter()
            .zip(sums.keys())
            .map(|(&k, &t)| (k, t as i64))
            .collect();
        Ok(DriftScanData {
            bins,
            summed,
            nonzero,
        })
    }

    /// The index grid of a function, for scans whose own non-zero points are too few or too close
    /// together to give it: that of its first scan whose non-zero points span at least the
    /// distance to its farthest stored point, else of the scan with the best such ratio.
    ///
    /// All scans of a function share one grid: against one line per function, every point of the
    /// SYNAPT XS runs of PXD028735 and of the pwiz ion-mobility fixtures lies within 0.05 of an
    /// index.
    fn drift_grid(&self, function: i32) -> Result<Option<IndexGrid>> {
        let p = self.pos(function)?;
        if let Some(g) = self.drift_grids.lock().expect("drift grids").get(&p) {
            return Ok(*g);
        }
        let mut best: Option<(f64, IndexGrid)> = None;
        for block in 0..self.scans_in_function(function)? {
            // an unreadable scan reports its own error when it is read
            let Ok(scan) = self.drift_scan(function, block) else {
                continue;
            };
            let Some((grid, reach)) = scan.own_grid() else {
                continue;
            };
            if reach <= MAX_GRID_REACH
                && best.is_none_or(|(r, _)| reach < r)
                && scan.place(&grid).is_ok()
            {
                best = Some((reach, grid));
                if reach <= 1.0 {
                    break;
                }
            }
        }
        let grid = best.map(|(_, g)| g);
        self.drift_grids
            .lock()
            .expect("drift grids")
            .insert(p, grid);
        Ok(grid)
    }

    /// The factors pwiz's `ApplyLockMass(reference, tolerance)` gives for spectra of `function`.
    ///
    /// The rule was found from pwiz's output only (`lmgt.inf`, which it writes, and the corrected
    /// spectra); docs/differences/filters-lockmass.md has the evidence. Runs outside that evidence
    /// fail closed: no lock mass function, centroid or already corrected data, another polarity.
    pub(crate) fn lock_mass_factors(
        &self,
        function: i32,
        reference: f64,
        tolerance: f64,
    ) -> Result<Arc<LockMassFactors>> {
        let refuse = |why: String| {
            unsupported(format!(
                "[Reader_Waters] lockmass correction (lockmassRefiner): {why}"
            ))
        };
        let Some(lock) = self.lockmass_function else {
            return Err(refuse("the run has no lock mass function".into()));
        };
        let (f, l) = (self.function(function)?, self.function(lock)?);
        for g in [f, l] {
            if !g.continuum {
                return Err(refuse(format!(
                    "function {} holds centroid data, for which the correction is not reconstructed",
                    g.number
                )));
            }
        }
        if self.sonar {
            return Err(refuse("SONAR data are unverified".into()));
        }
        for (n, g) in [(function, f), (lock, l)] {
            if Self::calibration(self.wf(n)?).is_none() {
                return Err(refuse(format!(
                    "function {} is stored calibrated, so it may be corrected already",
                    g.number
                )));
            }
        }
        if f.is_negative() != l.is_negative() {
            return Err(refuse(format!(
                "function {} and the lock mass function {} differ in polarity",
                f.number, l.number
            )));
        }
        let (reference, tolerance) = (reference as f32, tolerance as f32);
        let key = (reference.to_bits(), tolerance.to_bits());
        if let Some(c) = self.lock_masses.lock().expect("lock masses").get(&key) {
            return Ok(c.clone());
        }
        let (lo, hi) = (
            f64::from(reference) - f64::from(tolerance),
            f64::from(reference) + f64::from(tolerance),
        );
        let mut scans = Vec::new();
        for scan in 0..self.scans_in_function(lock)? {
            let points = self.decode_points(lock, scan)?;
            let near = points
                .iter()
                .map(|p| (f64::from(p.1 as f32), p.2))
                .filter(|p| p.0 >= lo && p.0 <= hi)
                .collect();
            scans.push((self.retention_time(lock, scan)?, near));
        }
        let factors = LockMassFactors::new(&scans, reference).map_err(refuse)?;
        if factors.0.is_empty() {
            return Err(refuse(format!(
                "no lock mass scan has a peak at m/z {reference} +- {tolerance}"
            )));
        }
        let factors = Arc::new(factors);
        self.lock_masses
            .lock()
            .expect("lock masses")
            .insert(key, factors.clone());
        Ok(factors)
    }

    fn decode_drift_block(&self, function: i32, block: usize) -> Result<Vec<Points>> {
        let scan = self.drift_scan(function, block)?;
        if scan.nonzero.is_empty() {
            // no ions: every bin is empty
            return Ok(vec![(Vec::new(), Vec::new()); scan.bins.len()]);
        }
        self.padded_bins(function, &scan).or_else(|why| {
            self.warn_once(format!(
                "[Reader_Waters] function {}: the zero-intensity points of some drift bins cannot be placed and are left out, so peak picking misses peaks there (first at scan {}: {why})",
                function + 1,
                block + 1
            ));
            Ok(scan.nonzero_bins())
        })
    }

    /// The bins of a scan with the zero-intensity points the vendor library adds; the reason when
    /// they cannot be placed.
    fn padded_bins(
        &self,
        function: i32,
        scan: &DriftScanData,
    ) -> std::result::Result<Vec<Points>, String> {
        let own = scan
            .own_grid()
            .filter(|&(_, reach)| reach <= MAX_GRID_REACH)
            .map(|(g, _)| g);
        let (grid, tof_of) = match own.map(|g| (g, scan.place(&g))) {
            Some((g, Ok(t))) => (g, t),
            _ => {
                let g = self
                    .drift_grid(function)
                    .map_err(|e| e.to_string())?
                    .ok_or("no scan of the function has non-zero points far enough apart")?;
                (g, scan.place(&g)?)
            }
        };
        let DriftScanData { bins, summed, .. } = scan;
        let n = summed.len();
        let cal = Self::calibration(self.wf(function).map_err(|e| e.to_string())?);
        let mut mz_of: BTreeMap<i64, f64> = BTreeMap::new();
        for k in 0..n {
            mz_of.insert(tof_of[k], summed[k].1);
        }
        let t_last = tof_of[n - 1];
        let first_mz = summed[0].1;
        // the frame point after the last index, on the fitted line
        let end_stored = grid.stored_mass((t_last + 1) as f64);
        let end_mz = cal.map_or(end_stored, |c| c.apply(end_stored));

        let mut out = Vec::with_capacity(bins.len());
        for b in bins {
            if b.tof.is_empty() {
                out.push((Vec::new(), Vec::new()));
                continue;
            }
            let (mut mz, mut it) = (Vec::new(), Vec::new());
            // The bin starts with the point at index 0: an ion there, else a zero point, which
            // is also the zero point before a run from index 1 (public MSV000094672).
            if b.tof[0] > 0 {
                mz.push(first_mz as f32);
                it.push(0.0);
            }
            let mut prev: Option<i64> = None;
            let flank = |t: i64| -> std::result::Result<f32, String> {
                mz_of
                    .get(&t)
                    .map(|&m| m as f32)
                    .ok_or_else(|| format!("no m/z for the zero point at index {t}"))
            };
            for (&t, &v) in b.tof.iter().zip(&b.intensity) {
                let t = t as i64;
                match prev {
                    Some(p) if t == p + 1 => {}
                    Some(p) => {
                        mz.push(flank(p + 1)?);
                        it.push(0.0);
                        if t > p + 2 {
                            mz.push(flank(t - 1)?);
                            it.push(0.0);
                        }
                    }
                    None if t <= 1 => {}
                    None => {
                        mz.push(flank(t - 1)?);
                        it.push(0.0);
                    }
                }
                mz.push(mz_of[&t] as f32);
                it.push(v as f32);
                prev = Some(t);
            }
            // A run ending at the last index shares its trailing zero with the frame point
            // (HDMSe_Short_noLM.raw function 1 scan 121).
            let p = prev.expect("non-empty bin");
            if p > t_last {
                return Err(format!("index {p} lies after the last frame point"));
            }
            if p < t_last {
                mz.push(flank(p + 1)?);
                it.push(0.0);
            }
            mz.push(end_mz as f32);
            it.push(0.0);
            out.push((mz, it));
        }
        Ok(out)
    }

    /// `SonarBinToPrecursorMzRange(bin)` (also `GetPrecursorMassRange(function, bin)`): the
    /// quadrupole range of a SONAR drift bin, in single precision. `None` without a readable
    /// `_sonar.inf` (msconvert then writes whatever its memory held, such as 1.17549e-38).
    pub(crate) fn sonar_bin_range(&self, bin: usize) -> Option<(f32, f32)> {
        self.sonar_calibration
            .map(|c| (c.mz(2, bin as f64) as f32, c.mz(0, bin as f64) as f32))
    }

    /// `ReadScan(function, 1, precursorMZs, intensities, productMZs)` of an MRM function: the
    /// (Q1, Q3) of each transition, from the `_FUNCTNS.INF` record (+0xA0 and +0x120, one f32
    /// per transition). See `channel_layout` for the values that are read.
    pub(crate) fn mrm_transitions(&self, function: i32) -> Result<Vec<(f32, f32)>> {
        let f = self.wf(function)?;
        let (n, _) = self.channel_layout(function)?;
        let at = (f.number as usize - 1) * FUNCTION_RECORD;
        let r = &self.records[at..at + FUNCTION_RECORD];
        if n > 32 {
            return Err(unsupported(format!(
                "[Reader_Waters] MRM function {}: {n} transitions exceed the 32 the function record holds",
                f.number
            )));
        }
        Ok((0..n)
            .map(|k| (le_f32(r, 0xA0 + 4 * k), le_f32(r, 0x120 + 4 * k)))
            .collect())
    }

    /// Channels per scan and bytes per value of an MRM or SIR function. Verified against pwiz
    /// 3.0.26121: 2 bytes for both (160109_Mix1_calcurve_070, public MTBLS209 QC10), 4 bytes for MRM
    /// (public PXD045304 A_1043, Xevo TQ-XS: all 33,576 values of 212 transitions equal).
    fn channel_layout(&self, function: i32) -> Result<(usize, usize)> {
        let f = self.wf(function)?;
        let mrm = self.functions[self.pos(function)?].function_type() == FUNCTION_MRM;
        let width = match f.bytes_per_value {
            Some(2) => 2,
            Some(4) if mrm => 4,
            other => {
                return Err(unsupported(format!(
                    "[Reader_Waters] {} function {}: values of {} bytes are unverified",
                    if mrm { "MRM" } else { "SIR" },
                    f.number,
                    other.map_or("an unknown number of".into(), |n| n.to_string())
                )));
            }
        };
        let n = f.scans.first().map_or(0, |s| s.count as usize);
        if f.scans.iter().any(|s| s.count as usize != n) {
            return Err(unsupported(format!(
                "[Reader_Waters] MRM function {}: the number of transitions changes between scans",
                f.number
            )));
        }
        Ok((n, width))
    }

    /// `ReadScan(function, 1, precursorMZs, intensities, productMZs)` as pwiz uses it for every
    /// spectrum of an MRM function under `--srmAsSpectra`: the product m/z (Q3) of each
    /// transition and the values of scan 1 (the second scan, counting from 0), decoded as for the
    /// MRM chromatograms. Verified on all 17 MRM functions of 160109_Mix1_calcurve_070 and public
    /// MTBLS209 QC10 (pwiz 3.0.26121).
    pub(crate) fn mrm_spectrum(&self, function: i32) -> Result<Points> {
        let transitions = self.mrm_transitions(function)?;
        let scan = 1;
        let mut intensities = Vec::with_capacity(transitions.len());
        for offset in 0..transitions.len() {
            let (_, values) = self.mrm_chromatogram(function, offset)?;
            let v = values.get(scan).copied().ok_or_else(|| {
                unsupported(format!(
                    "[Reader_Waters] MRM function {}: --srmAsSpectra needs a second scan",
                    function + 1
                ))
            })?;
            intensities.push(v);
        }
        Ok((
            transitions.into_iter().map(|(_, q3)| q3).collect(),
            intensities,
        ))
    }

    /// `ChromatogramReader.ReadMRMChromatogram(function, offset)`: the scan times and the
    /// transition's value of every scan: 2 bytes (13-bit base x 4^(3-bit power)) or 4 bytes (22-bit
    /// base x 2^(10-bit power - 21)).
    pub(crate) fn mrm_chromatogram(&self, function: i32, offset: usize) -> Result<Points> {
        let f = self.wf(function)?;
        let (n, width) = self.channel_layout(function)?;
        let dat = find_file(&self.dir, &format!("_FUNC{:03}.DAT", f.number)).ok_or_else(|| {
            malformed(format!(
                "[Reader_Waters] _FUNC{:03}.DAT is missing",
                f.number
            ))
        })?;
        let bytes = std::fs::read(dat)?;
        let mut times = Vec::with_capacity(f.scans.len());
        let mut values = Vec::with_capacity(f.scans.len());
        for s in &f.scans {
            let at = s.offset as usize + width * offset;
            let value = match bytes.get(at..at + width) {
                Some(&[a, b]) if offset < n => decode_packed16(u16::from_le_bytes([a, b])),
                Some(&[a, b, c, d]) if offset < n => {
                    decode_packed32(u32::from_le_bytes([a, b, c, d]))
                }
                _ => {
                    return Err(malformed(format!(
                        "[Reader_Waters] MRM function {}: transition {offset} runs past the data",
                        f.number
                    )));
                }
            };
            times.push(s.rt_min);
            values.push(value as f32);
        }
        Ok((times, values))
    }

    /// `ReadScan(function, 1, precursorMZs, intensities)` of a SIR function: its masses in ascending
    /// order (public MTBLS209 QC10 with an MRM function stored as SIR and masses 565.5, 566, 565,
    /// msconvert 3.0.26121).
    pub(crate) fn sir_masses(&self, function: i32) -> Result<Vec<f32>> {
        let transitions = self.mrm_transitions(function)?;
        let mut masses: Vec<f32> = transitions.into_iter().map(|t| t.0).collect();
        masses.sort_by(f32::total_cmp);
        Ok(masses)
    }

    /// `ChromatogramReader.ReadMassChromatogram(function, mass, 1.0)` of a SIR function: the sum of
    /// the channels whose mass lies within 0.5 of `mass`, both edges included (the same copy of
    /// QC10 with masses 300, 300.49, 300.5, 300.51, 301 and more).
    pub(crate) fn sir_chromatogram(&self, function: i32, mass: f32) -> Result<Points> {
        let mut sum: Option<Points> = None;
        for (k, (m, _)) in self.mrm_transitions(function)?.into_iter().enumerate() {
            if (m - mass).abs() > 0.5 {
                continue;
            }
            let channel = self.mrm_chromatogram(function, k)?;
            match &mut sum {
                None => sum = Some(channel),
                Some((_, total)) => {
                    for (t, v) in total.iter_mut().zip(channel.1) {
                        *t += v;
                    }
                }
            }
        }
        Ok(sum.unwrap_or_default())
    }

    /// `AnalogChannelNames`, `AnalogChannelUnits`, `AnalogTimesByChannel` and
    /// `AnalogIntensitiesByChannel`: one channel per `_CHROnnn.DAT`, described by the matching
    /// `_CHROMS.INF` record; the stored (time, value) pairs are returned unscaled
    /// (QC_LCMS2-2_23_268-1-1.raw, including a channel with conversion factor 999.999939).
    ///
    /// On copies of that run msconvert 3.0.26121 writes no channel without a readable
    /// `_CHROMS.INF`, a channel without points for a file that is missing or cut, and a NaN sample
    /// as it is; so does this, with a warning for what is left out.
    pub(crate) fn analog_channels(&self) -> Vec<AnalogChannel> {
        let files: BTreeSet<u32> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let n = e.ok()?.file_name().to_string_lossy().to_ascii_uppercase();
                n.strip_prefix("_CHRO")?.strip_suffix(".DAT")?.parse().ok()
            })
            .collect();
        let descriptions = find_file(&self.dir, "_CHROMS.INF")
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| parse_chroms(&b))
            .unwrap_or_default();
        if descriptions.is_empty() {
            if !files.is_empty() {
                warn(&format!(
                    "[Reader_Waters] _CHROMS.INF is missing or not readable: the {} analog channels are left out",
                    files.len()
                ));
            }
            return Vec::new();
        }
        let undescribed = files
            .iter()
            .filter(|&&n| n as usize > descriptions.len())
            .count();
        if undescribed > 0 {
            warn(&format!(
                "[Reader_Waters] {undescribed} analog channels without a _CHROMS.INF record are left out"
            ));
        }
        let mut out = Vec::new();
        for (i, (desc, unit, _)) in descriptions.into_iter().enumerate() {
            let name = desc.unwrap_or_default();
            let file = format!("_CHRO{:03}.DAT", i + 1);
            let samples = find_file(&self.dir, &file)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| Some(b.get(CHRO_HEADER..)?.to_vec()))
                .filter(|b| b.len().is_multiple_of(8));
            if samples.is_none() {
                warn(&format!(
                    "[Reader_Waters] {file} is missing or cut: the analog channel \"{}\" has no points",
                    name.trim()
                ));
            }
            let (times, values) = samples
                .unwrap_or_default()
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| (le_f32(c, 0), le_f32(c, 4)))
                .unzip();
            out.push(AnalogChannel {
                name,
                units: unit.unwrap_or_default(),
                times,
                values,
            });
        }
        out
    }
}

/// The CCS calibration of an ion-mobility acquisition (`mob_cal.csv`), whose header states the
/// curve: adjusted CCS = Coefficient * (tc + t0)^Exponent. The CCS of a singly charged ion is that
/// times sqrt(1/m + 1/M), M = 28.0134 for nitrogen, with tc the drift time as reported. Checked on
/// one value only, the one conversion pwiz's SpectrumList_IonMobility_Test verifies: HDMSe_Short_noLM.raw (Synapt
/// G2-Si, ES+), 3.1645 ms at m/z 336.18 to 177.4365 square angstrom. The m/z-dependent EDC delay
/// correction of the published method would give 176.3 there, so MassLynx does not apply it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CcsCalibration {
    coefficient: f64,
    exponent: f64,
    t0: f64,
}

impl CcsCalibration {
    const NITROGEN: f64 = 28.0134;
    /// More than any `mob_cal.csv` (a page of text) holds.
    const MAX_FILE: u64 = 1 << 20;

    fn read(dir: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(find_file(dir, "mob_cal.csv")?)
            .ok()?
            .take(Self::MAX_FILE)
            .read_to_end(&mut bytes)
            .ok()?;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    /// `None` unless the file states the verified curve and usable coefficients.
    fn parse(text: &str) -> Option<Self> {
        if !text.contains("Adjusted CCS (OmegaC) = Coefficient(tc + t0)^Exponent") {
            return None;
        }
        let value = |key: &str| {
            text.lines()
                .find_map(|l| l.trim().strip_prefix("* ")?.strip_prefix(key))
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let c = Self {
            coefficient: value("Coefficient:")?,
            exponent: value("Exponent:")?,
            t0: value("t0:")?,
        };
        (c.coefficient > 0.0 && c.exponent > 0.0).then_some(c)
    }

    /// CCS over adjusted CCS; NaN for the charges and m/z no fixture verifies.
    fn mass_term(mz: f64, charge: i32) -> f64 {
        if charge != 1 || !(mz.is_finite() && mz > 0.0) {
            return f64::NAN;
        }
        (1.0 / mz + 1.0 / Self::NITROGEN).sqrt()
    }

    pub(crate) fn drift_time_to_ccs(&self, drift_time_ms: f64, mz: f64, charge: i32) -> f64 {
        self.coefficient
            * (drift_time_ms + self.t0).powf(self.exponent)
            * Self::mass_term(mz, charge)
    }

    pub(crate) fn ccs_to_drift_time(&self, ccs: f64, mz: f64, charge: i32) -> f64 {
        (ccs / Self::mass_term(mz, charge) / self.coefficient).powf(1.0 / self.exponent) - self.t0
    }
}

/// The quadrupole calibration of a SONAR acquisition (`_sonar.inf`): for the start and end
/// m/z, the drift bins at which the quadrupole window's upper edge, centre and lower edge reach
/// that m/z. A bin's quadrupole range is read off the two straight lines through those points
/// (SONAR_Short.raw: bin 0 -> 379.53732-403.2869, bin 199 -> 951.04797-975.94879).
#[derive(Clone, Copy, Debug)]
struct SonarCalibration {
    start_mz: f64,
    end_mz: f64,
    start_bins: [f64; 3],
    end_bins: [f64; 3],
}

impl SonarCalibration {
    fn read(dir: &Path) -> Result<SonarCalibration> {
        let fail = |what: &str| {
            unsupported(format!(
                "[Reader_Waters] SONAR acquisition: {what}; the quadrupole ranges are unknown"
            ))
        };
        let text = find_file(dir, "_sonar.inf")
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .ok_or_else(|| fail("no readable _sonar.inf"))?;
        let mut sections = 0;
        let (mut start, mut end) = (None, None);
        let mut cals: Vec<[f64; 4]> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with("[SONAR#") {
                sections += 1;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "Start M/Z" => start = v.trim().parse::<f64>().ok(),
                "End M/Z" => end = v.trim().parse::<f64>().ok(),
                "Calibration" => {
                    let x: Vec<f64> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                    let a: [f64; 4] = x
                        .try_into()
                        .map_err(|_| fail("a Calibration line without four numbers"))?;
                    cals.push(a);
                }
                _ => {}
            }
        }
        let (Some(start_mz), Some(end_mz)) = (start, end) else {
            return Err(fail("no Start M/Z or End M/Z"));
        };
        if sections != 1 || cals.len() != 2 || cals[0][0] != start_mz || cals[1][0] != end_mz {
            return Err(fail(
                "not one [SONAR#1] section with Calibration lines at the start and end m/z",
            ));
        }
        Ok(SonarCalibration {
            start_mz,
            end_mz,
            start_bins: [cals[0][1], cals[0][2], cals[0][3]],
            end_bins: [cals[1][1], cals[1][2], cals[1][3]],
        })
    }

    /// m/z at which the edge `column` (0 upper, 2 lower) sits at `bin`.
    fn mz(&self, column: usize, bin: f64) -> f64 {
        let (b0, b1) = (self.start_bins[column], self.end_bins[column]);
        self.start_mz + (bin - b0) * (self.end_mz - self.start_mz) / (b1 - b0)
    }
}

/// One analog channel.
#[derive(Debug, Clone)]
pub(crate) struct AnalogChannel {
    pub name: String,
    pub units: String,
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}

/// The DDA processor's intensity floor on a profile spectrum (public PXD084819, Xevo G2-XS,
/// pwiz 3.0.26121 `--ddaProcessing`: 1899 of 1899 spectra equal): each run of non-zero points
/// between zero-intensity points loses its points below [`DDA_MIN_INTENSITY`], and what is left
/// of the run is padded again with the run's own neighbouring points as zeros, so a dropped edge
/// point becomes the zero and the old zero goes; a dropped inner point becomes a zero between
/// the two parts; a run with nothing left goes with its zeros. The first and last points (the
/// mass-range edges) always stay, a value below the floor as 0.
fn dda_profile_floor(points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let n = points.len();
    let mut keep = vec![false; n];
    if n > 0 {
        keep[0] = true;
        keep[n - 1] = true;
    }
    let mut k = 0;
    while k < n {
        if points[k].1 == 0.0 {
            k += 1;
            continue;
        }
        let start = k;
        while k < n && points[k].1 != 0.0 {
            k += 1;
        }
        // run start..k: a kept point keeps its neighbours, inside the run or its zeros
        for j in start..k {
            if points[j].1 >= DDA_MIN_INTENSITY {
                keep[j] = true;
                if j > 0 {
                    keep[j - 1] = true;
                }
                if j + 1 < n {
                    keep[j + 1] = true;
                }
            }
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter(|&(_, k)| k)
        .map(|((mz, i), _)| (mz, if i < DDA_MIN_INTENSITY { 0.0 } else { i }))
        .collect()
}

/// Index-held scan statistics.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IndexStats {
    pub tic: f64,
    /// m/z and intensity; `None` when the stored intensity is negative.
    pub base_peak: Option<(f64, f64)>,
    pub peaks: usize,
}

/// The vendor library returns no point whose m/z equals that of the point before it, in single
/// precision; the first two points always stay. Found in QC_LCMS2-2_23_268-1-1.raw function 2 (36 of 279
/// scans), and checked with msconvert 3.0.26121 on copies of QC_LCMS2, MSe_Short (8-byte values) and
/// 091204_NFDM_008 (12-byte values) with equal masses at chosen places.
fn drop_repeated_mz(points: impl Iterator<Item = (f32, f32)>) -> Points {
    let (mut mz, mut intensity) = (Vec::new(), Vec::new());
    for (m, i) in points {
        if mz.len() < 2 || mz.last() != Some(&m) {
            mz.push(m);
            intensity.push(i);
        }
    }
    (mz, intensity)
}

/// `Info.IsContinuum`, from the index flags of the function's first scan: centroid when bit 0x20 is
/// set and bit 0x40 is not, else profile. msconvert 3.0.26121 on copies of MSe_Short,
/// DDA_IsolationWindow, ATEHLSTLSEK_LM_684.3469 and 091204_NFDM_008 with each of the ten flag bits
/// changed and with eleven whole values; bytes per value and record length play no part. All
/// layouts of the corpus agree.
fn is_continuum(f: &WatersFunction) -> bool {
    f.scans.first().is_some_and(|s| continuum_of(s.flags))
}

fn continuum_of(flags: u16) -> bool {
    flags & 0x60 != 0x20
}

/// SONAR bins are quadrupole steps, not drift times, so the mode of a run with drift data must be
/// known: `UseSONARMode` of `_extern.inf` says it. Without a usable value a run is ion mobility, as
/// in msconvert, unless a `_sonar.inf` contradicts that.
fn check_sonar_mode(extern_text: Option<&str>, has_sonar_inf: bool) -> Result<()> {
    let odd = extern_text
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().split_once('\t'))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("UseSONARMode"))
        .map(|(_, v)| v.trim())
        .find(|v| !["TRUE", "FALSE"].iter().any(|t| v.eq_ignore_ascii_case(t)));
    let why = match (extern_text, odd) {
        (None, _) => "_extern.inf is missing or not readable".to_string(),
        (_, Some(v)) => {
            format!("_extern.inf: UseSONARMode is \"{v}\", neither TRUE nor FALSE")
        }
        (Some(_), None) => return Ok(()),
    };
    if has_sonar_inf {
        return Err(unsupported(format!(
            "[Reader_Waters] {why}, and the run has a _sonar.inf: whether its bins are drift times or quadrupole steps is unknown"
        )));
    }
    if odd.is_some() {
        warn(&format!("[Reader_Waters] {why}: read as ion mobility"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// pwiz 3.0.26121 `lockmassRefiner mz=556.2771 tol=0.5` on made-up lock mass scans: 17 points
    /// 80 ppm apart on a flat background, one per scan; the shift of the measured m/z in ppm.
    #[test]
    fn lock_mass_centroid_of_made_up_peaks() {
        const R: f64 = 556.2771;
        for (background, peak, shift) in [
            (1.0, &[9.0][..], 0.0),
            (1.0, &[1.0, 9.0, 2.0], 0.0),
            (1.0, &[1.0, 9.0, 3.0], 4.71),
            (1.0, &[1.0, 9.0, 6.0], 27.78),
            (1.0, &[1.0, 9.0, 8.9], 39.70),
            (1.0, &[1.0, 1.0, 9.0, 1.0, 8.0], 0.0),
            (1.0, &[1.0, 1.0, 9.0, 3.0, 6.0], 56.51),
            (1.0, &[1.0, 1.0, 9.0, 6.0, 3.0], 33.02),
            (1.0, &[1.0, 1.0, 1.0, 9.0, 8.0, 7.0, 6.0], 99.61),
            (0.01, &[0.01, 9.0, 3.0], 11.38),
            (2.0, &[2.0, 9.0, 3.0], 0.0),
            (2.0, &[2.0, 9.0, 8.0], 36.12),
        ] {
            let mut points: Vec<(f64, f64)> = (-8..=8)
                .map(|k| (R * (1.0 + 80e-6 * f64::from(k)), background))
                .collect();
            for (k, &v) in peak.iter().enumerate() {
                points[8 - peak.len() / 2 + k].1 = v;
            }
            let got = (lock_mass_centroid(&points).unwrap().0 / R - 1.0) * 1e6;
            assert!(
                (got - shift).abs() < 0.15,
                "{peak:?}: {got} ppm, pwiz {shift}"
            );
        }
        assert_eq!(lock_mass_centroid(&[(1.0, 1.0), (2.0, 2.0)]), None);
        assert_eq!(lock_mass_centroid(&[]), None);
    }

    /// ATEHLSTLSEK_profile.raw's first lock mass scan peaks at 231 counts and gets no factor in pwiz;
    /// scaled copies of its second one were left out up to 900 counts and used from 1100.
    #[test]
    fn weak_lock_mass_peaks_are_left_out_or_refused() {
        let scan = |rt: f32, h: f64| (rt, vec![(684.3, 0.0), (684.35, h), (684.4, 0.0)]);
        let new = |scans: &[_]| LockMassFactors::new(scans, 684.3469);
        let f = new(&[scan(0.03, 231.0), scan(22.45, 55120.0)]).unwrap();
        assert_eq!(f.0.len(), 1);
        assert_eq!(f.0[0].0, 22.45);
        assert!(new(&[scan(0.03, 231.0)]).unwrap().0.is_empty());
        assert!(new(&[scan(0.03, 1500.0)]).unwrap_err().contains("weak"));
        // three scans summed: 6000 counts, 2000 per scan
        let three = [scan(1.0, 2000.0), scan(2.0, 2000.0), scan(3.0, 2000.0)];
        assert!(new(&three).unwrap_err().contains("weak"));
    }

    /// Precursors of PXD028735 run A between its first two lock mass scans, from pwiz 3.0.26121.
    #[test]
    fn lock_mass_factor_is_interpolated_in_single_precision() {
        let f = LockMassFactors(vec![(0.026983334, 0.99998444), (2.80595, 0.99998397)]);
        for (rt, factor) in [
            (0.0, 0.999984443),
            (1.3743, 0.999984205),
            (1.5921, 0.999984145),
            (2.0123, 0.999984086),
            (2.2869, 0.999984026),
            (9.0, 0.999983966),
        ] {
            assert!((f64::from(f.at(rt)) - factor).abs() < 2e-9, "{rt}");
        }
    }

    /// A scan on the SYNAPT XS grid (PXD028735): zero points at the start of the acquisition range,
    /// around the given non-zero indices, and at the last index.
    fn synapt_xs_scan(nonzero: &[i64]) -> (IndexGrid, DriftScanData) {
        let grid = IndexGrid {
            index: -40195.0,
            root: 0.0,
            slope: 1.7591998e-4,
        };
        let mut summed = vec![(50.0005, 50.0005, 0.0)];
        let mut positions = Vec::new();
        for &t in nonzero {
            if summed.len() == 1 || positions.last().is_some_and(|&(_, p)| p != t - 1) {
                summed.push((grid.stored_mass((t - 1) as f64), 0.0, 0.0));
            }
            positions.push((summed.len(), t));
            summed.push((grid.stored_mass(t as f64), 0.0, 5.0));
        }
        summed.push((grid.stored_mass(361_749.0), 0.0, 0.0));
        let scan = DriftScanData {
            bins: Vec::new(),
            summed,
            nonzero: positions,
        };
        (grid, scan)
    }

    #[test]
    fn neighbouring_points_do_not_give_a_grid_but_a_wide_scan_places_them() {
        let (_, wide) = synapt_xs_scan(&[1503, 200_000]);
        let (grid, reach) = wide.own_grid().unwrap();
        assert!(reach <= 1.0, "{reach}");
        for nonzero in [&[55_243, 55_244][..], &[55_243][..]] {
            let (_, narrow) = synapt_xs_scan(nonzero);
            assert!(narrow.own_grid().is_none_or(|(_, r)| r > MAX_GRID_REACH));
            let t = narrow.place(&grid).unwrap();
            assert_eq!(t[1], 55_242);
            for &(k, index) in &narrow.nonzero {
                assert_eq!(t[k], index);
            }
            assert_eq!(*t.last().unwrap(), 361_749);
        }
    }

    #[test]
    fn a_grid_that_does_not_fit_the_scan_is_refused() {
        let (grid, scan) = synapt_xs_scan(&[1503, 200_000]);
        let other = IndexGrid {
            index: grid.index + 1.0,
            ..grid
        };
        assert!(scan.place(&other).unwrap_err().contains("does not fit"));
        let other = IndexGrid {
            index: grid.index + 0.3,
            ..grid
        };
        assert!(
            scan.place(&other)
                .unwrap_err()
                .contains("off the square-root")
        );
    }

    #[test]
    fn ccs_calibration_needs_the_verified_curve() {
        let curve = "* The calibration curve is given as Adjusted CCS (OmegaC) = Coefficient(tc + t0)^Exponent\r\n";
        let values = "* Coefficient: 196.09\r\n* Exponent: 1.07516\r\n* t0: 0.971214\r\n";
        let c = CcsCalibration::parse(&format!("{curve}{values}")).unwrap();
        assert!((c.drift_time_to_ccs(3.1645, 336.18, 1) - 177.4365).abs() < 1e-4);
        for (mz, charge) in [(0.0, 1), (-5.0, 1), (f64::NAN, 1), (336.18, 0), (336.18, 2)] {
            assert!(c.drift_time_to_ccs(3.1645, mz, charge).is_nan());
            assert!(c.ccs_to_drift_time(177.4365, mz, charge).is_nan());
        }
        assert_eq!(CcsCalibration::parse(""), None);
        assert_eq!(CcsCalibration::parse(values), None, "another curve");
        for (good, bad) in [
            ("196.09", "0"),
            ("196.09", "NaN"),
            ("1.07516", "-1"),
            ("0.971214", "inf"),
            ("0.971214", "x"),
            ("* t0: 0.971214", ""),
        ] {
            let text = format!("{curve}{values}").replace(good, bad);
            assert_eq!(CcsCalibration::parse(&text), None, "{good} -> {bad:?}");
        }
    }

    #[test]
    fn read_range_past_end_is_an_error_without_allocating_the_claim() {
        // A corrupt `_funcNNN.ind` claimed an 8 GiB drift scan in a 100 KB `.cdt`;
        // `read_range` allocated the claimed length before reading.
        let path = std::env::temp_dir().join(format!("rb-waters-range-{}.cdt", std::process::id()));
        std::fs::write(&path, [0u8; 64]).unwrap();
        assert!(read_range(&path, 0, 8_589_944_201).is_err());
        assert!(read_range(&path, u64::MAX, 2).is_err());
        assert_eq!(read_range(&path, 60, 4).unwrap().len(), 4);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn scan_stat_strings_round_to_six_decimals() {
        assert_eq!(scan_stat_value(785.834_96), 785.834961);
        assert_eq!(scan_stat_value(328.999_82), 328.999817);
        assert_eq!(scan_stat_value(3_286_253.0), 3_286_253.0);
    }

    #[test]
    fn dda_profile_floor_drops_points_before_zero_padding() {
        // PXD084819 function 1 scan 1 under --ddaProcessing (pwiz 3.0.26121): a stored point
        // below the floor is dropped and its run is padded again, so the zero moves inward. The
        // first and last points (the mass-range edges) stay, a value below the floor as 0
        // (functions 3, 5 and 7: 199.99994 kept as 0).
        let stored = vec![
            (200.0, 1.0),
            (204.7145, 0.0),
            (204.7174, 5.0),
            (204.7203, 28.0),
            (204.7232, 0.0),
            (205.5383, 0.0),
            (205.5412, 1.0),
            (205.5442, 11.0),
            (205.5471, 15.0),
            (205.55, 0.0),
            (210.0, 0.0),
            (210.003, 1.0),
            (210.006, 0.0),
            (220.0, 0.0),
            (220.003, 5.0),
            (220.006, 1.0),
            (220.009, 7.0),
            (220.012, 0.0),
            (2000.0, 0.0),
        ];
        let expected = vec![
            (200.0, 0.0),
            (204.7145, 0.0),
            (204.7174, 5.0),
            (204.7203, 28.0),
            (204.7232, 0.0),
            (205.5412, 0.0),
            (205.5442, 11.0),
            (205.5471, 15.0),
            (205.55, 0.0),
            (220.0, 0.0),
            (220.003, 5.0),
            (220.006, 0.0),
            (220.009, 7.0),
            (220.012, 0.0),
            (2000.0, 0.0),
        ];
        assert_eq!(dda_profile_floor(stored), expected);
    }

    #[test]
    fn a_point_with_the_mz_of_the_one_before_is_dropped() {
        let kept = |mz: &[f32]| -> Vec<usize> {
            let points = mz.iter().enumerate().map(|(k, &m)| (m, k as f32));
            let (_, k) = drop_repeated_mz(points);
            k.into_iter().map(|k| k as usize).collect()
        };
        assert_eq!(kept(&[1.0, 2.0, 3.0, 3.0, 4.0]), [0, 1, 2, 4]);
        assert_eq!(kept(&[1.0, 2.0, 3.0, 3.0, 3.0]), [0, 1, 2]);
        assert_eq!(kept(&[1.0, 2.0, 2.0, 3.0]), [0, 1, 3]);
        assert_eq!(kept(&[1.0, 1.0, 2.0]), [0, 1, 2]);
        assert_eq!(kept(&[1.0, 1.0, 1.0, 2.0]), [0, 1, 3]);
    }

    #[test]
    fn continuum_of_index_flags() {
        // the flags of the corpus and of public PXD084819, PXD026505
        for profile in [0x060, 0x101, 0x170] {
            assert!(continuum_of(profile), "{profile:#x}");
        }
        for centroid in [0x020, 0x120, 0x130] {
            assert!(!continuum_of(centroid), "{centroid:#x}");
        }
        // values set in fixtures, msconvert 3.0.26121
        for profile in [0x000, 0x040, 0x100, 0x140, 0x160, 0x171, 0x260] {
            assert!(continuum_of(profile), "{profile:#x}");
        }
        assert!(!continuum_of(0x220));
    }

    #[test]
    fn sonar_mode_is_needed_when_a_sonar_file_exists() {
        for text in [
            "UseSONARMode\tTRUE",
            "UseSONARMode\t\tfalse",
            "Polarity\tES+",
        ] {
            check_sonar_mode(Some(text), true).unwrap();
        }
        check_sonar_mode(Some("UseSONARMode\tMAYBE"), false).unwrap();
        check_sonar_mode(None, false).unwrap();
        for text in [Some("UseSONARMode\tMAYBE"), None] {
            let e = check_sonar_mode(text, true).unwrap_err().to_string();
            assert!(e.contains("_sonar.inf"), "{e}");
        }
    }
}
