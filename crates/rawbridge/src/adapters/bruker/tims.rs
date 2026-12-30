// Ported in part from ProteoWizard pwiz_aux/msrc/utility/vendor_api/Bruker/TimsData.cpp and
// TimsData.hpp at ed8dc8a (Apache-2.0). See NOTICE. The TimsDataImpl constructor's spectrum
// enumeration (per-scan and whole-frame diaPASEF window groups, the DiagonalPASEF heuristic, the
// PASEF isolation table choice, prm-PASEF rows, frames without isolation rows) and its TIC/BPC
// rules are ported; what pwiz asks the Bruker timsdata SDK (frame decoding, calibration) is not.
//! Acquisition access for timsTOF TDF and TSF data: the role pwiz's vendor-API `TimsData` /
//! `TsfData` classes play for `SpectrumList_Bruker` and `ChromatogramList_Bruker`.
//!
//! pwiz gets the decoded data from Bruker's timsdata SDK; here it comes from the open
//! rawbridge-bruker reader. Rules pwiz's own vendor_api code applies on top
//! (listed above) are ported from it; everything the SDK itself decides was reconstructed from
//! the TDF/TSF tables and from black-box study of msconvert 3.0.26121 output. No vendor binary,
//! SDK header or vendor-authored source was consulted. Each rule names its oracle evidence in
//! `docs/differences/reader-bruker.md`.

use rawbridge_bruker::tdf::{
    DecodeBuffers, Frame, FrameInfo, MetadataDatabase, MetadataRow, MobilityModel, MzModel,
    SqlValue, TdfReader, TsfFrameInfo, TsfReader,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::warn;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(crate) fn tdf_err(e: rawbridge_bruker::tdf::Error) -> Error {
    match e.kind() {
        rawbridge_bruker::tdf::ErrorKind::Unsupported => {
            Error::Unsupported(format!("[Reader_Bruker] unsupported TDF/TSF content: {e}"))
        }
        _ => Error::Malformed(format!("[Reader_Bruker] {e}")),
    }
}

/// `(SchemaVersionMajor, SchemaVersionMinor)` of GlobalMetadata. Versions seen with oracle
/// output: TDF 1.0 (ThyroglobMRM), 2.0 (Hela_QC_PASEF), 3.1 (diaPASEF), 3.7 (timsTOF SCP),
/// 3.8 (timsTOF HT, Ultra 2); TSF 3.3. A major version above 3, or none, fails closed, as the
/// SDK of pwiz 3.0.26121 does: a public slice relabelled 4.5 gives "TDF schema version 4.5 not
/// supported." (tests/bruker_public_slices.rs).
pub(crate) fn schema_version(
    global: &rawbridge_bruker::tdf::GlobalMetadata,
    kind: &str,
) -> Result<(u64, u64)> {
    let major = global.integer("SchemaVersionMajor").map_err(|_| {
        Error::Unsupported(format!(
            "[Reader_Bruker] {kind} GlobalMetadata has no readable SchemaVersionMajor"
        ))
    })?;
    let minor = global.integer("SchemaVersionMinor").unwrap_or(0);
    if major > 3 {
        return Err(Error::Unsupported(format!(
            "[Reader_Bruker] {kind} schema version {major}.{minor} not supported. (verified: 1.0 to 3.8)"
        )));
    }
    Ok((major, minor))
}

/// How the SDK scales stored intensities, for the combinations verified against oracle output:
/// - Zstandard (TimsCompressionType 2), schema 3.x, every frame with a finite positive
///   AccumulationTime: `round(count * 100 / AccumulationTime)` with the frame's own time, counts
///   normalized to 100 ms
///   (diaPASEF.d 100.008 ms, timsTOF HT 100.008 ms, SCP 179.96 ms: every point matches; it is
///   also the scale of the file's own Frames.MaxIntensity). RampTime does not enter the rule:
///   on the timsTOF fleX file MassIVE iprm 250321_JB182_Pen12.d (schema 3.8, every frame
///   AccumulationTime 201.872 ms, RampTime 200.024 ms) the first 5000 spectra match the oracle
///   at tier A (27,836 points of intensity >= 200, where dividing by RampTime instead would move
///   them by 0.9%). Returns `true`.
/// - LZF (TimsCompressionType 1), schema 1.x or 2.x: stored counts (ThyroglobMRM,
///   Hela_QC_PASEF). Returns `false`.
///
/// Anything else fails closed with the reason.
pub(crate) fn intensity_rule(
    compression: u32,
    schema_major: u64,
    frames: &[(u64, Option<f64>, Option<f64>)],
) -> Result<bool> {
    let refuse = |why: String| {
        Err(Error::Unsupported(format!(
            "[Reader_Bruker] intensity scaling unverified: {why}"
        )))
    };
    match (compression, schema_major) {
        (1, 0..=2) => Ok(false),
        (2, 3) => {
            if frames.is_empty() {
                return refuse("Zstandard TDF without frames".into());
            }
            for &(id, time, _ramp) in frames {
                if !time.is_some_and(|t| t.is_finite() && t > 0.0) {
                    return refuse(format!(
                        "Zstandard TDF frame {id} has AccumulationTime {time:?}, not a positive number"
                    ));
                }
            }
            Ok(true)
        }
        (c, m) => refuse(format!(
            "TimsCompressionType {c} with schema major version {m} (verified: 1 with 1.x/2.x, 2 with 3.x)"
        )),
    }
}

/// `round(count * 100 / accumulation_ms)` (see [`intensity_rule`]).
pub(crate) fn normalized_intensity(count: u32, accumulation_ms: f64) -> f64 {
    (f64::from(count) * 100.0 / accumulation_ms).round()
}

/// MsMsType values of the `Frames` table that the SDK reports.
const MSMS_MS1: u32 = 0;
const MSMS_MRM: u32 = 2;
const MSMS_PASEF: u32 = 8;
const MSMS_DIA_PASEF: u32 = 9;
const MSMS_PRM_PASEF: u32 = 10;

/// Which PASEF isolation table the SDK reader uses (TimsDataImpl: `isDdaPasef`, then
/// `isDiaPasef`, then `isPrmPasef`, each only if the tables before it are empty).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasefKind {
    None,
    Dda,
    Dia,
    Prm,
}

/// MS level of a TDF frame (`getMSMSStage`). Unknown MsMsType values fail closed.
fn tdf_ms_level(frame: &FrameInfo) -> Result<i32> {
    match frame.msms_type {
        MSMS_MS1 => Ok(1),
        MSMS_MRM | MSMS_PASEF | MSMS_DIA_PASEF | MSMS_PRM_PASEF => Ok(2),
        // TimsFrame: `throw runtime_error("Unhandled msmsType: " ...)`.
        t => Err(Error::Unsupported(format!(
            "[Reader_Bruker] TDF frame {} has MsMsType {t} (Unhandled msmsType); only 0 (MS1), 2 (MS/MS), 8 (ddaPASEF), 9 (diaPASEF) and 10 (prm-PASEF) are supported",
            frame.id
        ))),
    }
}

/// Isolation of one MS/MS spectrum (`getFragmentationData` + `getIsolationData`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Isolation {
    /// Selected ion m/z (`fragMZs[i]`).
    pub selected_mz: f64,
    /// Isolation target m/z.
    pub isolation_mz: f64,
    /// Full isolation width.
    pub isolation_width: f64,
    /// Collision energy as reported (0 when the SDK reports none).
    pub collision_energy: f64,
    /// Precursor intensity (0 when none).
    pub intensity: f64,
    /// Charge (0 when unknown).
    pub charge: i32,
    /// ddaPASEF: `Precursors.Id`.
    pub precursor_id: Option<u64>,
    /// ddaPASEF precursor apex as a fractional 0-based scan number.
    pub precursor_scan: Option<f64>,
    /// prm-PASEF: `PrmTargets.OneOverK0`, the 1/K0 the method states for the target.
    pub target_one_over_k0: Option<f64>,
}

/// One isolation window of a TDF frame over 0-based scans `[begin, end)`.
#[derive(Clone, Debug)]
pub(crate) struct Window {
    pub begin: u32,
    pub end: u32,
    pub isolation: Isolation,
}

/// Per-frame state of a TDF acquisition.
pub(crate) struct TdfFrame {
    pub info: FrameInfo,
    pub ms_level: i32,
    /// Isolation windows sorted by first scan (ddaPASEF precursors or diaPASEF windows).
    pub windows: Vec<Window>,
    /// MS/MS (MsMsType 2) isolation covering the whole frame.
    pub whole_frame_isolation: Option<Isolation>,
    /// diaPASEF window group (0 for other frames).
    pub window_group: u32,
}

/// One spectrum in combined-ion-mobility order (and one TIC/BPC point): a frame or the
/// part of a frame one isolation window covers, as 0-based scans `[begin, end)`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Combined {
    pub frame: u32,
    pub begin: u32,
    pub end: u32,
    /// Index into the frame's `windows`, if the entry is one window.
    pub window: Option<u32>,
}

/// One contiguous run of per-scan spectra: `count` scans of frame `frame` from 0-based `first`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScanRun {
    pub frame: u32,
    pub first: u32,
    pub count: u32,
    /// The ddaPASEF/prm-PASEF window the run's scans belong to (None: no precursor info,
    /// or diaPASEF, whose scans take the window with the largest first scan at or below them).
    pub window: Option<u32>,
    /// Index of the run's first spectrum.
    pub start: usize,
}

/// A decoded TDF frame: m/z (calibrated), intensity and scan offsets.
pub(crate) struct DecodedFrame {
    pub scan_offsets: Vec<usize>,
    pub mz: Vec<f64>,
    /// Intensities as the SDK reports them (see [`intensity_rule`]).
    pub intensity: Vec<f64>,
}

pub(crate) struct Tdf {
    pub reader: TdfReader,
    pub frames: Vec<TdfFrame>,
    pub frame_pos: HashMap<u64, u32>,
    /// Per-scan spectra (default mode).
    pub runs: Vec<ScanRun>,
    pub run_total: usize,
    /// Combined spectra / chromatogram points, filtered by preferOnlyMsLevel.
    pub combined: Vec<Combined>,
    /// First listed frame of each `Frames.TimsCalibration` value.
    mobility_frames: HashMap<u64, u64>,
    mz_models: Mutex<HashMap<u32, MzModel>>,
    mobility_models: Mutex<HashMap<u32, MobilityModel>>,
    cache: Mutex<Vec<(u32, Arc<DecodedFrame>)>>,
    /// One lock per frame being decoded, so concurrent readers of one frame decode it once.
    decoding: Mutex<HashMap<u32, Arc<Mutex<()>>>>,
    /// `DiaFrameMsMsWindows` rows by group, for the instrument configuration user params.
    pub dia_windows: Vec<(u32, Window)>,
    /// Whether intensities are normalized by their frame's AccumulationTime (see
    /// [`intensity_rule`]).
    pub normalize_intensity: bool,
    /// diaPASEF frames are passed whole (`isPassEntireDiaPasefFrame`): set by
    /// `--passEntireDiaPasefFrame`, or by the SDK's heuristic for diagonal schemes
    /// (Synchro-PASEF), where a window group has nearly one window per scan.
    pub pass_entire: bool,
    /// The PASEF isolation table in use.
    pub kind: PasefKind,
    /// Per window group (index = group - 1), when `pass_entire`: the scans its windows cover,
    /// in `DiaFrameMsMsWindows` row order (a scan covered twice is listed twice), each with
    /// the isolation bounds pwiz's table gives that scan (`getActiveScansByWindowGroup`,
    /// `isolationMzLow/HighByScanNumberByWindowGroup_`).
    pub active_scans: HashMap<u32, Vec<ActiveScan>>,
}

/// Most scans (summed over window rows) a whole-frame diaPASEF window table may cover. A
/// Synchro-PASEF run covers about 4 groups x 927 rows; real tables are far below this.
const MAX_WHOLE_FRAME_SCANS: u64 = 1 << 24;

/// One scan of a whole diaPASEF frame: 0-based scan and its isolation bounds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ActiveScan {
    pub scan: u32,
    pub low: f64,
    pub high: f64,
}

pub(crate) struct Tsf {
    pub reader: TsfReader,
    pub frames: Vec<TsfFrameInfo>,
    pub frame_pos: HashMap<u64, u32>,
    /// FrameMsMsInfo by frame id.
    pub msms: HashMap<u64, Isolation>,
    /// MaldiFrameInfo (chip, spot) by frame id.
    pub maldi: HashMap<u64, (i64, String)>,
    /// Frames passing preferOnlyMsLevel, as positions in `frames`.
    /// Frames with a profile that are not in `spectra`, as `NumPeaks` counts no peak.
    pub profiles_without_peaks: usize,
    pub spectra: Vec<u32>,
    pub has_profile: bool,
    pub has_line: bool,
    mz_models: Mutex<HashMap<u32, MzModel>>,
}

// One per open run, never moved around: its size does not matter.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Backend {
    Tdf(Tdf),
    Tsf(Tsf),
}

/// pwiz `CompassData` for TDF/TSF.
pub(crate) struct CompassData {
    pub backend: Backend,
    pub combine: bool,
    pub global: rawbridge_bruker::tdf::GlobalMetadata,
}

fn row_f64(row: &MetadataRow, name: &str) -> Option<f64> {
    row.get(name).and_then(SqlValue::as_f64)
}
fn row_i64(row: &MetadataRow, name: &str) -> Option<i64> {
    row.get(name).and_then(SqlValue::as_i64)
}
fn row_str(row: &MetadataRow, name: &str) -> Option<String> {
    row.get(name).and_then(SqlValue::as_str).map(str::to_owned)
}

/// A nullable number of a table pwiz reads with SQLite: NULL is 0, as `sqlite3_column_double`
/// gives it. A missing column (pwiz's query fails) or a value of another type is an error.
pub(crate) fn nullable_f64(row: &MetadataRow, table: &str, name: &str) -> Result<f64> {
    match row.get(name) {
        Some(SqlValue::Null) => Some(0.0),
        Some(v) => v.as_f64().filter(|x| x.is_finite()),
        None => None,
    }
    .ok_or_else(|| not_a_number(table, name))
}

/// [`nullable_f64`] for an integer column.
pub(crate) fn nullable_i64(row: &MetadataRow, table: &str, name: &str) -> Result<i64> {
    match row.get(name) {
        Some(SqlValue::Null) => Some(0),
        Some(v) => v.as_i64(),
        None => None,
    }
    .ok_or_else(|| not_a_number(table, name))
}

fn not_a_number(table: &str, name: &str) -> Error {
    Error::Malformed(format!(
        "[Reader_Bruker] {table}.{name} is missing or not a number"
    ))
}

fn optional_table(db: &MetadataDatabase, name: &str) -> Result<Vec<MetadataRow>> {
    if !db.has_table(name).map_err(tdf_err)? {
        return Ok(Vec::new());
    }
    db.table(name).map_err(tdf_err)
}

/// `FrameMsMsInfo` rows (MS/MS frames of TDF and TSF): selected ion = isolation target =
/// TriggerMass, charge from PrecursorCharge, no collision energy (the oracle reports none
/// even where the column holds a value).
fn frame_msms_info(db: &MetadataDatabase) -> Result<HashMap<u64, Isolation>> {
    let mut map = HashMap::new();
    for row in optional_table(db, "FrameMsMsInfo")? {
        let frame = row_i64(&row, "Frame")
            .and_then(|f| u64::try_from(f).ok())
            .ok_or_else(|| {
                Error::Malformed("[Reader_Bruker] FrameMsMsInfo.Frame is not a frame id".into())
            })?;
        let trigger = row_f64(&row, "TriggerMass").ok_or_else(|| {
            Error::Malformed(format!(
                "[Reader_Bruker] FrameMsMsInfo frame {frame} has no TriggerMass"
            ))
        })?;
        let width = nullable_f64(&row, "FrameMsMsInfo", "IsolationWidth")?;
        let charge = nullable_i64(&row, "FrameMsMsInfo", "PrecursorCharge")? as i32;
        map.insert(
            frame,
            Isolation {
                selected_mz: trigger,
                isolation_mz: trigger,
                isolation_width: width,
                collision_energy: 0.0,
                intensity: 0.0,
                charge,
                precursor_scan: None,
                target_one_over_k0: None,
                precursor_id: None,
            },
        );
    }
    Ok(map)
}

/// diaPASEF windows of a frame as the SDK reader groups them (`GROUP BY Frame, IsolationMz,
/// IsolationWidth`): one window per isolation, over MIN(ScanNumBegin)..MAX(ScanNumEnd), with
/// the average collision energy; windows keyed by first scan, a later one replacing an
/// earlier one with the same first scan.
fn merge_dia_windows(windows: &[Window]) -> Vec<Window> {
    // Linear in the number of windows: a hash map from isolation to merged window, then a
    // map from first scan (a later window replaces an earlier one with the same first scan).
    let mut index: HashMap<(u64, u64), usize> = HashMap::with_capacity(windows.len());
    let mut merged: Vec<(Window, f64, usize)> = Vec::with_capacity(windows.len());
    for w in windows {
        let key = (
            w.isolation.isolation_mz.to_bits(),
            w.isolation.isolation_width.to_bits(),
        );
        match index.get(&key) {
            Some(&k) => {
                let (m, ce, n) = &mut merged[k];
                m.begin = m.begin.min(w.begin);
                m.end = m.end.max(w.end);
                *ce += w.isolation.collision_energy;
                *n += 1;
            }
            None => {
                index.insert(key, merged.len());
                merged.push((w.clone(), w.isolation.collision_energy, 1));
            }
        }
    }
    let mut by_begin: std::collections::BTreeMap<u32, Window> = std::collections::BTreeMap::new();
    for (mut w, ce, n) in merged {
        if n > 1 {
            w.isolation.collision_energy = ce / n as f64;
        }
        by_begin.insert(w.begin, w);
    }
    by_begin.into_values().collect()
}

/// An acquisition an oracle fixture verifies a reader mode on: GlobalMetadata
/// `InstrumentName` and `AcquisitionSoftwareVersion`, and every frame's polarity and ScanMode.
struct VerifiedAcquisition {
    mode: &'static str,
    instrument: &'static str,
    software_version: &'static str,
    positive: bool,
    scan_mode: u32,
}

/// prm-PASEF: PXD036594 (tests/bruker_fixtures/PXD036594_prm_frames_3204-3224.d).
const PRM_VERIFIED: [VerifiedAcquisition; 1] = [VerifiedAcquisition {
    mode: "prm-PASEF",
    instrument: "timsTOF Pro",
    software_version: "2.0.18.0",
    positive: true,
    scan_mode: 10,
}];

/// Whole diaPASEF frames (Synchro-PASEF): PXD037766
/// (tests/bruker_fixtures/PXD037766_SyS_frames_601-611.d and the full 3 min run).
const WHOLE_FRAME_VERIFIED: [VerifiedAcquisition; 1] = [VerifiedAcquisition {
    mode: "whole diaPASEF frames",
    instrument: "impacTEM-pt",
    software_version: "3.0.21",
    positive: true,
    scan_mode: 9,
}];

/// Warns unless the run matches one acquisition in `verified`: pwiz reads these modes from the
/// same tables on every instrument (TimsData.cpp), but only these were compared with its output.
fn warn_unverified_mode(
    meta: &rawbridge_bruker::tdf::GlobalMetadata,
    frames: &[TdfFrame],
    verified: &[VerifiedAcquisition],
) {
    let instrument = meta.text("InstrumentName").unwrap_or("");
    let version = meta.text("AcquisitionSoftwareVersion").unwrap_or("");
    let ok = verified.iter().any(|v| {
        v.instrument == instrument
            && v.software_version == version
            && frames.iter().all(|f| {
                f.info.scan_mode == Some(v.scan_mode)
                    && matches!(
                        (v.positive, f.info.polarity),
                        (true, rawbridge_bruker::tdf::Polarity::Positive)
                            | (false, rawbridge_bruker::tdf::Polarity::Negative)
                    )
            })
    });
    if ok {
        return;
    }
    let list: Vec<String> = verified
        .iter()
        .map(|v| {
            format!(
                "{} {} ({} mode, ScanMode {})",
                v.instrument,
                v.software_version,
                if v.positive { "positive" } else { "negative" },
                v.scan_mode
            )
        })
        .collect();
    warn(&format!(
        "[Reader_Bruker] {} compared with msconvert only on {}; this run is {instrument:?} {version:?}",
        verified[0].mode,
        list.join(", ")
    ));
}

/// `PrmFrameMsMsInfo f JOIN PrmTargets t ON t.Id = f.Target`, as (frame id, window).
fn prm_frame_msms_info(db: &MetadataDatabase) -> Result<Vec<(u64, Window)>> {
    let rows = optional_table(db, "PrmFrameMsMsInfo")?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut targets = HashMap::new();
    for t in optional_table(db, "PrmTargets")? {
        if let Some(id) = row_i64(&t, "Id") {
            targets.insert(id, t);
        }
    }
    let bad = |what: &str| Error::Malformed(format!("[Reader_Bruker] PrmFrameMsMsInfo {what}"));
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let frame = row_i64(&row, "Frame")
            .and_then(|f| u64::try_from(f).ok())
            .ok_or_else(|| bad("Frame is not a frame id"))?;
        let int = |name: &str| {
            row_i64(&row, name)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| bad(&format!("frame {frame} has no {name}")))
        };
        let real = |name: &str| {
            row_f64(&row, name).ok_or_else(|| bad(&format!("frame {frame} has no {name}")))
        };
        let (begin, end) = (int("ScanNumBegin")?, int("ScanNumEnd")?);
        let (isolation_mz, width, ce) = (
            real("IsolationMz")?,
            real("IsolationWidth")?,
            real("CollisionEnergy")?,
        );
        let target = row_i64(&row, "Target")
            .and_then(|t| targets.get(&t))
            .ok_or_else(|| bad(&format!("frame {frame} has no PrmTargets row")))?;
        let mono = nullable_f64(target, "PrmTargets", "MonoisotopicMz")?;
        out.push((
            frame,
            Window {
                begin,
                end,
                isolation: Isolation {
                    selected_mz: if mono > 0.0 { mono } else { isolation_mz },
                    isolation_mz,
                    isolation_width: width,
                    collision_energy: ce,
                    intensity: 0.0,
                    charge: nullable_i64(target, "PrmTargets", "Charge")? as i32,
                    precursor_scan: Some(0.0),
                    target_one_over_k0: row_f64(target, "OneOverK0").filter(|k| *k > 0.0),
                    precursor_id: None,
                },
            },
        ));
    }
    // ORDER BY Frame, ScanNumBegin
    out.sort_by_key(|(f, w)| (*f, w.begin));
    Ok(out)
}

/// Active scans of each window group for whole diaPASEF frames (TimsDataImpl constructor):
/// `isolationMzLow/High` per scan are written for ScanNumBegin..=ScanNumEnd of each row in
/// table order (the last row to write a scan wins; the exclusive end is written too), and the
/// active scans are ScanNumBegin..ScanNumEnd of each row, in row order.
fn whole_frame_scans(
    groups: usize,
    windows: &[(u32, Window)],
    max_scans: usize,
) -> Result<HashMap<u32, Vec<ActiveScan>>> {
    let bad = |g: u32| {
        Error::Malformed(format!(
            "[Reader_Bruker] diaPASEF window group {g} is outside 1..{groups} or its scans outside the frames"
        ))
    };
    // Bound the work before allocating: the bounds written and the active scans listed are at
    // most the windows' scan counts (plus one each), so a crafted table cannot ask for more.
    let mut points: u64 = 0;
    for (g, w) in windows {
        if *g == 0 || *g as usize > groups || w.begin > w.end || w.end as usize > max_scans {
            return Err(bad(*g));
        }
        points += u64::from(w.end - w.begin) + 1;
    }
    if points > MAX_WHOLE_FRAME_SCANS {
        return Err(Error::Unsupported(format!(
            "[Reader_Bruker] diaPASEF windows cover {points} scans, more than the {MAX_WHOLE_FRAME_SCANS} a whole-frame table may hold"
        )));
    }
    // (group, scan) -> isolation bounds, the last row to write a scan winning.
    let mut bounds: HashMap<(u32, u32), (f64, f64)> = HashMap::with_capacity(points as usize);
    for (g, w) in windows {
        let lo = w.isolation.isolation_mz - w.isolation.isolation_width / 2.0;
        let hi = w.isolation.isolation_mz + w.isolation.isolation_width / 2.0;
        for s in w.begin..=w.end {
            bounds.insert((*g, s), (lo, hi));
        }
    }
    let mut active: HashMap<u32, Vec<ActiveScan>> = HashMap::new();
    for (g, w) in windows {
        let list = active.entry(*g).or_default();
        for s in w.begin..w.end {
            let (low, high) = bounds[&(*g, s)];
            list.push(ActiveScan { scan: s, low, high });
        }
    }
    Ok(active)
}

impl Tdf {
    fn open(
        path: &Path,
        prefer_only_ms_level: i32,
        allow_msms_without_precursor: bool,
        pass_entire_dia_pasef_frame: bool,
    ) -> Result<Tdf> {
        let reader = TdfReader::open(path).map_err(tdf_err)?;
        let (schema_major, _) = schema_version(reader.global_metadata(), "TDF")?;
        let times: Vec<(u64, Option<f64>, Option<f64>)> = reader
            .frames()
            .map(|f| (f.id, f.accumulation_time_ms, f.ramp_time_ms))
            .collect();
        let normalize_intensity = intensity_rule(reader.compression_type(), schema_major, &times)?;
        let db = reader.metadata();
        let mut frames: Vec<TdfFrame> = Vec::new();
        let mut frame_pos = HashMap::new();
        for info in reader.frames() {
            let ms_level = tdf_ms_level(info)?;
            frame_pos.insert(info.id, frames.len() as u32);
            frames.push(TdfFrame {
                info: info.clone(),
                ms_level,
                windows: Vec::new(),
                whole_frame_isolation: None,
                window_group: 0,
            });
        }

        // ddaPASEF
        let precursors: HashMap<u64, rawbridge_bruker::tdf::Precursor> = reader
            .precursors()
            .map_err(tdf_err)?
            .into_iter()
            .map(|p| (p.id, p))
            .collect();
        // (table, frame) of the isolations of frames that `Frames` does not list
        let mut missing: Vec<(&str, u64)> = Vec::new();
        let pasef = reader.pasef_frame_msms_info().map_err(tdf_err)?;
        let is_dda_pasef = !pasef.is_empty();
        for row in pasef {
            let Some(&pos) = frame_pos.get(&row.frame) else {
                missing.push(("PasefFrameMsMsInfo", row.frame));
                continue;
            };
            // `JOIN Precursors p ON p.id=f.precursor`: a row without a precursor (the column
            // may be NULL) is not an isolation, and its scans carry no precursor.
            let Some(p) = row.precursor.and_then(|id| precursors.get(&id)) else {
                continue;
            };
            let isolation = Isolation {
                // TimsSpectrum::getFragmentationData: MonoisotopicMz, or IsolationMz when it is
                // NULL or not positive.
                selected_mz: p
                    .monoisotopic_mz
                    .filter(|mz| *mz > 0.0)
                    .unwrap_or(row.isolation_mz),
                isolation_mz: row.isolation_mz,
                isolation_width: row.isolation_width,
                collision_energy: row.collision_energy,
                intensity: p.intensity,
                charge: p.charge.unwrap_or(0) as i32,
                precursor_id: Some(p.id),
                precursor_scan: p.scan_number,
                target_one_over_k0: None,
            };
            frames[pos as usize].windows.push(Window {
                begin: row.scan_num_begin,
                end: row.scan_num_end,
                isolation,
            });
        }

        // diaPASEF
        let mut dia_windows: Vec<(u32, Window)> = Vec::new();
        let mut groups: HashMap<u32, Vec<Window>> = HashMap::new();
        for w in reader.dia_frame_msms_windows().map_err(tdf_err)? {
            let window = Window {
                begin: w.scan_num_begin,
                end: w.scan_num_end,
                isolation: Isolation {
                    selected_mz: w.isolation_mz,
                    isolation_mz: w.isolation_mz,
                    isolation_width: w.isolation_width,
                    collision_energy: w.collision_energy,
                    intensity: 0.0,
                    charge: 0,
                    precursor_id: None,
                    precursor_scan: None,
                    target_one_over_k0: None,
                },
            };
            dia_windows.push((w.window_group, window.clone()));
            groups.entry(w.window_group).or_default().push(window);
        }
        // Not used when there are ddaPASEF rows (`isDiaPasef = !isDdaPasef && ...`).
        let dia_info = if is_dda_pasef {
            Vec::new()
        } else {
            reader.dia_frame_msms_info().map_err(tdf_err)?
        };
        let has_dia_info = !dia_info.is_empty();
        for info in dia_info {
            let Some(&pos) = frame_pos.get(&info.frame) else {
                missing.push(("DiaFrameMsMsInfo", info.frame));
                continue;
            };
            let windows = groups.get(&info.window_group).ok_or_else(|| {
                Error::Malformed(format!(
                    "[Reader_Bruker] frame {} uses diaPASEF window group {} which has no windows",
                    info.frame, info.window_group
                ))
            })?;
            let f = &mut frames[pos as usize];
            f.window_group = info.window_group;
            f.windows.extend(windows.iter().cloned());
        }

        // prm-PASEF (PrmFrameMsMsInfo JOIN PrmTargets), used only without ddaPASEF and
        // diaPASEF rows: selected ion = PrmTargets.MonoisotopicMz (IsolationMz if not
        // positive), charge from PrmTargets, no precursor intensity, and the combined
        // spectrum's 1/K0 taken at scan 0 (`avgScanNumber = 0`).
        let prm = if !is_dda_pasef && !has_dia_info {
            prm_frame_msms_info(db)?
        } else {
            Vec::new()
        };
        let has_prm_info = !prm.is_empty();
        if has_prm_info {
            warn_unverified_mode(reader.global_metadata(), &frames, &PRM_VERIFIED);
        }
        for (frame, window) in prm {
            let Some(&pos) = frame_pos.get(&frame) else {
                missing.push(("PrmFrameMsMsInfo", frame));
                continue;
            };
            frames[pos as usize].windows.push(window);
        }
        if let Some((table, frame)) = missing.first() {
            warn(&format!(
                "[Reader_Bruker] {} rows of {table} skipped: their frames are not in the file, first frame {frame}",
                missing.len()
            ));
        }
        let kind = if is_dda_pasef {
            PasefKind::Dda
        } else if has_dia_info {
            PasefKind::Dia
        } else if has_prm_info {
            PasefKind::Prm
        } else {
            PasefKind::None
        };

        // MS/MS frames (MsMsType 2)
        for (frame, iso) in frame_msms_info(db)? {
            if let Some(&pos) = frame_pos.get(&frame) {
                frames[pos as usize].whole_frame_isolation = Some(iso);
            }
        }

        // Whole diaPASEF frames (TimsDataImpl constructor): the SDK's DiagonalPASEF heuristic
        // compares MAX(NumScans) of all frames with the largest window count of a group.
        let is_dia_pasef = kind == PasefKind::Dia;
        let mut pass_entire = false;
        let mut active_scans = HashMap::new();
        if is_dia_pasef {
            let max_scans = frames.iter().map(|f| f.info.scan_count).max().unwrap_or(0);
            let max_per_group = groups.values().map(Vec::len).max().unwrap_or(0);
            pass_entire = pass_entire_dia_pasef_frame
                || (max_scans >= max_per_group && max_scans - max_per_group < 10);
            if pass_entire {
                warn_unverified_mode(reader.global_metadata(), &frames, &WHOLE_FRAME_VERIFIED);
                let groups = optional_table(db, "DiaFrameMsMsWindowGroups")?.len();
                active_scans = whole_frame_scans(groups, &dia_windows, max_scans)?;
                for f in frames.iter_mut().filter(|f| f.window_group > 0) {
                    if !active_scans.contains_key(&f.window_group) {
                        return Err(Error::Malformed(format!(
                            "[Reader_Bruker] frame {} uses diaPASEF window group {}, outside DiaFrameMsMsWindowGroups",
                            f.info.id, f.window_group
                        )));
                    }
                    // SELECT MIN(ScanNumBegin), MAX(ScanNumEnd) ... GROUP BY Frame: one window,
                    // its isolation the group's whole m/z range (SpectrumList_Bruker).
                    let begin = f.windows.iter().map(|w| w.begin).min().unwrap_or(0);
                    let end = f.windows.iter().map(|w| w.end).max().unwrap_or(0);
                    let end = end.min(f.info.scan_count as u32);
                    let low = f
                        .windows
                        .iter()
                        .map(|w| w.isolation.isolation_mz - w.isolation.isolation_width / 2.0)
                        .fold(f64::MAX, f64::min);
                    let high = f
                        .windows
                        .iter()
                        .map(|w| w.isolation.isolation_mz + w.isolation.isolation_width / 2.0)
                        .fold(0.0, f64::max);
                    let width = high - low;
                    let mz = low + width / 2.0;
                    f.windows = vec![Window {
                        begin,
                        end,
                        isolation: Isolation {
                            selected_mz: mz,
                            isolation_mz: mz,
                            isolation_width: width,
                            collision_energy: 0.0,
                            intensity: 0.0,
                            charge: 0,
                            precursor_id: None,
                            precursor_scan: None,
                            target_one_over_k0: None,
                        },
                    }];
                }
            }
        }

        for f in &mut frames {
            if is_dia_pasef && !pass_entire && f.window_group > 0 {
                f.windows = merge_dia_windows(&f.windows);
            }
            f.windows.sort_by_key(|w| w.begin);
            if is_dia_pasef && f.window_group > 0 {
                // "some data has ScanNumEnd > NumScans ... so clamp it here"
                for w in &mut f.windows {
                    w.end = w.end.min(f.info.scan_count as u32);
                }
            }
            for w in &f.windows {
                if w.begin >= w.end || w.end as usize > f.info.scan_count {
                    return Err(Error::Malformed(format!(
                        "[Reader_Bruker] frame {} has isolation window over scans {}..{} outside its {} scans",
                        f.info.id, w.begin, w.end, f.info.scan_count
                    )));
                }
            }
            // Windows may overlap (each window's scans are listed under it, as the SDK does).
        }

        let level_ok = |level: i32| prefer_only_ms_level <= 0 || level == prefer_only_ms_level;

        // Per-scan spectra (TimsDataImpl constructor): MS1 frames list every scan; diaPASEF
        // frames the scans of each window (none if the frame has no DiaFrameMsMsInfo row);
        // other MS/MS frames without PASEF rows every scan; with PASEF rows, each window's
        // scans (a scan under two overlapping windows is listed twice) and, when
        // allowMsMsWithoutPrecursor, the scans before, between and after the windows.
        // Frames without peaks (NumPeaks = 0) list no scans at all, and the frames after
        // them list normally (oracle: an empty ddaPASEF frame of PRIDE PXD036134, and one
        // MS1 and one diaPASEF frame blanked the same way; tests/bruker_public_slices.rs).
        let mut runs = Vec::new();
        let mut total = 0usize;
        let mut push = |frame: usize, first: u32, end: u32, window: Option<u32>| {
            if end > first {
                runs.push(ScanRun {
                    frame: frame as u32,
                    first,
                    count: end - first,
                    window,
                    start: total,
                });
                total += (end - first) as usize;
            }
        };
        for (pos, f) in frames.iter().enumerate() {
            if !level_ok(f.ms_level) || f.info.peak_count == 0 {
                continue;
            }
            let n = f.info.scan_count as u32;
            if f.ms_level == 1 {
                push(pos, 0, n, None);
            } else if is_dia_pasef {
                for w in &f.windows {
                    push(pos, w.begin, w.end, None);
                }
            } else if f.windows.is_empty() {
                push(pos, 0, n, None);
            } else if allow_msms_without_precursor {
                let mut prev_end = 0;
                for (k, w) in f.windows.iter().enumerate() {
                    push(pos, prev_end, w.begin, None);
                    push(pos, w.begin, w.end, Some(k as u32));
                    prev_end = w.end;
                }
                push(pos, prev_end, n, None);
            } else {
                for (k, w) in f.windows.iter().enumerate() {
                    push(pos, w.begin, w.end, Some(k as u32));
                }
            }
        }

        // Combined spectra: one per window of a PASEF/diaPASEF frame, otherwise one per frame.
        // Frames without peaks (NumPeaks = 0) have no combined spectrum (oracle: 386
        // ddaPASEF windows of 28 empty frames are absent from the Ultra 2 corpus file).
        let mut combined = Vec::new();
        for (pos, f) in frames.iter().enumerate() {
            if !level_ok(f.ms_level) || f.info.peak_count == 0 {
                continue;
            }
            if f.ms_level > 1 && is_dia_pasef && f.windows.is_empty() {
                // A diaPASEF frame without DiaFrameMsMsInfo has no combined spectrum.
                continue;
            }
            if f.ms_level > 1 && !f.windows.is_empty() {
                for (k, w) in f.windows.iter().enumerate() {
                    combined.push(Combined {
                        frame: pos as u32,
                        begin: w.begin,
                        end: w.end,
                        window: Some(k as u32),
                    });
                }
            } else {
                combined.push(Combined {
                    frame: pos as u32,
                    begin: 0,
                    end: f.info.scan_count as u32,
                    window: None,
                });
            }
        }

        let mut mobility_frames = HashMap::new();
        for f in frames
            .iter()
            .filter(|f| level_ok(f.ms_level) && f.info.peak_count > 0)
        {
            if let Some(id) = f.info.mobility_calibration_id {
                mobility_frames.entry(id).or_insert(f.info.id);
            }
        }

        Ok(Tdf {
            reader,
            mobility_frames,
            frames,
            frame_pos,
            runs,
            run_total: total,
            combined,
            mz_models: Mutex::new(HashMap::new()),
            mobility_models: Mutex::new(HashMap::new()),
            cache: Mutex::new(Vec::new()),
            decoding: Mutex::new(HashMap::new()),
            dia_windows,
            normalize_intensity,
            pass_entire,
            active_scans,
            kind,
        })
    }

    /// The diaPASEF MS2 frames with peaks but without a `DiaFrameMsMsInfo` row, which give no
    /// spectrum.
    pub fn frames_without_window(&self) -> usize {
        let is_dia = self.kind == PasefKind::Dia;
        let without = |f: &&TdfFrame| {
            is_dia && f.ms_level > 1 && f.windows.is_empty() && f.info.peak_count > 0
        };
        self.frames.iter().filter(without).count()
    }

    /// (frame position, 0-based scan) of per-scan spectrum `index`.
    pub fn scan_at(&self, index: usize) -> Option<(u32, u32)> {
        self.scan_window_at(index).map(|(f, s, _)| (f, s))
    }

    /// (frame position, 0-based scan, window of its run) of per-scan spectrum `index`.
    pub fn scan_window_at(&self, index: usize) -> Option<(u32, u32, Option<u32>)> {
        let k = self.runs.partition_point(|r| r.start <= index);
        let r = self.runs.get(k.checked_sub(1)?)?;
        let off = index - r.start;
        (off < r.count as usize).then_some((r.frame, r.first + off as u32, r.window))
    }

    /// Index of the per-scan spectrum for (frame id, 1-based scan).
    pub fn index_of(&self, frame: u64, scan: u32) -> Option<usize> {
        let pos = *self.frame_pos.get(&frame)?;
        let scan0 = scan.checked_sub(1)?;
        let k = self
            .runs
            .partition_point(|r| (r.frame, r.first) <= (pos, scan0));
        let r = self.runs.get(k.checked_sub(1)?)?;
        (r.frame == pos && scan0 < r.first + r.count).then(|| r.start + (scan0 - r.first) as usize)
    }

    pub fn mz_model(&self, pos: u32) -> Result<MzModel> {
        let mut m = self.mz_models.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = m.get(&pos) {
            return Ok(*x);
        }
        let model = self
            .reader
            .mz_model(self.frames[pos as usize].info.id)
            .map_err(tdf_err)?;
        m.insert(pos, model);
        Ok(model)
    }

    /// The frame whose mobility calibration frame `pos` is read with: TimsDataImpl converts scan
    /// numbers once per `Frames.TimsCalibration` value, with the first frame that has it. This
    /// matters when a calibration state (`calibration.sqlite`) has more rows than the acquisition.
    fn mobility_frame(&self, pos: u32) -> u64 {
        let info = &self.frames[pos as usize].info;
        info.mobility_calibration_id
            .and_then(|id| self.mobility_frames.get(&id))
            .copied()
            .unwrap_or(info.id)
    }

    pub fn mobility_model(&self, pos: u32) -> Result<MobilityModel> {
        let mut m = self
            .mobility_models
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(x) = m.get(&pos) {
            return Ok(*x);
        }
        let model = self
            .reader
            .mobility_model(self.mobility_frame(pos))
            .map_err(tdf_err)?;
        m.insert(pos, model);
        Ok(model)
    }

    /// 1/K0 of a (fractional) 0-based scan number of frame `pos`.
    pub fn one_over_k0(&self, pos: u32, scan: f64) -> Result<f64> {
        self.mobility_model(pos)?.one_over_k0(scan).map_err(tdf_err)
    }

    /// Decoded frame, cached (spectra are read scan by scan from the same frame).
    pub fn decoded(&self, pos: u32) -> Result<Arc<DecodedFrame>> {
        let cached = || {
            let c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            c.iter().find(|(p, _)| *p == pos).map(|(_, f)| f.clone())
        };
        if let Some(f) = cached() {
            return Ok(f);
        }
        // Worker threads read neighbouring scans of one frame at once: let one decode it.
        let lock = self
            .decoding
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(pos)
            .or_default()
            .clone();
        let result = {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            match cached() {
                Some(f) => Ok(f),
                None => self.decode(pos),
            }
        };
        let mut d = self.decoding.lock().unwrap_or_else(|e| e.into_inner());
        if Arc::strong_count(&lock) == 2 {
            d.remove(&pos);
        }
        result
    }

    fn decode(&self, pos: u32) -> Result<Arc<DecodedFrame>> {
        let info = &self.frames[pos as usize].info;
        let mut frame = Frame::default();
        let mut buffers = DecodeBuffers::default();
        if info.peak_count > 0 || info.scan_count > 0 {
            // A frame cut off by the end of analysis.tdf_bin: the SDK reports its first
            // Frames.NumScans scans when those are whole. Hela_QC_PASEF's pwiz copy cuts frame 6
            // (NumScans 100) after 312 whole LZF scans; the reference lists 100 scans with 1391
            // peaks, exactly the first 100 read here. A cut inside the first NumScans scans has
            // no reference and fails closed; a truncated Zstandard frame is an error upstream.
            let truncation = self
                .reader
                .read_frame_allow_truncation(info.id, &mut buffers, &mut frame)
                .map_err(tdf_err)?;
            if let Some(t) = truncation
                && t.scans_read < info.scan_count
            {
                return Err(Error::Unsupported(format!(
                    "[Reader_Bruker] frame {} is truncated by the end of analysis.tdf_bin ({} of {} bytes present): only {} of its Frames.NumScans {} scans are whole, and what the vendor reader reports for the rest is unverified",
                    info.id, t.bytes_available, t.bytes_declared, t.scans_read, info.scan_count
                )));
            }
        }
        // The SDK reads Frames.NumScans scans; an LZF frame may store more (never fewer).
        let n = info.scan_count;
        let mut offsets = frame.scan_offsets;
        if offsets.is_empty() {
            offsets.push(0);
        }
        if offsets.len() < n + 1 {
            if frame.tof_indices.is_empty() {
                offsets.resize(n + 1, 0);
            } else {
                return Err(Error::Malformed(format!(
                    "[Reader_Bruker] frame {} decodes {} scans but Frames.NumScans is {n}",
                    info.id,
                    offsets.len() - 1
                )));
            }
        }
        let end = offsets[n];
        offsets.truncate(n + 1);
        let mut tof = frame.tof_indices;
        let mut raw = frame.intensities;
        tof.truncate(end);
        raw.truncate(end);
        let intensity = if self.normalize_intensity {
            // checked for every frame by `intensity_rule`
            let time = self.frames[pos as usize].info.accumulation_time_ms;
            let time = time.ok_or_else(|| {
                Error::Malformed("[Reader_Bruker] frame without AccumulationTime".into())
            })?;
            raw.iter().map(|&i| normalized_intensity(i, time)).collect()
        } else {
            raw.iter().map(|&i| f64::from(i)).collect()
        };
        let model = self.mz_model(pos)?;
        let mz = tof
            .iter()
            .map(|&t| model.mz(f64::from(t)).map_err(tdf_err))
            .collect::<Result<Vec<f64>>>()?;
        let decoded = Arc::new(DecodedFrame {
            scan_offsets: offsets,
            mz,
            intensity,
        });
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        c.retain(|(p, _)| *p != pos);
        c.push((pos, decoded.clone()));
        if c.len() > 8 {
            c.remove(0);
        }
        Ok(decoded)
    }

    /// Isolation of 0-based scan `scan` of frame `pos`, if any.
    /// Isolation of a per-scan spectrum (`getIsolationData`): its PASEF window if it has one;
    /// for a diaPASEF frame the window with the largest first scan at or below the scan
    /// (`upper_bound(scanBegin)`, then one back); otherwise the frame's FrameMsMsInfo row.
    pub fn isolation_at(&self, pos: u32, scan: u32, window: Option<u32>) -> Option<&Isolation> {
        let f = &self.frames[pos as usize];
        if let Some(k) = window {
            return f.windows.get(k as usize).map(|w| &w.isolation);
        }
        if self.kind == PasefKind::Dia && f.window_group > 0 && !f.windows.is_empty() {
            let k = f.windows.partition_point(|w| w.begin <= scan);
            return f.windows.get(k.checked_sub(1)?).map(|w| &w.isolation);
        }
        f.whole_frame_isolation.as_ref()
    }
}

/// The (TOF index, intensity) points of a profile spectrum given its nonzero samples (ascending)
/// and the last digitizer sample: index 0, every nonzero sample, each zero next to one, and
/// `last`, in TOF order. `None` when the samples are out of order or past `last`.
fn profile_points(indices: &[u32], intensities: &[u32], last: u32) -> Option<Vec<(u32, u32)>> {
    let mut points: Vec<(u32, u32)> = Vec::with_capacity(indices.len() * 2 + 2);
    // A zero never replaces a nonzero sample, and an index already passed is skipped.
    let mut emit = |i: u32, v: u32| match points.last_mut() {
        Some(p) if p.0 > i => {}
        Some(p) if p.0 == i => {
            if v != 0 {
                p.1 = v;
            }
        }
        _ => points.push((i, v)),
    };
    emit(0, 0);
    let mut previous = None;
    for (&i, &v) in indices.iter().zip(intensities) {
        if i > last || previous.is_some_and(|p| p >= i) {
            return None;
        }
        previous = Some(i);
        if i > 0 {
            emit(i - 1, 0);
        }
        emit(i, v);
        if i < last {
            emit(i + 1, 0);
        }
    }
    emit(last, 0);
    Some(points)
}

impl Tsf {
    fn open(path: &Path, prefer_only_ms_level: i32) -> Result<Tsf> {
        let reader = TsfReader::open(path).map_err(tdf_err)?;
        schema_version(reader.global_metadata(), "TSF")?;
        let frames: Vec<TsfFrameInfo> = reader.frames().cloned().collect();
        if let Some(f) = frames.iter().find(|f| f.msms_type != 0 && f.msms_type != 2) {
            return Err(Error::Unsupported(format!(
                "[Reader_Bruker] TSF frame {} has MsMsType {}; only 0 (MS1) and 2 (MS/MS) are supported",
                f.id, f.msms_type
            )));
        }
        let frame_pos = frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id, i as u32))
            .collect();
        let db = reader.metadata();
        let msms = frame_msms_info(db)?;
        let mut maldi = HashMap::new();
        for row in optional_table(db, "MaldiFrameInfo")? {
            if let (Some(frame), Some(chip), Some(spot)) = (
                row_i64(&row, "Frame"),
                row_i64(&row, "Chip"),
                row_str(&row, "SpotName"),
            ) {
                maldi.insert(frame as u64, (chip, spot));
            }
        }
        // The SDK refuses a TSF whose flag is missing ("Query result unexpectedly empty") or not
        // a number ("Query result has wrong type"); reading only the other kind of spectrum
        // would drop data without a word.
        let flag = |key: &str| match reader.global_metadata().integer(key) {
            Ok(v @ (0 | 1)) => Ok(v == 1),
            _ => Err(Error::Unsupported(format!(
                "[Reader_Bruker] TSF GlobalMetadata {key} is missing or not 0 or 1"
            ))),
        };
        let has_profile = flag("HasProfileSpectra")?;
        let has_line = flag("HasLineSpectra")?;
        // TsfDataImpl skips frames whose NumPeaks is 0 or NULL. NumPeaks counts the line
        // spectrum, so without line spectra a NULL says nothing and the profile is read.
        let spectra = frames
            .iter()
            .enumerate()
            .filter(|(_, f)| match f.peak_count {
                Some(n) => n > 0,
                None => !has_line,
            })
            .filter(|(_, f)| {
                prefer_only_ms_level <= 0 || i32::from(f.ms_level()) == prefer_only_ms_level
            })
            .map(|(i, _)| i as u32)
            .collect();
        let profiles_without_peaks = frames
            .iter()
            .filter(|f| has_profile && f.binary_offset.is_some())
            .filter(|f| f.peak_count == Some(0) || (f.peak_count.is_none() && has_line))
            .count();
        if !has_profile && !has_line {
            return Err(Error::Unsupported(
                "[Reader_Bruker] TSF GlobalMetadata declares neither line (HasLineSpectra) nor profile (HasProfileSpectra) spectra".into(),
            ));
        }
        // An MS/MS frame without a FrameMsMsInfo row is an MS2 spectrum without a precursor
        // (oracle: frame 12 of the pwiz urine TSF with its row deleted).
        Ok(Tsf {
            frames,
            frame_pos,
            msms,
            maldi,
            spectra,
            profiles_without_peaks,
            has_profile,
            has_line,
            mz_models: Mutex::new(HashMap::new()),
            reader,
        })
    }

    pub fn mz_model(&self, pos: u32) -> Result<MzModel> {
        let mut m = self.mz_models.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = m.get(&pos) {
            return Ok(*x);
        }
        let model = self
            .reader
            .mz_model(self.frames[pos as usize].id)
            .map_err(tdf_err)?;
        m.insert(pos, model);
        Ok(model)
    }

    /// Profile spectrum of frame `pos` as (m/z, intensity): what the SDK's `getProfileData`
    /// returns, reconstructed from msconvert output. The nonzero samples, each zero sample next
    /// to one, and the first and last samples of the digitizer range (`DigitizerNumSamples`),
    /// in TOF order. Every point of the 51 profile spectra of the pwiz urine and MALDI TSF
    /// references matches (intensity exact, m/z within 2e-15 relative). A profile with no
    /// nonzero sample fails closed: no reference shows whether the SDK then returns the two
    /// edge samples or nothing (which would make pwiz fall back to the line spectrum).
    pub fn profile_spectrum(&self, pos: u32) -> Result<(Vec<f64>, Vec<f64>)> {
        let id = self.frames[pos as usize].id;
        let s = self.reader.read_profile_spectrum(id).map_err(tdf_err)?;
        if s.indices.is_empty() {
            return Err(Error::Unsupported(format!(
                "[Reader_Bruker] TSF frame {id} has an all-zero profile spectrum; what the vendor reader reports for it is unverified"
            )));
        }
        let samples = self
            .reader
            .global_metadata()
            .digitizer_num_samples()
            .map_err(tdf_err)?;
        let last = samples.saturating_sub(1);
        let points = profile_points(&s.indices, &s.intensities, last).ok_or_else(|| {
            Error::Malformed(format!(
                "[Reader_Bruker] TSF frame {id} profile samples are out of order or past DigitizerNumSamples {samples}"
            ))
        })?;
        let model = self.mz_model(pos)?;
        let mz = points
            .iter()
            .map(|&(i, _)| model.mz(f64::from(i)).map_err(tdf_err))
            .collect::<Result<Vec<f64>>>()?;
        let intensity = points.iter().map(|&(_, v)| f64::from(v)).collect();
        Ok((mz, intensity))
    }

    /// Line (centroid) spectrum of frame `pos` as (m/z, intensity).
    pub fn line_spectrum(&self, pos: u32) -> Result<(Vec<f64>, Vec<f64>)> {
        let id = self.frames[pos as usize].id;
        let s = self.reader.read_line_spectrum(id).map_err(tdf_err)?;
        let model = self.mz_model(pos)?;
        let mz = s
            .indices
            .iter()
            .map(|&i| model.mz(i).map_err(tdf_err))
            .collect::<Result<Vec<f64>>>()?;
        Ok((mz, s.intensities.iter().map(|&i| f64::from(i)).collect()))
    }
}

impl CompassData {
    pub fn open(
        path: &Path,
        tdf: bool,
        combine: bool,
        prefer_only_ms_level: i32,
        allow_msms_without_precursor: bool,
        pass_entire_dia_pasef_frame: bool,
    ) -> Result<CompassData> {
        if tdf {
            let t = Tdf::open(
                path,
                prefer_only_ms_level,
                allow_msms_without_precursor,
                pass_entire_dia_pasef_frame,
            )?;
            let global = t.reader.global_metadata().clone();
            Ok(CompassData {
                backend: Backend::Tdf(t),
                combine,
                global,
            })
        } else {
            let t = Tsf::open(path, prefer_only_ms_level)?;
            let global = t.reader.global_metadata().clone();
            Ok(CompassData {
                backend: Backend::Tsf(t),
                combine,
                global,
            })
        }
    }

    /// `getMSSpectrumCount()`.
    pub fn spectrum_count(&self) -> usize {
        match &self.backend {
            Backend::Tdf(t) if self.combine => t.combined.len(),
            Backend::Tdf(t) => t.run_total,
            Backend::Tsf(t) => t.spectra.len(),
        }
    }

    /// The MS levels of the spectra in order, without the repeats of the scans of a frame.
    pub fn ms_levels_in_order(&self) -> Box<dyn Iterator<Item = i32> + '_> {
        match &self.backend {
            Backend::Tdf(t) => {
                let level = |frame: u32| t.frames[frame as usize].ms_level;
                if self.combine {
                    Box::new(t.combined.iter().map(move |c| level(c.frame)))
                } else {
                    Box::new(t.runs.iter().map(move |r| level(r.frame)))
                }
            }
            Backend::Tsf(t) => {
                let level = |&pos: &u32| i32::from(t.frames[pos as usize].ms_level());
                Box::new(t.spectra.iter().map(level))
            }
        }
    }

    /// MS level of spectrum `index` (`getMSSpectrum(i, InstantMetadata)->getMSMSStage()`).
    pub fn ms_level(&self, index: usize) -> Result<i32> {
        match &self.backend {
            Backend::Tdf(t) => {
                let pos = if self.combine {
                    t.combined
                        .get(index)
                        .map(|c| c.frame)
                        .ok_or_else(|| bad_index(index))?
                } else {
                    t.scan_at(index).ok_or_else(|| bad_index(index))?.0
                };
                Ok(t.frames[pos as usize].ms_level)
            }
            Backend::Tsf(t) => {
                let pos = *t.spectra.get(index).ok_or_else(|| bad_index(index))?;
                Ok(i32::from(t.frames[pos as usize].ms_level()))
            }
        }
    }

    pub fn global_text(&self, key: &str) -> String {
        self.global.text(key).unwrap_or("").to_string()
    }

    /// `(MzAcqRangeLower, MzAcqRangeUpper)`, the scan window of every spectrum.
    pub fn scan_range(&self) -> (f64, f64) {
        self.global.mz_acq_range().unwrap_or((0.0, 0.0))
    }
}

pub(crate) fn bad_index(index: usize) -> Error {
    Error::Malformed(format!(
        "[SpectrumList_Bruker::spectrum()] Bad index: {index}"
    ))
}

/// CCS from 1/K0 (`oneOverK0ToCCS`): the Mason-Schamp relation in the form whose constants
/// reproduce the SDK values in the oracle to 3e-15 relative (250 ddaPASEF precursors of
/// charge 1 and 2): N2 drift gas of mass 28.0134, 305 K, and an ion mass of
/// `z * (m/z + m_e)` with the electron mass 0.000548579909:
/// `CCS = 18509.8632163405 * z / sqrt(mu * 305) * (1/K0)`, `mu = m * 28.0134 / (m + 28.0134)`.
pub(crate) fn one_over_k0_to_ccs(one_over_k0: f64, mz: f64, charge: i32) -> f64 {
    let z = f64::from(charge);
    CCS_CONSTANT * z / reduced_mass_times_t(mz, z).sqrt() * one_over_k0
}

/// Inverse of [`one_over_k0_to_ccs`].
pub(crate) fn ccs_to_one_over_k0(ccs: f64, mz: f64, charge: i32) -> f64 {
    let z = f64::from(charge);
    ccs * reduced_mass_times_t(mz, z).sqrt() / (CCS_CONSTANT * z)
}

const CCS_CONSTANT: f64 = 18509.8632163405;

fn reduced_mass_times_t(mz: f64, z: f64) -> f64 {
    const GAS: f64 = 28.0134;
    const T: f64 = 305.0;
    const ELECTRON: f64 = 0.000548579909;
    let m = (mz + ELECTRON) * z;
    m * GAS / (m + GAS) * T
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(times: &[(Option<f64>, Option<f64>)]) -> Vec<(u64, Option<f64>, Option<f64>)> {
        times
            .iter()
            .enumerate()
            .map(|(i, &(a, r))| (i as u64 + 1, a, r))
            .collect()
    }

    fn refused(r: Result<bool>, needle: &str) {
        match r {
            Err(Error::Unsupported(m)) => assert!(m.contains(needle), "{m}"),
            other => panic!("expected refusal containing {needle:?}, got {other:?}"),
        }
    }

    #[test]
    fn nullable_numbers_default_only_for_null() {
        let row = |v: SqlValue| MetadataRow::new(vec!["X".into()], vec![v]).unwrap();
        assert_eq!(nullable_f64(&row(SqlValue::Null), "T", "X").unwrap(), 0.0);
        assert_eq!(
            nullable_f64(&row(SqlValue::Real(2.5)), "T", "X").unwrap(),
            2.5
        );
        assert_eq!(nullable_i64(&row(SqlValue::Null), "T", "X").unwrap(), 0);
        assert_eq!(
            nullable_i64(&row(SqlValue::Integer(3)), "T", "X").unwrap(),
            3
        );
        let text = row(SqlValue::Text("2.5".into()));
        assert!(nullable_f64(&text, "T", "X").is_err());
        assert!(nullable_i64(&text, "T", "X").is_err());
        assert!(nullable_f64(&row(SqlValue::Real(f64::NAN)), "T", "X").is_err());
        let error = nullable_f64(&text, "T", "Y").unwrap_err().to_string();
        assert!(error.contains("T.Y is missing or not a number"), "{error}");
    }

    #[test]
    fn scp_intensity_pin() {
        // timsTOF SCP HeLa_Con7 (zstd, schema 3.7, 179.96 ms): stored 1054 -> oracle 586.
        let acc = 179.96;
        assert!(intensity_rule(2, 3, &frames(&[(Some(acc), Some(acc)); 3])).unwrap());
        assert_eq!(normalized_intensity(1054, acc), 586.0);
        assert_eq!(normalized_intensity(28, acc), 16.0);
        // timsTOF HT (100.008 ms): 6890 -> 6889.
        assert_eq!(normalized_intensity(6890, 100.008), 6889.0);
    }

    #[test]
    fn lzf_old_schema_is_raw() {
        assert!(!intensity_rule(1, 2, &frames(&[(Some(107.256), Some(107.256))])).unwrap());
        assert!(!intensity_rule(1, 1, &frames(&[(None, None)])).unwrap());
    }

    #[test]
    fn intensity_refusals() {
        let ok = (Some(100.0), Some(100.0));
        refused(
            intensity_rule(1, 3, &frames(&[ok])),
            "TimsCompressionType 1",
        );
        refused(
            intensity_rule(2, 2, &frames(&[ok])),
            "TimsCompressionType 2",
        );
        refused(
            intensity_rule(3, 3, &frames(&[ok])),
            "TimsCompressionType 3",
        );
        refused(intensity_rule(2, 3, &[]), "without frames");
        refused(
            intensity_rule(2, 3, &frames(&[(None, None)])),
            "not a positive number",
        );
        refused(
            intensity_rule(2, 3, &frames(&[(Some(0.0), Some(0.0))])),
            "not a positive number",
        );
        refused(
            intensity_rule(2, 3, &frames(&[(Some(f64::NAN), Some(f64::NAN))])),
            "not a positive number",
        );
        refused(
            intensity_rule(2, 3, &frames(&[ok, (None, Some(50.0))])),
            "frame 2 has AccumulationTime None",
        );
    }

    #[test]
    fn ramp_time_does_not_enter_the_rule() {
        // timsTOF fleX iprm 250321_JB182_Pen12.d: AccumulationTime 201.872, RampTime 200.024 ms
        // in every frame; the oracle divides by AccumulationTime.
        let fx = (Some(201.872), Some(200.024));
        assert!(intensity_rule(2, 3, &frames(&[fx; 3])).unwrap());
        assert!(intensity_rule(2, 3, &frames(&[(Some(100.0), None)])).unwrap());
    }

    #[test]
    fn schema_versions() {
        let meta = |major: &str| {
            rawbridge_bruker::tdf::GlobalMetadata::new(vec![
                ("SchemaVersionMajor".into(), SqlValue::Text(major.into())),
                ("SchemaVersionMinor".into(), SqlValue::Text("8".into())),
            ])
            .unwrap()
        };
        assert_eq!(schema_version(&meta("3"), "TDF").unwrap(), (3, 8));
        assert!(matches!(
            schema_version(&meta("4"), "TDF"),
            Err(Error::Unsupported(_))
        ));
        let empty = rawbridge_bruker::tdf::GlobalMetadata::new(vec![]).unwrap();
        assert!(matches!(
            schema_version(&empty, "TSF"),
            Err(Error::Unsupported(_))
        ));
    }

    fn fixture(rel: &str) -> Option<std::path::PathBuf> {
        let p = std::path::PathBuf::from(std::env::var("HOME").ok()?)
            .join(".cache/msconvert-rs")
            .join(rel);
        p.exists().then_some(p).or_else(|| {
            // RAWBRIDGE_REQUIRE_FIXTURES (tests/support/require_fixtures.rs, not reachable from a
            // published crate's unit tests): a missing fixture fails instead of skipping.
            let required = std::env::var_os("RAWBRIDGE_REQUIRE_FIXTURES")
                .is_some_and(|v| !v.is_empty() && v != "0");
            assert!(
                !required,
                "RAWBRIDGE_REQUIRE_FIXTURES is set and a fixture is missing: ~/.cache/msconvert-rs/{rel}"
            );
            eprintln!("skipped: ~/.cache/msconvert-rs/{rel}");
            None
        })
    }

    /// The SDK reads Frames.NumScans scans; an LZF frame header may describe more. Hela_QC_PASEF
    /// frame 1 holds 6858 peaks over its stored scans but 283 within NumScans (the oracle's
    /// count). Per-scan and combined spectra both read through `decoded`, so both are cut.
    #[test]
    fn frames_are_cut_at_num_scans() {
        let cases = [
            (
                "fixtures/Reader_Bruker_Test.data/Hela_QC_PASEF_Slot1-first-6-frames.d",
                Some(283usize),
            ),
            (
                "pwiz/pwiz/data/vendor_readers/Bruker/Reader_Bruker_Test.data/diaPASEF.d",
                None,
            ),
        ];
        for (rel, frame1_peaks) in cases {
            let Some(path) = fixture(rel) else { continue };
            {
                let t = Tdf::open(&path, 0, true, false).unwrap();
                let d = t.decoded(0).unwrap();
                let n = t.frames[0].info.scan_count;
                assert_eq!(d.scan_offsets.len(), n + 1, "{rel}");
                assert_eq!(d.mz.len(), d.scan_offsets[n], "{rel}");
                assert_eq!(d.intensity.len(), d.mz.len(), "{rel}");
                if let Some(peaks) = frame1_peaks {
                    assert_eq!(d.mz.len(), peaks, "{rel}");
                }
            }
        }
    }

    #[test]
    fn profile_points_flank_nonzero_runs_with_zeros() {
        // Runs at 3-4 and 6 share the zero at 5; the edges 0 and 9 are always present.
        assert_eq!(
            super::profile_points(&[3, 4, 6], &[7, 8, 9], 9).unwrap(),
            vec![
                (0, 0),
                (2, 0),
                (3, 7),
                (4, 8),
                (5, 0),
                (6, 9),
                (7, 0),
                (9, 0)
            ]
        );
        // Nonzero edge samples are kept, not replaced by the edge zeros.
        assert_eq!(
            super::profile_points(&[0, 9], &[1, 2], 9).unwrap(),
            vec![(0, 1), (1, 0), (8, 0), (9, 2)]
        );
        assert_eq!(
            super::profile_points(&[1], &[5], 2).unwrap(),
            vec![(0, 0), (1, 5), (2, 0)]
        );
        assert!(super::profile_points(&[4, 3], &[1, 1], 9).is_none());
        assert!(super::profile_points(&[10], &[1], 9).is_none());
    }

    fn window(begin: u32, end: u32, mz: f64) -> Window {
        Window {
            begin,
            end,
            isolation: Isolation {
                selected_mz: mz,
                isolation_mz: mz,
                isolation_width: 2.0,
                collision_energy: 30.0,
                intensity: 0.0,
                charge: 0,
                precursor_id: None,
                precursor_scan: None,
                target_one_over_k0: None,
            },
        }
    }

    /// A crafted table (huge group count and MAX(NumScans)) does not make the reader
    /// allocate 2 * groups * (max_scans + 1) values: the work is bounded by the window rows, and
    /// rows covering too many scans are refused before anything is allocated.
    #[test]
    fn whole_frame_scans_is_bounded_by_the_window_rows() {
        let rows = vec![(7u32, window(0, 3, 500.0)), (7, window(3, 5, 510.0))];
        let active = whole_frame_scans(u32::MAX as usize, &rows, u32::MAX as usize).unwrap();
        assert_eq!(active.len(), 1);
        let scans: Vec<(u32, f64)> = active[&7].iter().map(|a| (a.scan, a.low)).collect();
        // Scan 3 is written by both rows (ScanNumEnd is written too); the second row wins.
        assert_eq!(
            scans,
            vec![(0, 499.0), (1, 499.0), (2, 499.0), (3, 509.0), (4, 509.0)]
        );

        let huge = vec![(1u32, window(0, u32::MAX - 1, 500.0))];
        assert!(matches!(
            whole_frame_scans(1, &huge, u32::MAX as usize),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            whole_frame_scans(1, &[(2, window(0, 3, 500.0))], 10),
            Err(Error::Malformed(_))
        ));
        assert!(matches!(
            whole_frame_scans(1, &[(1, window(0, 11, 500.0))], 10),
            Err(Error::Malformed(_))
        ));
    }

    /// Merging a frame's diaPASEF windows is linear: 200000 distinct windows (a crafted table)
    /// must not take quadratic time.
    #[test]
    fn merge_dia_windows_is_linear() {
        let windows: Vec<Window> = (0..200_000u32)
            .map(|i| window(i, i + 1, 400.0 + f64::from(i)))
            .collect();
        let start = std::time::Instant::now();
        let merged = merge_dia_windows(&windows);
        assert_eq!(merged.len(), 200_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));

        // Same isolation: one window over the union with the mean collision energy; a later
        // window with the same first scan replaces an earlier one.
        let mut a = window(10, 20, 600.0);
        a.isolation.collision_energy = 20.0;
        let mut b = window(30, 40, 600.0);
        b.isolation.collision_energy = 40.0;
        let c = window(10, 15, 700.0);
        let merged = merge_dia_windows(&[a, b, c]);
        assert_eq!(merged.len(), 1);
        assert_eq!((merged[0].begin, merged[0].end), (10, 15));
        assert_eq!(merged[0].isolation.isolation_mz, 700.0);
        let merged = merge_dia_windows(&[window(10, 20, 600.0), window(30, 40, 600.0)]);
        assert_eq!(merged.len(), 1);
        assert_eq!((merged[0].begin, merged[0].end), (10, 40));
    }
}
