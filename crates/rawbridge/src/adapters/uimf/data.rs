// Ported from ProteoWizard pwiz_aux/msrc/utility/vendor_api/UIMF/UIMFReader.cpp and UIMFReader.hpp
// at ed8dc8a (Apache-2.0). See NOTICE. The UIMFLibrary calls are answered from the SQLite tables;
// how the library computes m/z, zero spacing and drift time follows the format's open reference
// implementation, PNNL UIMF-Library (ECL-2.0, no code copied).

//! The UIMF file: its tables, calibration and intensity blobs.
//!
//! One `Frame_Scans` row holds one drift scan of one frame. Its `Intensities` blob is
//! LZF-compressed little-endian `i32`s in TOF bin order: a negative value skips that many empty
//! bins, any other value is the intensity of one bin.

use rawbridge_bruker::tdf::{
    Error as DbError, ErrorKind, MetadataDatabase, MetadataLimits, MetadataRow, SqlValue,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::{optional, warn};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// `Frame_Params.ParamID` values.
mod frame_param {
    pub const START_TIME: i64 = 1;
    pub const AVERAGE_TOF_LENGTH: i64 = 11;
    pub const CALIBRATION_SLOPE: i64 = 12;
    pub const CALIBRATION_INTERCEPT: i64 = 13;
    pub const PRESSURE_BACK: i64 = 41;
    pub const ION_FUNNEL_TRAP_PRESSURE: i64 = 43;
    pub const REAR_ION_FUNNEL_PRESSURE: i64 = 44;
    pub const PRESSURE_UNITS: i64 = 51;
}

/// `Global_Params.ParamID` values.
mod global_param {
    pub const DATE_STARTED: i64 = 2;
    pub const NUM_FRAMES: i64 = 3;
    pub const BIN_WIDTH: i64 = 5;
    pub const BINS: i64 = 6;
    pub const TOF_CORRECTION_TIME: i64 = 7;
    pub const TOF_INTENSITY_TYPE: i64 = 8;
}

/// Pressure, in Torr, that drift times are normalised to.
const STANDARD_PRESSURE: f64 = 4.0;

/// A pressure above this is taken to be in mTorr, as in UIMFLibrary: drift tubes run at a few Torr.
const LARGEST_TORR: f64 = 100.0;

/// pwiz `FrameType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameType {
    Ms1 = 1,
    Ms2 = 2,
    Calibration = 3,
    Prescan = 4,
}

impl FrameType {
    fn new(frame: i32, value: i64) -> Result<Self> {
        Ok(match value {
            1 => FrameType::Ms1,
            2 => FrameType::Ms2,
            3 => FrameType::Calibration,
            4 => FrameType::Prescan,
            // Older files store MS1 frames as type 0; pwiz stops at them (getMsLevel).
            _ => {
                return Err(Error::Unsupported(format!(
                    "[Reader_UIMF] frame {frame} has frame type {value}; msconvert reads types 1 (MS1), 2 (MS2), 3 (calibration) and 4 (prescan)"
                )));
            }
        })
    }

    /// pwiz `UIMFReader::getMsLevel`.
    pub fn ms_level(self) -> i32 {
        match self {
            FrameType::Ms2 => 2,
            FrameType::Ms1 | FrameType::Calibration | FrameType::Prescan => 1,
        }
    }
}

/// One frame's parameters.
#[derive(Clone, Debug)]
pub struct Frame {
    pub frame_type: FrameType,
    /// Minutes.
    pub start_time: f64,
    /// Nanoseconds between TOF pulses.
    average_tof_length: f64,
    slope: f64,
    intercept: f64,
    /// Torr; 0 when the file has none.
    pressure: f64,
}

/// One drift scan (one spectrum).
#[derive(Clone, Copy, Debug)]
pub struct ScanEntry {
    pub frame: i32,
    pub scan: i32,
    rowid: i64,
}

/// pwiz `UIMFReader`.
pub struct UimfFile {
    db: MetadataDatabase,
    frames: HashMap<i32, Frame>,
    /// By frame, then scan.
    index: Vec<ScanEntry>,
    /// (start time in minutes, TIC) of each frame with scans, by frame number.
    tic: Vec<(f64, f64)>,
    /// `YYYY-MM-DDThh:mm:ssZ`.
    pub start_time_stamp: String,
    bin_width: f64,
    tof_correction_time: f64,
    bins: i32,
}

fn malformed(what: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("[Reader_UIMF] {what}"))
}

fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("[Reader_UIMF] {what}"))
}

fn db_error(e: DbError) -> Error {
    match e.kind() {
        ErrorKind::Unsupported => unsupported(e),
        _ => malformed(e),
    }
}

/// A number stored as one, or as the text of the parameter tables.
fn number(value: Option<&SqlValue>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|x| x.is_finite())
}

/// A frame pressure; 0 when it is not set. Anything else that is no pressure is refused: the drift
/// time would silently be normalised by another one, or not at all.
fn pressure(value: Option<&SqlValue>, frame: i32, column: &str) -> Result<f64> {
    match value {
        None | Some(SqlValue::Null) => Ok(0.0),
        Some(v) => number(Some(v))
            .filter(|p| *p >= 0.0)
            .ok_or_else(|| malformed(format!("frame {frame}: {column} is not a pressure"))),
    }
}

fn integer(value: Option<&SqlValue>) -> Option<i64> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

fn key(row: &MetadataRow, table: &str, column: &str) -> Result<i32> {
    integer(row.get(column))
        .and_then(|v| i32::try_from(v).ok())
        .filter(|v| *v >= 0)
        .ok_or_else(|| malformed(format!("{table}.{column} is not a non-negative integer")))
}

/// Read a table row by row; `on_row` keeps this reader's own error type.
fn for_each_row(
    db: &MetadataDatabase,
    table: &str,
    on_row: &mut dyn FnMut(i64, MetadataRow) -> Result<()>,
) -> Result<()> {
    let mut failed = None;
    let read = db.for_each_row(table, &mut |rowid, row| {
        on_row(rowid, row).map_err(|e| {
            failed = Some(e);
            DbError::Unsupported(String::new())
        })
    });
    match failed {
        Some(e) => Err(e),
        None => read.map_err(db_error),
    }
}

/// The run's parameters, from `Global_Params` when present, else `Global_Parameters`.
struct Globals {
    date_started: String,
    /// `None` when missing.
    num_frames: Option<i64>,
    bin_width: f64,
    bins: i32,
    tof_correction_time: f64,
}

impl Globals {
    fn read(db: &MetadataDatabase) -> Result<Self> {
        let mut by_id = HashMap::new();
        let mut legacy = None;
        if db.has_table("Global_Params").map_err(db_error)? {
            for_each_row(db, "Global_Params", &mut |_, row| {
                if let (Some(id), Some(value)) =
                    (integer(row.get("ParamID")), row.get("ParamValue"))
                {
                    by_id.insert(id, value.clone());
                }
                Ok(())
            })?;
        } else {
            for_each_row(db, "Global_Parameters", &mut |_, row| {
                legacy.get_or_insert(row);
                Ok(())
            })?;
        }
        let get = |id: i64, column: &str| match &legacy {
            Some(row) => row.get(column),
            None => by_id.get(&id),
        };
        let missing = |name: &str| malformed(format!("global parameter {name} is missing"));

        let intensity_type = get(global_param::TOF_INTENSITY_TYPE, "TOFIntensityType")
            .and_then(SqlValue::as_str)
            .unwrap_or_default();
        if intensity_type != "ADC" {
            return Err(unsupported(format!(
                "TOF intensity type {intensity_type:?} is unverified; only ADC is read"
            )));
        }
        let bins = integer(get(global_param::BINS, "Bins"))
            .and_then(|b| i32::try_from(b).ok())
            .filter(|b| (1..i32::MAX).contains(b))
            .ok_or_else(|| missing("Bins"))?;
        Ok(Globals {
            date_started: get(global_param::DATE_STARTED, "DateStarted")
                .and_then(SqlValue::as_str)
                .unwrap_or_default()
                .to_string(),
            num_frames: integer(get(global_param::NUM_FRAMES, "NumFrames")),
            bin_width: number(get(global_param::BIN_WIDTH, "BinWidth"))
                .filter(|w| *w > 0.0)
                .ok_or_else(|| missing("BinWidth"))?,
            bins,
            tof_correction_time: number(get(
                global_param::TOF_CORRECTION_TIME,
                "TOFCorrectionTime",
            ))
            .ok_or_else(|| missing("TOFCorrectionTime"))?,
        })
    }
}

/// `Frame_Params`: values by (frame, parameter), only the parameters read here.
fn frame_params(db: &MetadataDatabase) -> Result<Option<HashMap<(i32, i64), SqlValue>>> {
    use frame_param::*;
    if !db.has_table("Frame_Params").map_err(db_error)? {
        return Ok(None);
    }
    const READ: [i64; 8] = [
        START_TIME,
        AVERAGE_TOF_LENGTH,
        CALIBRATION_SLOPE,
        CALIBRATION_INTERCEPT,
        PRESSURE_BACK,
        ION_FUNNEL_TRAP_PRESSURE,
        REAR_ION_FUNNEL_PRESSURE,
        PRESSURE_UNITS,
    ];
    let mut params = HashMap::new();
    for_each_row(db, "Frame_Params", &mut |_, row| {
        if let (Some(id), Some(value)) = (integer(row.get("ParamID")), row.get("ParamValue"))
            && READ.contains(&id)
        {
            let frame = key(&row, "Frame_Params", "FrameNum")?;
            let previous = params.insert((frame, id), value.clone());
            if previous.is_some_and(|p| Some(&p) != row.get("ParamValue")) {
                return Err(malformed(format!("frame {frame} has parameter {id} twice")));
            }
        }
        Ok(())
    })?;
    Ok(Some(params))
}

/// Every frame of `Frame_Parameters`, with the values of `Frame_Params` when the file has that
/// table. pwiz lists the spectra by joining `Frame_Parameters`, so a file without it cannot be read.
///
/// A frame whose parameters cannot be read is an error only if it has scans, so that is left to
/// the caller.
fn frames(db: &MetadataDatabase) -> Result<HashMap<i32, Result<Frame>>> {
    use frame_param::*;
    if !db.has_table("Frame_Parameters").map_err(db_error)? {
        return Err(unsupported(
            "no Frame_Parameters table; msconvert cannot read a file with only Frame_Params",
        ));
    }
    let params = frame_params(db)?;
    let mut frames = HashMap::new();
    // Whether a pressure of the older table looks like mTorr, and whether a frame's drift time
    // uses one of the columns that UIMFLibrary then converts.
    let (mut legacy_mtorr, mut legacy_rear) = (false, false);
    for_each_row(db, "Frame_Parameters", &mut |_, row| {
        let frame = key(&row, "Frame_Parameters", "FrameNum")?;
        let stored = |id: i64, column: &str| match &params {
            Some(p) => p.get(&(frame, id)),
            None => row.get(column),
        };
        let mut parse = || -> Result<Frame> {
            let need = |id: i64, column: &str| {
                number(stored(id, column))
                    .ok_or_else(|| malformed(format!("frame {frame} has no {column}")))
            };
            // An older table always has PressureBack; msconvert fails when it is NULL.
            if params.is_none() && matches!(row.get("PressureBack"), None | Some(SqlValue::Null)) {
                return Err(malformed(format!("frame {frame} has no PressureBack")));
            }
            // The first pressure that is set; without one, drift times are not normalised. The ones
            // after it are not used, whatever they hold.
            let mut pressure = 0.0;
            for (id, column) in [
                (PRESSURE_BACK, "PressureBack"),
                (REAR_ION_FUNNEL_PRESSURE, "RearIonFunnelPressure"),
                (ION_FUNNEL_TRAP_PRESSURE, "IonFunnelTrapPressure"),
            ] {
                pressure = self::pressure(stored(id, column), frame, column)?;
                if pressure != 0.0 {
                    break;
                }
            }
            if pressure != 0.0
                && stored(PRESSURE_UNITS, "PressureUnits")
                    .is_some_and(|u| number(Some(u)) != Some(0.0))
            {
                return Err(unsupported(format!(
                    "frame {frame}: pressures in units other than Torr are unverified"
                )));
            }
            if params.is_some() {
                // UIMFLibrary holds the pressures of Frame_Params as 32-bit floats.
                pressure = f64::from(pressure as f32);
            } else {
                legacy_mtorr |= [
                    "PressureBack",
                    "RearIonFunnelPressure",
                    "IonFunnelTrapPressure",
                    "HighPressureFunnelPressure",
                ]
                .iter()
                .any(|c| number(row.get(c)).is_some_and(|p| p > LARGEST_TORR));
                legacy_rear |= pressure != 0.0 && number(row.get("PressureBack")) == Some(0.0);
            }
            let frame_type = integer(row.get("FrameType"))
                .ok_or_else(|| malformed(format!("frame {frame} has no FrameType")))?;
            Ok(Frame {
                frame_type: FrameType::new(frame, frame_type)?,
                start_time: need(START_TIME, "StartTime")?,
                average_tof_length: need(AVERAGE_TOF_LENGTH, "AverageTOFLength")?,
                slope: need(CALIBRATION_SLOPE, "CalibrationSlope")?,
                intercept: need(CALIBRATION_INTERCEPT, "CalibrationIntercept")?,
                pressure,
            })
        };
        let previous = frames.insert(frame, parse());
        if previous.is_some() {
            return Err(malformed(format!(
                "frame {frame} has two sets of parameters"
            )));
        }
        Ok(())
    })?;
    // From an average above 100 on, UIMFLibrary divides every pressure but PressureBack by 1000,
    // in all frames but the first.
    if legacy_mtorr && legacy_rear {
        return Err(unsupported(
            "the funnel pressures look like mTorr; msconvert's drift times for such files are inconsistent between frames",
        ));
    }
    Ok(frames)
}

impl UimfFile {
    pub fn open(path: &Path) -> Result<Self> {
        let db = MetadataDatabase::with_limits(
            path,
            MetadataLimits {
                // Rows are read one at a time and are bounded by the file; a run holds up to
                // some hundred scans in each of thousands of frames.
                max_rows: 100_000_000,
                query_timeout: Duration::from_secs(3600),
                ..Default::default()
            },
        )
        .map_err(db_error)?;
        let globals = Globals::read(&db)?;
        let stored_frames = frames(&db)?;

        let mut index = Vec::new();
        let mut sums: HashMap<i32, f64> = HashMap::new();
        let mut no_tic = None;
        for_each_row(&db, "Frame_Scans", &mut |rowid, row| {
            let frame = key(&row, "Frame_Scans", "FrameNum")?;
            let scan = key(&row, "Frame_Scans", "ScanNum")?;
            // only the TIC chromatogram uses it
            let tic = number(row.get("TIC")).unwrap_or_else(|| {
                no_tic.get_or_insert((frame, scan));
                0.0
            });
            *sums.entry(frame).or_default() += tic;
            index.push(ScanEntry { frame, scan, rowid });
            Ok(())
        })?;
        index.sort_unstable_by_key(|e| (e.frame, e.scan));
        if let Some(w) = index
            .windows(2)
            .find(|w| (w[0].frame, w[0].scan) == (w[1].frame, w[1].scan))
        {
            return Err(malformed(format!(
                "frame {} scan {} is stored twice",
                w[0].frame, w[0].scan
            )));
        }
        if let Some((frame, scan)) = no_tic {
            warn(&format!(
                "[Reader_UIMF] TIC chromatogram without the scans that have no stored TIC (first: frame {frame} scan {scan})"
            ));
        }
        let mut frames = HashMap::new();
        let mut skipped = Vec::new();
        for (n, frame) in stored_frames {
            match frame {
                Ok(f) => {
                    frames.insert(n, f);
                }
                Err(e) if sums.contains_key(&n) => return Err(e),
                Err(e) => skipped.push((n, e)),
            }
        }
        skipped.sort_unstable_by_key(|s| s.0);
        if let Some((_, e)) = skipped.first() {
            warn(&format!(
                "{} frames without scans left out, their parameters cannot be read (first: {e})",
                skipped.len()
            ));
        }
        // pwiz asks for the parameters of frames 1..=NumFrames. The spectra are those stored.
        let last = globals.num_frames.unwrap_or(0);
        let named = frames
            .keys()
            .filter(|f| **f >= 1 && i64::from(**f) <= last)
            .count() as i64;
        if last < 1 || named != last {
            warn(&format!(
                "[Reader_UIMF] the run names {last} frames, but {} are stored; the stored ones are read",
                frames.len()
            ));
        }

        let mut tic: Vec<(i32, f64)> = sums.into_iter().collect();
        tic.sort_unstable_by_key(|t| t.0);
        let tic = tic
            .into_iter()
            .map(|(frame, tic)| match frames.get(&frame) {
                Some(f) => Ok((f.start_time, tic)),
                None => Err(malformed(format!(
                    "frame {frame} has scans but no parameters"
                ))),
            })
            .collect::<Result<_>>()?;
        Ok(UimfFile {
            db,
            frames,
            index,
            tic,
            start_time_stamp: optional(
                "[Reader_UIMF] start time",
                xml_datetime(&globals.date_started).ok_or_else(|| {
                    format!(
                        "DateStarted {:?} is not M/d/yyyy h:mm:ss AM/PM or yyyy-M-d h:mm:ss AM/PM",
                        globals.date_started
                    )
                }),
            )
            .unwrap_or_default(),
            bin_width: globals.bin_width,
            tof_correction_time: globals.tof_correction_time,
            bins: globals.bins,
        })
    }

    /// pwiz `getIndex`.
    pub fn index(&self) -> &[ScanEntry] {
        &self.index
    }

    /// The frame of an index entry, which `open` checked to exist.
    pub fn frame(&self, frame: i32) -> Result<&Frame> {
        self.frames
            .get(&frame)
            .ok_or_else(|| malformed(format!("frame {frame} has no parameters")))
    }

    /// pwiz `getFrameTypes`.
    pub fn has_frame_type(&self, frame_type: FrameType) -> bool {
        self.index
            .iter()
            .any(|e| self.frames.get(&e.frame).map(|f| f.frame_type) == Some(frame_type))
    }

    /// pwiz `getTic`: (minutes, summed TIC) per frame.
    pub fn tic(&self) -> &[(f64, f64)] {
        &self.tic
    }

    /// The m/z of a TOF bin. The residual coefficients a2..f2 are not applied, as in msconvert.
    fn mz(&self, frame: &Frame, bin: i32) -> f64 {
        let t = f64::from(bin) * self.bin_width / 1000.0;
        let root = frame.slope * (t - self.tof_correction_time / 1000.0 - frame.intercept);
        root * root
    }

    /// pwiz `getScanRange`: the m/z of the first and last bin of frame 1, or of the first frame
    /// stored.
    pub fn scan_range(&self) -> Result<(f64, f64)> {
        let first = if self.frames.contains_key(&1) {
            1
        } else {
            self.frames.keys().copied().min().unwrap_or(1)
        };
        let frame = self.frame(first)?;
        Ok((self.mz(frame, 1), self.mz(frame, self.bins)))
    }

    /// pwiz `getDriftTime`: milliseconds at 4 Torr. A frame's pressure is taken as Torr, although
    /// some files hold `PressureBack` in mTorr; msconvert does the same.
    pub fn drift_time(&self, frame: &Frame, scan: i32) -> f64 {
        let drift_time = frame.average_tof_length * f64::from(scan) / 1e6;
        if frame.pressure == 0.0 {
            return drift_time;
        }
        drift_time * (STANDARD_PRESSURE / frame.pressure)
    }

    /// Why this file's drift times are not physical, when they are not.
    pub fn drift_time_warning(&self) -> Option<String> {
        pressure_warning(self.frames.values().map(|f| f.pressure))
    }

    /// The (m/z, intensity) points of one scan's bins with a positive intensity.
    fn peaks(&self, entry: &ScanEntry) -> Result<Vec<(f64, f64)>> {
        let at =
            |what: &str| malformed(format!("frame {} scan {}: {what}", entry.frame, entry.scan));
        let frame = self.frame(entry.frame)?;
        let row = self
            .db
            .row("Frame_Scans", entry.rowid)
            .map_err(db_error)?
            .ok_or_else(|| at("the scan is missing"))?;
        let blob = match row.get("Intensities") {
            Some(SqlValue::Blob(b)) if !b.is_empty() => b,
            Some(SqlValue::Blob(_)) => return Ok(Vec::new()),
            _ => return Err(at("Intensities is not a blob")),
        };
        // At most a skip and an intensity per bin, and LZF's longest copy is 264 bytes from 3.
        let limit = (self.bins as usize + 1)
            .saturating_mul(8)
            .min(blob.len().saturating_mul(88));
        let bytes = lzf::decompress(blob, limit)
            .map_err(|e| at(&format!("the intensities do not decompress: {e}")))?;
        let (values, rest) = bytes.as_chunks::<4>();
        if !rest.is_empty() {
            return Err(at("the intensities are not whole 32-bit integers"));
        }
        let mut peaks = Vec::new();
        let mut bin = 0i64;
        for value in values {
            let value = i32::from_le_bytes(*value);
            if value < 0 {
                bin += -i64::from(value);
                continue;
            }
            // One bin past the end occurs in old files.
            let b = i32::try_from(bin)
                .ok()
                .filter(|b| *b <= self.bins)
                .ok_or_else(|| at("a TOF bin is out of range"))?;
            if value > 0 {
                peaks.push((self.mz(frame, b), f64::from(value)));
            }
            bin += 1;
        }
        Ok(peaks)
    }

    /// pwiz `getScan` with `ignoreZeroIntensityPoints` off: the m/z and intensity arrays, with
    /// zero intensity points around each run of adjacent peaks.
    pub fn scan(&self, entry: &ScanEntry) -> Result<(Vec<f64>, Vec<f64>)> {
        let peaks = self.peaks(entry)?;
        let frame = self.frame(entry.frame)?;
        // UIMFLibrary's GetDeltaMz(frame, startBin) is the m/z width of a bin. pwiz passes it the
        // m/z, truncated, in place of the bin, so the zero points lie much closer than one bin.
        let delta = |mz: f64| {
            let bin = mz as i32;
            self.mz(frame, bin.saturating_add(1)) - self.mz(frame, bin)
        };
        let (mut mz, mut intensity) = (Vec::new(), Vec::new());
        let mut push = |x: f64, y: f64| {
            mz.push(x);
            intensity.push(y);
        };
        let mut last: Option<f64> = None;
        for &(x, y) in &peaks {
            let d = delta(x);
            match last {
                None => push(x - d, 0.0),
                Some(previous) if (x - previous).abs() - d > 1e-2 => {
                    push(previous + d, 0.0);
                    push(x - d, 0.0);
                }
                Some(_) => {}
            }
            push(x, y);
            last = Some(x);
        }
        if let Some(x) = last {
            push(x + delta(x), 0.0);
        }
        Ok((mz, intensity))
    }
}

/// The warning for drift times that msconvert's rule gets wrong, when a pressure looks like mTorr.
fn pressure_warning(pressures: impl Iterator<Item = f64>) -> Option<String> {
    let largest = pressures.fold(0.0, f64::max);
    (largest > LARGEST_TORR).then(|| {
        format!(
            "[Reader_UIMF] warning: the frame pressure ({largest:.1}) looks like mTorr but is used as Torr; the drift times match msconvert and are not physical drift times"
        )
    })
}

/// `M/d/yyyy h:mm:ss tt` or `yyyy-M-d h:mm:ss tt` as an XML date and time. The time zone is
/// unknown; pwiz writes the time as it is, with a `Z`.
fn xml_datetime(text: &str) -> Option<String> {
    let mut words = text.split(' ');
    let (date, time, half) = (words.next()?, words.next()?, words.next()?);
    if words.next().is_some() {
        return None;
    }
    let numbers = |text: &str, separator: char| -> Option<[u32; 3]> {
        let parts: Vec<u32> = text
            .split(separator)
            .map(|p| {
                let digits = !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit());
                digits.then(|| p.parse().ok()).flatten()
            })
            .collect::<Option<_>>()?;
        parts.try_into().ok()
    };
    let (year, month, day) = if date.contains('/') {
        let [m, d, y] = numbers(date, '/')?;
        (y, m, d)
    } else {
        let [y, m, d] = numbers(date, '-')?;
        (y, m, d)
    };
    let [hour, minute, second] = numbers(time, ':')?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1400..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days).contains(&day)
        || !(1..=12).contains(&hour)
        || minute > 59
        || second > 59
    {
        return None;
    }
    let hour = hour % 12
        + match half {
            h if h.eq_ignore_ascii_case("AM") => 0,
            h if h.eq_ignore_ascii_case("PM") => 12,
            _ => return None,
        };
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_times() {
        for (text, want) in [
            ("8/27/2012 2:13:08 PM", Some("2012-08-27T14:13:08Z")),
            ("12/12/2011 12:50:22 AM", Some("2011-12-12T00:50:22Z")),
            ("2016-7-27 12:58:39 PM", Some("2016-07-27T12:58:39Z")),
            ("2/29/2012 1:00:00 AM", Some("2012-02-29T01:00:00Z")),
            ("2/29/2011 1:00:00 AM", None),
            ("27/8/2012 2:13:08 PM", None),
            ("8/27/2012 14:13:08", None),
            ("8/27/2012 0:13:08 AM", None),
            ("", None),
        ] {
            assert_eq!(xml_datetime(text).as_deref(), want, "{text:?}");
        }
    }

    #[test]
    fn a_pressure_above_100_is_mtorr() {
        for torr in [&[][..], &[0.0], &[4.1, 3.99], &[100.0]] {
            assert_eq!(pressure_warning(torr.iter().copied()), None, "{torr:?}");
        }
        let warning = pressure_warning([4.0, 378.6, 377.0].into_iter()).unwrap();
        assert!(warning.contains("(378.6) looks like mTorr"), "{warning}");
    }

    #[test]
    fn frame_types() {
        assert_eq!(FrameType::new(1, 3).unwrap().ms_level(), 1);
        assert_eq!(FrameType::new(1, 2).unwrap().ms_level(), 2);
        for value in [-1, 0, 5] {
            assert!(matches!(
                FrameType::new(1, value),
                Err(Error::Unsupported(_))
            ));
        }
    }
}
