// Reimplemented from black-box study of LabSolutions .lcd data files compared with the oracle's
// output (pwiz msconvert 3.0.26121, ed8dc8a, vendor reader). No vendor code, SDK or DLL was used,
// opened or analysed, and no code was taken from other readers. Every rule below is recorded with
// the fixture it was observed on in docs/differences.md; anything not observed
// there fails closed with Error::Unsupported.

//! Replacement for pwiz's vendor API layer (`ShimadzuReader`) for one .lcd variant: LCMS-9030
//! Q-TOF data in the `QTFL RawData` storage: MS1, and data-dependent MS2 (DDA), either
//! polarity.
//!
//! Fixtures: `10nmol_Negative_MS_ID_ON_055.lcd` (pwiz `Reader_Shimadzu_Test.data`, single
//! event, MS1, negative), called "the fixture" below, and MetaboLights MTBLS13204
//! `QC_2_1_DDA_pos_P2_pos_047.lcd` / `QC_2_1_DDA_P2_neg_095.lcd` (11 events: MS1 plus 10
//! dependent MS2 events), called "the DDA runs".

use crate::container::Container;
use crate::smooth::{SETTINGS_STREAM, Smoothing};
use crate::{Error, Result};
use rawbridge_core::{AcquisitionType, RunInfo};
use std::path::Path;
use std::sync::Mutex;

/// Prefix of every reader error.
const WHO: &str = "[Reader_Shimadzu]";

pub(crate) fn unsupported(msg: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("{WHO} {msg}"))
}

pub(crate) fn malformed(msg: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("{WHO} {msg}"))
}

/// Post-acquisition mass corrections.
const MASS_CORRECTIONS: &str = "/Mass Data Load Format/Mass Correction Cache";
/// The settings the coefficients are calculated from.
const CORRECTION_SETTINGS: &str = "/Mass Data Processing/Mass Correction Parameter";
/// Status of the run; it names the calibration table.
const STATUS: &str = "/QTFL RawData/Status";
/// Size of a `Profile Index` / `Centroid Index` record.
const INDEX_RECORD_SIZE: usize = 24;
/// Size of a `Retention Time` record: rt (ms), scan number, scan number.
const RT_RECORD_SIZE: usize = 12;
/// Size of the header in front of every scan in `Profile Data` / `Centroid Data`.
const SCAN_HEADER_SIZE: usize = 64;
/// Bytes between a profile scan header and its first run-length token: 16, then 2 bytes per
/// 512-bin block padded to a multiple of 16 (content not interpreted). Observed: 1360 for the
/// fixture's 666 blocks, 848 and 880 for the DDA runs' 414, 430 and 431 blocks.
fn profile_prefix_size(blocks: usize) -> usize {
    16 + (2 * blocks).div_ceil(16) * 16
}
/// Width of a profile run-length token and of a profile intensity (bytes).
const PROFILE_TOKEN_WIDTH: u32 = 3;
/// Widths of a centroid intensity (bytes): the fixture has 4, the DDA runs choose 1, 2 or 4
/// per scan.
const CENTROID_INTENSITY_WIDTHS: [u32; 3] = [1, 2, 4];
/// Profile bins come in blocks of this many bins (header fields at 0x30 and 0x34).
const PROFILE_BLOCK_BINS: u64 = 512;
/// Raw time units per profile bin: bin `b` is at time `b << 32` (in 1e-12 units).
const BIN_TIME: f64 = 4_294_967_296.0;
/// Scale of raw times and calibrant times: 1e12 raw units per calibration time unit.
const TIME_SCALE: f64 = 1e12;
/// Scale of m/z values in the parameter streams.
const MZ_SCALE: f64 = 1e9;
/// Numerator of the intensity scale `raw * 100 / divisor` (also the first u64 of
/// `Centroid SumTIC`, which is checked to equal it).
const INTENSITY_NUMERATOR: u64 = 100;
/// Above this divisor every u32 raw intensity rounds to 0; below it the scaling cannot overflow.
const MAX_INTENSITY_DIVISOR: u64 = 2 * INTENSITY_NUMERATOR * u32::MAX as u64;
/// Scan polarity (pwiz `Shimadzu::Polarity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// Positive ions.
    Positive,
    /// Negative ions.
    Negative,
}

/// sqrt(m/z) = intercept + slope * t, t = raw time / 1e12: the inverse of the least-squares line of
/// t on sqrt(m/z) through the calibrant points of one `TOF Calibration Table` entry of the scan's polarity: the first,
/// or the third when the instrument serial is `NotDecided` (the pwiz fixture; its first and
/// second entries miss the oracle). With a mass correction (c0, c1) the raw time is replaced
/// by c0 + c1 * raw time first. Every m/z is reproduced after rounding to 4 decimals.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Calibration {
    /// Line intercept.
    pub intercept: f64,
    /// Line slope.
    pub slope: f64,
    /// Post-acquisition mass correction (c0, c1) on raw times, from
    /// `Mass Data Load Format/Mass Correction Cache`.
    pub correction: Option<Correction>,
}

impl Calibration {
    /// Least-squares fit of time on sqrt(m/z), inverted. `points` are (m/z * 1e9, time * 1e12). A fit
    /// of sqrt(m/z) on time differs by a few 1e-10 in m/z, which rounds some values the other way.
    pub fn fit(points: &[(u64, u64)]) -> Result<Self> {
        if points.len() < 2 {
            return Err(unsupported(format!(
                "TOF calibration table has {} point(s); at least 2 needed",
                points.len()
            )));
        }
        let n = points.len() as f64;
        let roots = points.iter().map(|&(mz, _)| (mz as f64 / MZ_SCALE).sqrt());
        let times = points.iter().map(|&(_, t)| t as f64 / TIME_SCALE);
        let mean_root = roots.clone().sum::<f64>() / n;
        let mean_time = times.clone().sum::<f64>() / n;
        let (mut srr, mut srt) = (0.0, 0.0);
        for (r, t) in roots.zip(times) {
            srr += (r - mean_root) * (r - mean_root);
            srt += (r - mean_root) * (t - mean_time);
        }
        let time_slope = srt / srr;
        if !time_slope.is_finite() || time_slope == 0.0 {
            return Err(malformed("TOF calibration table points are degenerate"));
        }
        let slope = 1.0 / time_slope;
        let intercept = -(mean_time - time_slope * mean_root) / time_slope;
        Ok(Calibration {
            intercept,
            slope,
            correction: None,
        })
    }

    /// Unrounded m/z at calibration time `t`.
    pub fn mz_at(&self, t: f64) -> f64 {
        let r = self.intercept + self.slope * t;
        r * r
    }

    /// m/z of a profile bin, rounded as the vendor reports it.
    pub fn bin_mz(&self, bin: u64) -> f64 {
        Self::rounded(self.bin_mz_exact(bin))
    }

    fn bin_mz_exact(&self, bin: u64) -> f64 {
        self.reported_mz(bin as f64 * BIN_TIME)
    }

    /// m/z of a raw time as the vendor reports it, before rounding to 4 decimals.
    fn reported_mz(&self, raw: f64) -> f64 {
        let t = match self.correction {
            None => raw / TIME_SCALE,
            Some(c) => corrected(c, raw),
        };
        self.mz_at(t)
    }

    /// A [`Self::reported_mz`] rounded to 4 decimals as the vendor does: to the stored unit, 1e-9,
    /// first. 439.281_149_999_92 is reported as 439.2812 (MTBLS5861).
    fn rounded(mz: f64) -> f64 {
        ((mz * MZ_SCALE).round() / 1e5).round() * 1e-4
    }

    /// m/z of a raw centroid time, rounded as the vendor reports it.
    pub fn time_mz(&self, raw_time: u64) -> f64 {
        Self::rounded(self.reported_mz(raw_time as f64))
    }
}

/// A post-acquisition mass correction (c0, c1): raw time t becomes c0 + c1 * t.
type Correction = (f64, f64);

/// Corrections of the positive and negative polarity.
type Corrections = (Option<Correction>, Option<Correction>);

/// Calibration time of a raw time under a mass correction (c0, c1).
fn corrected((c0, c1): Correction, raw: f64) -> f64 {
    (c0 + c1 * raw) / TIME_SCALE
}

/// Rounding to 4 decimals, bit-identical to the oracle's values (`round(x * 1e4) * 1e-4`).
pub fn round4(x: f64) -> f64 {
    (x * 1e4).round() * 1e-4
}

/// Header in front of each scan in `Profile Data` / `Centroid Data` (64 bytes, little endian).
#[derive(Clone, Copy, Debug)]
struct ScanHeader {
    /// 0x00: 1-based cycle number (one survey scan and its dependent scans share it; equal to
    /// the scan number in single-event files).
    cycle_number: u32,
    /// 0x08: base peak time (centroid: raw time; profile: bin).
    base_peak_x: u64,
    /// 0x10: base peak raw intensity.
    base_peak_y: u32,
    /// 0x14: 0-based scan index.
    scan_index: u32,
    /// 0x18: bytes after the header.
    payload_size: u32,
    /// 0x1C..0x24: four u16 codes: event number, MS level, an unknown code (2 on the fixture,
    /// 0 on the DDA runs) and the profile flag (1 profile, 0 centroid).
    codes: [u16; 4],
    /// 0x24: value width in bytes (one byte).
    value_width: u32,
    /// 0x25: a flag byte, 0 or 1. MTBLS14820 has 1 on 57 scans (profile and centroid record
    /// alike, MS1 and MS2) whose data decode and match pwiz like the others; meaning unknown.
    /// 0x26..0x28 are zero.
    flag: u8,
    /// 0x26..0x28 (zero in every file seen).
    reserved: u16,
    /// 0x28 / 0x2C: profile bins of the acquisition window.
    window_bins: (u32, u32),
    /// 0x30 / 0x34: profile stream start and end, in blocks of 512 bins.
    block_range: (u32, u32),
}

pub(crate) fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub(crate) fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().expect("4 bytes"))
}
pub(crate) fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().expect("8 bytes"))
}
fn u24_at(b: &[u8], o: usize) -> u32 {
    u32::from(b[o]) | u32::from(b[o + 1]) << 8 | u32::from(b[o + 2]) << 16
}

impl ScanHeader {
    fn parse(b: &[u8]) -> Self {
        ScanHeader {
            cycle_number: u32_at(b, 0x00),
            base_peak_x: u64_at(b, 0x08),
            base_peak_y: u32_at(b, 0x10),
            scan_index: u32_at(b, 0x14),
            payload_size: u32_at(b, 0x18),
            codes: [
                u16_at(b, 0x1C),
                u16_at(b, 0x1E),
                u16_at(b, 0x20),
                u16_at(b, 0x22),
            ],
            value_width: u32::from(b[0x24]),
            flag: b[0x25],
            reserved: u16_at(b, 0x26),
            window_bins: (u32_at(b, 0x28), u32_at(b, 0x2C)),
            block_range: (u32_at(b, 0x30), u32_at(b, 0x34)),
        }
    }
}

/// A minimal protocol-buffers wire-format field (the parameter streams use it).
#[derive(Clone, Debug)]
enum PbValue<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
}

fn pb_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut r = 0u64;
    for shift in (0..64).step_by(7) {
        let c = *b.get(*i)?;
        *i += 1;
        r |= u64::from(c & 0x7F) << shift;
        if c & 0x80 == 0 {
            return Some(r);
        }
    }
    None
}

/// Top-level fields of a wire-format message, or `None` if it is not one (only wire types 0,
/// 1 and 2 occur in the streams read here).
fn pb_fields(b: &[u8]) -> Option<Vec<(u64, PbValue<'_>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let key = pb_varint(b, &mut i)?;
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => out.push((field, PbValue::Varint(pb_varint(b, &mut i)?))),
            1 => {
                let v = u64::from_le_bytes(b.get(i..i.checked_add(8)?)?.try_into().ok()?);
                out.push((field, PbValue::Fixed64(v)));
                i += 8;
            }
            2 => {
                let len = usize::try_from(pb_varint(b, &mut i)?).ok()?;
                let end = i.checked_add(len)?;
                out.push((field, PbValue::Bytes(b.get(i..end)?)));
                i = end;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn pb_messages<'a>(fields: &[(u64, PbValue<'a>)], field: u64) -> Vec<&'a [u8]> {
    fields
        .iter()
        .filter_map(|(f, v)| match v {
            PbValue::Bytes(b) if *f == field => Some(*b),
            _ => None,
        })
        .collect()
}

fn pb_varints(fields: &[(u64, PbValue<'_>)], field: u64) -> Vec<u64> {
    fields
        .iter()
        .filter_map(|(f, v)| match v {
            PbValue::Varint(x) if *f == field => Some(*x),
            _ => None,
        })
        .collect()
}

/// The value of an optional varint field: `Ok(None)` when absent, `Err(())` when it is repeated
/// or has another wire type (which must not read as absent).
fn pb_optional_varint(
    fields: &[(u64, PbValue<'_>)],
    field: u64,
) -> std::result::Result<Option<u64>, ()> {
    let mut found = fields.iter().filter(|(f, _)| *f == field);
    match (found.next(), found.next()) {
        (None, _) => Ok(None),
        (Some((_, PbValue::Varint(v))), None) => Ok(Some(*v)),
        _ => Err(()),
    }
}

/// A scan event of `QTFL RawData/Mass Parameters`.
#[derive(Clone, Copy, Debug)]
struct ScanEvent {
    /// Event number used by the index and scan headers (top-level field 80 maps event ids,
    /// field 10, to it; a single-event file has no map and the event is number 1).
    number: u32,
    /// Field 30: MS level (1 survey, 2 dependent MS/MS).
    ms_level: i32,
    /// Field 20: 1 positive, absent negative.
    polarity: Polarity,
    /// Field 140: intensity divisor (raw * 100 / divisor).
    intensity_divisor: u64,
    /// Fields 80 and 90: acquisition window, m/z * 1e9.
    window: (u64, u64),
}

fn parse_mass_parameters(b: &[u8]) -> Result<Vec<ScanEvent>> {
    const MAGIC: &[u8] = b"CQTFLParameters\0";
    if b.len() < 64 || !b.starts_with(MAGIC) {
        return Err(unsupported(
            "QTFL RawData/Mass Parameters does not start with the 64-byte CQTFLParameters header",
        ));
    }
    let bad = || malformed("QTFL RawData/Mass Parameters is not a parameter record");
    let top = pb_fields(&b[64..]).ok_or_else(bad)?;
    let groups = pb_messages(&top, 120);
    let records: Vec<&[u8]> = groups
        .iter()
        .map(|g| pb_fields(g).map(|f| pb_messages(&f, 10)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(bad)?
        .into_iter()
        .flatten()
        .collect();
    if records.is_empty() {
        return Err(unsupported("no scan event in QTFL RawData/Mass Parameters"));
    }
    // event id -> event number
    let mut numbers = Vec::new();
    for map in pb_messages(&top, 80) {
        for entry in pb_messages(&pb_fields(map).ok_or_else(bad)?, 10) {
            let e = pb_fields(entry).ok_or_else(bad)?;
            match (pb_varints(&e, 10).as_slice(), pb_varints(&e, 20).as_slice()) {
                ([id], [no]) => numbers.push((*id, u32::try_from(*no).map_err(|_| bad())?)),
                _ => return Err(bad()),
            }
        }
    }
    let mut events = Vec::with_capacity(records.len());
    for rec in records {
        let ev = pb_fields(rec).ok_or_else(bad)?;
        let one = |field: u64, what: &str| -> Result<u64> {
            match pb_varints(&ev, field).as_slice() {
                [v] => Ok(*v),
                _ => Err(unsupported(format!(
                    "scan event has no single {what} (field {field}) in QTFL RawData/Mass Parameters"
                ))),
            }
        };
        let number = if numbers.is_empty() && groups.len() == 1 && events.is_empty() {
            1
        } else {
            let id = one(10, "event id")?;
            let found: Vec<u32> = numbers
                .iter()
                .filter(|(i, _)| *i == id)
                .map(|(_, n)| *n)
                .collect();
            match found.as_slice() {
                [n] => *n,
                _ => {
                    return Err(unsupported(format!(
                        "scan event id {id} has no single event number in QTFL RawData/Mass Parameters"
                    )));
                }
            }
        };
        let ms_level = match one(30, "MS level")? {
            1 => 1,
            2 => 2,
            l => {
                return Err(unsupported(format!(
                    "scan event {number} has MS level {l}; only 1 and 2 were verified"
                )));
            }
        };
        let polarity = match pb_optional_varint(&ev, 20) {
            Ok(None) => Polarity::Negative,
            Ok(Some(1)) => Polarity::Positive,
            v => {
                return Err(unsupported(format!(
                    "scan event {number} has polarity field {v:?}; only absent (negative) and 1 (positive) were verified"
                )));
            }
        };
        let intensity_divisor = one(140, "intensity divisor")?;
        if !(1..=MAX_INTENSITY_DIVISOR).contains(&intensity_divisor) {
            return Err(malformed(format!(
                "scan event intensity divisor is {intensity_divisor}"
            )));
        }
        let window = (one(80, "window start")?, one(90, "window end")?);
        events.push(ScanEvent {
            number,
            ms_level,
            polarity,
            intensity_divisor,
            window,
        });
    }
    events.sort_by_key(|e| e.number);
    if events.windows(2).any(|w| w[0].number == w[1].number) {
        return Err(malformed("two scan events share an event number"));
    }
    Ok(events)
}

/// Which of the three calibration tables of a polarity to use: the u16 at offset 22 of
/// `QTFL RawData/Status`. 2 in the pwiz fixture and MSV000084197, 0 in the other files; edited
/// copies with 0, 1 and 2 moved every m/z of msconvert's output to that table.
fn calibration_table(status: &[u8]) -> Result<usize> {
    match status.get(22..24) {
        Some(&[table @ 0..=2, 0]) => Ok(usize::from(table)),
        other => Err(unsupported(format!(
            "QTFL RawData/Status names calibration table {other:?}; only 0, 1 and 2 exist"
        ))),
    }
}

/// TOF calibrations by polarity. `LCMSQTOF Tuning/TOF Calibration Table` holds three tables
/// of calibrant points per polarity (field 10 positive, field 20 negative; each table's
/// field 20: {10: m/z * 1e9, 20: time * 1e12, 30: name}). `table` picks one of the three
/// (see `calibration_table`). `None` when a polarity does not have exactly three tables.
fn parse_calibrations(
    b: &[u8],
    corrections: Corrections,
    table: usize,
) -> Result<(Option<Calibration>, Option<Calibration>)> {
    let bad = || malformed("LCMSQTOF Tuning/TOF Calibration Table is not a parameter record");
    let top = pb_fields(b).ok_or_else(bad)?;
    let pick = |field: u64, correction: Option<Correction>| -> Result<Option<Calibration>> {
        let tables = pb_messages(&top, field);
        if tables.len() != 3 {
            return Ok(None);
        }
        let table = pb_fields(tables[table]).ok_or_else(bad)?;
        let mut points = Vec::new();
        for (f, p) in &table {
            let (20, PbValue::Bytes(p)) = (*f, p) else {
                return Err(unsupported(format!(
                    "field {f} in a table of LCMSQTOF Tuning/TOF Calibration Table; only calibrant points (field 20) were observed"
                )));
            };
            let p = pb_fields(p).ok_or_else(bad)?;
            match (pb_varints(&p, 10).as_slice(), pb_varints(&p, 20).as_slice()) {
                ([mz], [t]) => points.push((*mz, *t)),
                _ => return Err(bad()),
            }
        }
        let mut cal = Calibration::fit(&points)?;
        cal.correction = correction;
        Ok(Some(cal))
    };
    Ok((pick(10, corrections.0)?, pick(20, corrections.1)?))
}

/// `Mass Data Load Format/Mass Correction Cache`: field 30 holds the correction of each
/// polarity (field 10 positive, 20 negative), whose field 10 is {10: c0, 20: c1} as doubles,
/// applied to raw times as c0 + c1 * t. An empty polarity entry means no correction (the pwiz
/// fixture and MTBLS14820). A zero c0 is left out (MSV000100201, corrected with one reference
/// ion). Every file with the stream that was checked against the oracle has both entries, so a
/// missing one is refused rather than read as no correction.
fn parse_mass_corrections(b: &[u8]) -> Result<Corrections> {
    let bad = || malformed("Mass Data Load Format/Mass Correction Cache is not a parameter record");
    let top = pb_fields(b).ok_or_else(bad)?;
    let missing = |what: &str| {
        unsupported(format!(
            "Mass Data Load Format/Mass Correction Cache has no single {what}, so whether m/z values are corrected is unknown"
        ))
    };
    let section = match pb_messages(&top, 30).as_slice() {
        [s] => pb_fields(s).ok_or_else(bad)?,
        _ => return Err(missing("correction section (field 30)")),
    };
    let one = |field: u64| -> Result<Option<Correction>> {
        let polarity = match pb_messages(&section, field).as_slice() {
            [[]] => return Ok(None),
            [p] => pb_fields(p).ok_or_else(bad)?,
            _ => return Err(missing(&format!("polarity entry (field {field})"))),
        };
        let coefficients = match pb_messages(&polarity, 10).as_slice() {
            [c] => pb_fields(c).ok_or_else(bad)?,
            _ => {
                return Err(missing(&format!(
                    "coefficient pair in polarity entry {field}"
                )));
            }
        };
        let mut c = [None, None];
        for (f, v) in &coefficients {
            match (f, v) {
                (10, PbValue::Fixed64(x)) if c[0].is_none() => c[0] = Some(f64::from_bits(*x)),
                (20, PbValue::Fixed64(x)) if c[1].is_none() => c[1] = Some(f64::from_bits(*x)),
                _ => {
                    return Err(unsupported(format!(
                        "mass correction term {f} in Mass Data Load Format/Mass Correction Cache; only the linear c0 + c1 * t was observed"
                    )));
                }
            }
        }
        match c {
            [c0, Some(c1)] if c1.is_finite() && c0.unwrap_or(0.0).is_finite() => {
                Ok(Some((c0.unwrap_or(0.0), c1)))
            }
            _ => Err(bad()),
        }
    };
    Ok((one(10)?, one(20)?))
}

/// Whether `Mass Data Processing/Mass Correction Parameter` names reference ions, that is, asks
/// for a correction: field 20 of the entry of a polarity (field 10 or 20) is not empty.
fn wants_mass_correction(b: &[u8]) -> Result<bool> {
    let bad =
        || malformed("Mass Data Processing/Mass Correction Parameter is not a parameter record");
    let top = pb_fields(b).ok_or_else(bad)?;
    for polarity in [10, 20] {
        for entry in pb_messages(&top, polarity) {
            let entry = pb_fields(entry).ok_or_else(bad)?;
            if pb_messages(&entry, 20).iter().any(|ions| !ions.is_empty()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// One dependent scan of `QTFL RawData/DDA`: field 10 holds one message per precursor, each with
/// its charge in field 40, if the instrument found one, and field 60 per dependent scan {10: event, 20: rt ms, 30: scan number, 40: survey cycle
/// number, 70: {10: precursor m/z * 1e9, 20: raw intensity of the survey peak}}.
#[derive(Clone, Copy, Debug)]
struct DdaRecord {
    event: u32,
    rt_ms: u64,
    scan: usize,
    precursor_mz: u64,
    survey_peak_intensity: Option<u64>,
    /// The charge, 0 for none: as recorded by the instrument, then as [`agreed_charges`] gives it.
    charge: u32,
}

fn parse_dda(b: &[u8]) -> Result<Vec<DdaRecord>> {
    let bad = || malformed("QTFL RawData/DDA is not a parameter record");
    let one = |f: &[(u64, PbValue<'_>)], field: u64| -> Result<u64> {
        match pb_varints(f, field).as_slice() {
            [v] => Ok(*v),
            _ => Err(bad()),
        }
    };
    let mut out = Vec::new();
    for survey in pb_messages(&pb_fields(b).ok_or_else(bad)?, 10) {
        let survey = pb_fields(survey).ok_or_else(bad)?;
        let charge = pb_optional_varint(&survey, 40).map_err(|()| bad())?;
        let charge = u32::try_from(charge.unwrap_or(0)).map_err(|_| bad())?;
        for dep in pb_messages(&survey, 60) {
            let d = pb_fields(dep).ok_or_else(bad)?;
            let precursor = match pb_messages(&d, 70).as_slice() {
                [p] => pb_fields(p).ok_or_else(bad)?,
                _ => return Err(bad()),
            };
            let survey_peak_intensity = pb_optional_varint(&precursor, 20).map_err(|()| bad())?;
            out.push(DdaRecord {
                event: u32::try_from(one(&d, 10)?).map_err(|_| bad())?,
                rt_ms: one(&d, 20)?,
                scan: usize::try_from(one(&d, 30)?).map_err(|_| bad())?,
                precursor_mz: one(&precursor, 10)?,
                survey_peak_intensity,
                charge,
            });
        }
    }
    Ok(out)
}

/// Precursors of one group are at most this far apart in m/z * 1e9 (0.5) and in cycles.
const CHARGE_GROUP_MZ: u64 = 500_000_000;
const CHARGE_GROUP_CYCLES: u32 = 50;

/// The charge the vendor reports for each dependent scan, 0 for none. `scans` are (cycle, recorded
/// m/z * 1e9, recorded charge) in scan order, cycles not decreasing. Precursors at most 0.5 m/z
/// and 50 cycles apart belong to one group, also through others between them, and a group has a
/// charge only when all its records name the same one. This gives every charge, and every missing
/// one, of 42,374 MS2 scans in ten public runs; 49 or 51 cycles, 0.3 or 0.7 m/z do not.
fn agreed_charges(scans: &[(u32, u64, u32)]) -> Vec<u32> {
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    let mut group: Vec<usize> = (0..scans.len()).collect();
    // the precursors of the last 50 cycles by m/z. Two of them at most 0.5 m/z apart are in one
    // group already, so one neighbour on each side stands for all on that side.
    let mut recent = std::collections::BTreeSet::new();
    let mut oldest = 0;
    for (i, &(cycle, mz, _)) in scans.iter().enumerate() {
        while cycle.saturating_sub(scans[oldest].0) > CHARGE_GROUP_CYCLES {
            recent.remove(&(scans[oldest].1, oldest));
            oldest += 1;
        }
        let below = recent.range(..(mz, i)).next_back();
        let above = recent.range((mz, i)..).next();
        for &(other, j) in below.into_iter().chain(above) {
            if mz.abs_diff(other) <= CHARGE_GROUP_MZ {
                let (a, b) = (root(&mut group, i), root(&mut group, j));
                group[a] = b;
            }
        }
        recent.insert((mz, i));
    }
    let mut agreed: Vec<Option<u32>> = vec![None; scans.len()];
    for (i, &(_, _, charge)) in scans.iter().enumerate() {
        let g = root(&mut group, i);
        agreed[g] = match agreed[g] {
            Some(c) if c != charge => Some(0),
            _ => Some(charge),
        };
    }
    (0..scans.len())
        .map(|i| agreed[root(&mut group, i)].unwrap_or(0))
        .collect()
}

/// `File Property`: the analysis date (`dwLowDateTime`/`dwHighDateTime`, a FILETIME) as
/// seconds since the Unix epoch of its wall-clock value, or `None` when absent or zero.
pub(crate) fn parse_analysis_date(b: &[u8]) -> Option<i64> {
    let text: String = b.iter().map(|&c| c as char).collect();
    // LabSolutions writes each 32-bit half as a signed decimal (MTBLS13204 positive DDA run:
    // dwLowDateTime -1485319222), so parse as i64 and keep the low 32 bits.
    let field = |name: &str| -> Option<u64> {
        let open = format!("<{name}>");
        let start = text.find(&open)? + open.len();
        let end = start + text[start..].find('<')?;
        let v: i64 = text[start..end].trim().parse().ok()?;
        (i64::from(i32::MIN)..=i64::from(u32::MAX))
            .contains(&v)
            .then_some(u64::from(v as u32))
    };
    let ft = (field("dwHighDateTime")? << 32) | field("dwLowDateTime")?;
    if ft == 0 {
        return None;
    }
    Some((ft / 10_000_000) as i64 - 11_644_473_600)
}

/// `GUMM_Information/GUMMSubStg/SystemInformation` (UTF-16LE XML): the system name is the
/// first `<IN>` element.
pub(crate) fn parse_system_name(b: &[u8]) -> Option<String> {
    let units: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let start = text.find("<IN>")? + 4;
    let end = start + text[start..].find("</IN>")?;
    Some(text[start..end].to_string())
}

/// Per-scan entry of the index.
#[derive(Clone, Copy, Debug)]
struct ScanEntry {
    rt_ms: u32,
    /// 0-based cycle index (index record 0x08).
    cycle: u32,
    /// Position of the scan's event in `LcdFile::events`.
    event: usize,
    /// For a dependent scan: its `QTFL RawData/DDA` record.
    dda: Option<DdaRecord>,
    /// `None` in a file without profile data.
    profile: Option<ProfileEntry>,
    centroid_offset: u64,
}

/// Size of the scan headers of a data stream: 64 bytes, or 72 in files of LabSolutions 5.120
/// (MSV000100201; the 8 bytes more are not interpreted). It follows from the first scan's
/// payload size and the start of the next scan.
fn scan_header_size(
    c: &mut Container,
    stream: &str,
    mut offsets: impl Iterator<Item = u64>,
) -> Result<usize> {
    let Some(first) = offsets.next() else {
        return Ok(SCAN_HEADER_SIZE);
    };
    let next = match offsets.next() {
        Some(next) => next,
        None => c.stream_len(stream)?,
    };
    let b = c.read_at(stream, first, SCAN_HEADER_SIZE)?;
    let size = next
        .checked_sub(first)
        .and_then(|n| n.checked_sub(u64::from(ScanHeader::parse(&b).payload_size)));
    match size {
        Some(64) => Ok(64),
        Some(72) => Ok(72),
        _ => Err(unsupported(format!(
            "{stream}: scan headers of {size:?} bytes; only 64 and 72 were observed"
        ))),
    }
}

#[derive(Clone, Copy, Debug)]
struct ProfileEntry {
    offset: u64,
    /// `Profile TIC`: sum of the raw profile intensities (checked on decode).
    tic: u64,
}

/// A decoded scan in pwiz `Shimadzu::Spectrum` terms.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct QtofSpectrum {
    /// Scan time in milliseconds (pwiz `getScanTime`).
    pub scan_time_ms: f64,
    /// pwiz `getMinX` / `getMaxX`.
    pub min_x: f64,
    /// pwiz `getMaxX`; 0 for triple-quadrupole SIM scans, whose `min_x` is the first ion.
    pub max_x: f64,
    /// pwiz `getBasePeakX`.
    pub base_peak_x: f64,
    /// pwiz `getBasePeakY`.
    pub base_peak_y: f64,
    /// pwiz `getSumY`.
    pub sum_y: f64,
    /// Profile points (m/z, intensity), window end points included.
    pub profile: (Vec<f64>, Vec<f64>),
    /// Centroid points (m/z, intensity).
    pub centroid: (Vec<f64>, Vec<f64>),
    /// Selected ion m/z of an MS2 scan; `None` for MS1 and for precursor ion and neutral loss scans,
    /// which select no ion.
    pub precursor_mz: Option<f64>,
    /// What the SDK and msconvert give as the precursor m/z of the triple-quadrupole scans that have
    /// none: the product of a precursor ion scan, the loss of a neutral loss scan, the start of the
    /// range of a full scan, the first ion of a SIM scan.
    pub msconvert_precursor_mz: Option<f64>,
    /// Precursor charge of an MS2 scan, where the vendor reports one.
    pub precursor_charge: Option<u32>,
}

/// An open QTFL .lcd file (pwiz `ShimadzuReader`).
pub struct LcdFile {
    container: Mutex<Container>,
    system_name: String,
    analysis_date: Option<i64>,
    scans: Vec<ScanEntry>,
    /// `Centroid SumTIC`: (rt ms, TIC) per scan.
    /// Why it cannot be read, else (rt ms, TIC) of each MS1 scan. Only the TIC chromatogram uses it.
    sum_tic: std::result::Result<Vec<(u32, u64)>, String>,
    /// The TIC's smoothing settings, or why they cannot be used.
    smoothing: std::result::Result<Smoothing, String>,
    /// Calibrations of the positive and negative polarity, when the file has them.
    calibrations: (Option<Calibration>, Option<Calibration>),
    events: Vec<ScanEvent>,
    /// Sizes of the scan headers in `Centroid Data` and `Profile Data`.
    centroid_header: usize,
    profile_header: usize,
}

fn records(b: &[u8], size: usize, what: &str) -> Result<usize> {
    if !b.len().is_multiple_of(size) {
        return Err(malformed(format!(
            "{what} size {} is not a multiple of {size}",
            b.len()
        )));
    }
    Ok(b.len() / size)
}

/// `Centroid SumTIC` as (rt ms, TIC) of each MS1 scan.
fn parse_sum_tic(b: &[u8], ms1: &[&ScanEntry]) -> Result<Vec<(u32, u64)>> {
    if b.len() != 8 + 16 * ms1.len() || u64_at(b, 0) != INTENSITY_NUMERATOR {
        return Err(unsupported(
            "QTFL RawData/Centroid SumTIC layout differs from the verified one (u64 100, then one 16-byte record per MS1 scan)",
        ));
    }
    ms1.iter()
        .enumerate()
        .map(|(k, e)| {
            let s = &b[8 + k * 16..];
            if u32_at(s, 4) as usize != k + 1 || u32_at(s, 0) != e.rt_ms {
                return Err(malformed(format!(
                    "QTFL RawData/Centroid SumTIC record {k} does not match MS1 scan {}",
                    k + 1
                )));
            }
            Ok((u32_at(s, 0), u64_at(s, 8)))
        })
        .collect()
}

impl LcdFile {
    /// Opens `path` and checks every precondition the reader was verified under.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut c = Container::open(path)?;
        if !c.is_stream("/QTFL RawData/Mass Parameters") {
            let variant = if c.is_storage("/TTFL Raw Data") {
                "IT-TOF (TTFL Raw Data)"
            } else if c.is_storage("/GCMS Raw Data") {
                "GC-MS"
            } else if c.exists("/Mass Raw Data") || c.exists("/TLM Raw Data") {
                "quadrupole LC-MS (triple quadrupole SRM or single quadrupole)"
            } else {
                "no mass spectrometer data"
            };
            return Err(unsupported(format!(
                "only LCMS-9030 Q-TOF data (QTFL RawData) is supported; this file holds {variant}"
            )));
        }
        let events = parse_mass_parameters(&c.read("/QTFL RawData/Mass Parameters")?)?;
        if !c.is_stream(STATUS) {
            return Err(unsupported(format!(
                "no {} stream; every verified file has it and the m/z calibration depends on it",
                &STATUS[1..]
            )));
        }
        let corrections = if c.is_stream(MASS_CORRECTIONS) {
            parse_mass_corrections(&c.read(MASS_CORRECTIONS)?)?
        } else if c.is_stream(CORRECTION_SETTINGS)
            && !wants_mass_correction(&c.read(CORRECTION_SETTINGS)?)?
        {
            // a file whose masses were never corrected
            (None, None)
        } else {
            return Err(unsupported(format!(
                "no {} stream, and {} does not say that m/z values are not corrected",
                &MASS_CORRECTIONS[1..],
                &CORRECTION_SETTINGS[1..]
            )));
        };
        let table = calibration_table(&c.read(STATUS)?)?;
        let calibrations = parse_calibrations(
            &c.read("/LCMSQTOF Tuning/TOF Calibration Table")?,
            corrections,
            table,
        )?;
        for e in &events {
            let (cal, name) = match e.polarity {
                Polarity::Positive => (calibrations.0, "positive"),
                Polarity::Negative => (calibrations.1, "negative"),
            };
            if cal.is_none() {
                return Err(unsupported(format!(
                    "scan event {} is {name} but the TOF calibration table does not have the 3 {name} tables the reader was verified with",
                    e.number
                )));
            }
        }
        let dda = if c.exists("/QTFL RawData/DDA") {
            parse_dda(&c.read("/QTFL RawData/DDA")?)?
        } else {
            Vec::new()
        };

        let pidx = c.read("/QTFL RawData/Profile Index")?;
        let cidx = c.read("/QTFL RawData/Centroid Index")?;
        let rt = c.read("/QTFL RawData/Retention Time")?;
        let ptic = c.read("/QTFL RawData/Profile TIC")?;
        let sumtic = c.read("/QTFL RawData/Centroid SumTIC");
        let n = records(&cidx, INDEX_RECORD_SIZE, "QTFL RawData/Centroid Index")?;
        let counts = [
            records(&pidx, INDEX_RECORD_SIZE, "QTFL RawData/Profile Index")?,
            records(&rt, RT_RECORD_SIZE, "QTFL RawData/Retention Time")?,
            records(&ptic, 8, "QTFL RawData/Profile TIC")?,
        ];
        // runs that stored centroids only have empty profile streams
        let has_profile = !(pidx.is_empty() && ptic.is_empty());
        if counts[1] != n || has_profile && (counts[0] != n || counts[2] != n) {
            return Err(malformed(format!(
                "scan counts disagree: centroid index {n}, profile index {}, retention time {}, profile TIC {}",
                counts[0], counts[1], counts[2]
            )));
        }
        let mut scans = Vec::with_capacity(n);
        for i in 0..n {
            let q = &cidx[i * INDEX_RECORD_SIZE..];
            let p = if has_profile {
                &pidx[i * INDEX_RECORD_SIZE..]
            } else {
                q
            };
            let r = &rt[i * RT_RECORD_SIZE..];
            let scan = i as u32 + 1;
            // index records: offset, cycle index, ..., scan index, event number
            for (rec, what) in [(p, "Profile Index"), (q, "Centroid Index")] {
                if u32_at(rec, 16) != i as u32
                    || u32_at(rec, 8) != u32_at(p, 8)
                    || u32_at(rec, 20) != u32_at(p, 20)
                {
                    return Err(malformed(format!(
                        "QTFL RawData/{what} record {i} is not in scan order"
                    )));
                }
            }
            let event_number = u32_at(p, 20);
            let event = events
                .iter()
                .position(|e| e.number == event_number)
                .ok_or_else(|| {
                    unsupported(format!(
                        "scan {scan} has scan event {event_number}, which QTFL RawData/Mass Parameters does not define"
                    ))
                })?;
            if u32_at(r, 4) != scan {
                return Err(malformed(format!(
                    "QTFL RawData/Retention Time record {i} is out of scan order"
                )));
            }
            scans.push(ScanEntry {
                rt_ms: u32_at(r, 0),
                cycle: u32_at(p, 8),
                event,
                dda: None,
                profile: has_profile.then(|| ProfileEntry {
                    offset: u64_at(p, 0),
                    tic: u64_at(&ptic, i * 8),
                }),
                centroid_offset: u64_at(q, 0),
            });
        }

        // Centroid SumTIC: u64 100, then one 16-byte record per MS1 scan: rt ms, MS1 ordinal
        // (1-based), TIC
        let ms1: Vec<&ScanEntry> = scans
            .iter()
            .filter(|s| events[s.event].ms_level == 1)
            .collect();
        let sum_tic = sumtic
            .and_then(|b| parse_sum_tic(&b, &ms1))
            .map_err(|e| e.to_string());

        // dependent scans: each MS2 scan has one DDA record
        for d in &dda {
            let entry = d
                .scan
                .checked_sub(1)
                .and_then(|i| scans.get(i))
                .ok_or_else(|| {
                    malformed(format!(
                        "QTFL RawData/DDA names scan {}, which does not exist",
                        d.scan
                    ))
                })?;
            let ev = &events[entry.event];
            if ev.ms_level != 2
                || ev.number != d.event
                || u64::from(entry.rt_ms) != d.rt_ms
                || entry.dda.is_some()
            {
                return Err(malformed(format!(
                    "QTFL RawData/DDA record of scan {} does not match the scan index",
                    d.scan
                )));
            }
            scans[d.scan - 1].dda = Some(*d);
        }
        if let Some(i) = scans
            .iter()
            .position(|s| events[s.event].ms_level == 2 && s.dda.is_none())
        {
            return Err(unsupported(format!(
                "MS2 scan {} has no QTFL RawData/DDA record; only data-dependent MS2 was verified",
                i + 1
            )));
        }
        let mut dependent: Vec<_> = scans
            .iter_mut()
            .filter_map(|s| s.dda.as_mut().map(|d| (s.cycle, d)))
            .collect();
        let records: Vec<_> = dependent
            .iter()
            .map(|(cycle, d)| (*cycle, d.precursor_mz, d.charge))
            .collect();
        for ((_, d), charge) in dependent.iter_mut().zip(agreed_charges(&records)) {
            d.charge = charge;
        }

        // only the TIC needs them
        let smoothing = c
            .is_stream(SETTINGS_STREAM)
            .then(|| c.read(SETTINGS_STREAM))
            .transpose()
            .and_then(|b| Smoothing::parse(b.as_deref()))
            .map_err(|e| e.to_string());

        let system_name = if c.exists("/GUMM_Information/GUMMSubStg/SystemInformation") {
            parse_system_name(&c.read("/GUMM_Information/GUMMSubStg/SystemInformation")?)
        } else {
            None
        }
        // empty is an unknown instrument, like a name without a known model
        .unwrap_or_default();
        let analysis_date = if c.exists("/File Property") {
            parse_analysis_date(&c.read("/File Property")?)
        } else {
            None
        };

        let centroid_header = scan_header_size(
            &mut c,
            "/QTFL RawData/Centroid Data",
            scans.iter().map(|s| s.centroid_offset),
        )?;
        let profile_header = scan_header_size(
            &mut c,
            "/QTFL RawData/Profile Data",
            scans.iter().filter_map(|s| Some(s.profile?.offset)),
        )?;

        let file = LcdFile {
            container: Mutex::new(c),
            system_name,
            analysis_date,
            scans,
            sum_tic,
            smoothing,
            calibrations,
            events,
            centroid_header,
            profile_header,
        };
        // every scan header must match the verified layout before any output is written
        for scan in 1..=file.scans.len() {
            file.headers(scan)?;
        }
        Ok(file)
    }

    /// pwiz `getSystemName`.
    pub fn system_name(&self) -> &str {
        &self.system_name
    }

    /// pwiz `getAnalysisDate`: wall-clock seconds since the Unix epoch.
    pub fn analysis_date(&self) -> Option<i64> {
        self.analysis_date
    }

    /// Instrument, start time and acquisition type, as the file states them.
    pub fn info(&self) -> RunInfo {
        crate::run_info(
            &self.system_name,
            self.analysis_date,
            AcquisitionType::Unknown,
        )
    }

    /// Number of scans: [`spectrum`](Self::spectrum) takes 1 to `len()`.
    pub fn len(&self) -> usize {
        self.scans.len()
    }

    /// True when there is no scan to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &[]
    }

    /// pwiz `getMSLevels`: the MS levels present, ascending.
    pub fn ms_levels(&self) -> Vec<i32> {
        let mut levels: Vec<i32> = self
            .scans
            .iter()
            .map(|s| self.events[s.event].ms_level)
            .collect();
        levels.sort_unstable();
        levels.dedup();
        levels
    }

    fn event(&self, scan: usize) -> &ScanEvent {
        let i = scan
            .checked_sub(1)
            .and_then(|i| self.scans.get(i))
            .map_or(0, |s| s.event);
        &self.events[i]
    }

    /// pwiz `getSpectrumInfo(scan).msLevel` (1-based scan; out of range gives the first
    /// event's level).
    pub fn ms_level(&self, scan: usize) -> i32 {
        self.event(scan).ms_level
    }

    /// pwiz `getPolarity` (1-based scan; out of range gives the first event's polarity).
    pub fn polarity(&self, scan: usize) -> Polarity {
        self.event(scan).polarity
    }

    /// The calibration of the first scan event's polarity.
    pub fn calibration(&self) -> Calibration {
        self.calibration_for(&self.events[0])
    }

    fn calibration_for(&self, e: &ScanEvent) -> Calibration {
        // presence is checked in `open` for every event's polarity
        match e.polarity {
            Polarity::Positive => self.calibrations.0,
            Polarity::Negative => self.calibrations.1,
        }
        .expect("calibration checked in open")
    }

    fn read_at(&self, stream: &str, offset: u64, len: usize) -> Result<Vec<u8>> {
        self.container
            .lock()
            .map_err(|_| malformed("compound file lock poisoned"))?
            .read_at(stream, offset, len)
    }

    fn header(&self, stream: &str, offset: u64) -> Result<ScanHeader> {
        Ok(ScanHeader::parse(&self.read_at(
            stream,
            offset,
            SCAN_HEADER_SIZE,
        )?))
    }

    /// Profile (if any) and centroid headers of `scan` (1-based), checked against the verified
    /// layout.
    fn headers(&self, scan: usize) -> Result<(Option<ScanHeader>, ScanHeader)> {
        let e = &self.scans[scan - 1];
        let ev = &self.events[e.event];
        let p = e
            .profile
            .map(|p| self.header("/QTFL RawData/Profile Data", p.offset))
            .transpose()?;
        let c = self.header("/QTFL RawData/Centroid Data", e.centroid_offset)?;
        for (h, profile) in p.iter().map(|p| (p, true)).chain([(&c, false)]) {
            let what = if profile { "profile" } else { "centroid" };
            if h.cycle_number != e.cycle + 1 || h.scan_index as usize != scan - 1 {
                return Err(malformed(format!(
                    "{what} record of scan {scan} has cycle {} and scan index {}",
                    h.cycle_number, h.scan_index
                )));
            }
            let ms_level = ev.ms_level as u16;
            let event = u16::try_from(ev.number).unwrap_or(u16::MAX);
            if h.codes[0] != event
                || h.codes[1] != ms_level
                || !matches!(h.codes[2], 0 | 2)
                || h.codes[3] != u16::from(profile)
            {
                return Err(unsupported(format!(
                    "scan {scan}: {what} header codes {:?}; expected [{event}, {ms_level}, 0 or 2, {}]",
                    h.codes,
                    u16::from(profile)
                )));
            }
            let ok = if profile {
                h.value_width == PROFILE_TOKEN_WIDTH
            } else {
                CENTROID_INTENSITY_WIDTHS.contains(&h.value_width)
            };
            if !ok || h.flag > 1 || h.reserved != 0 {
                return Err(unsupported(format!(
                    "scan {scan}: {what} value width {} bytes, flag {}, bytes 0x26..0x28 {:#x} were not observed",
                    h.value_width, h.flag, h.reserved
                )));
            }
        }
        if p.as_ref().is_some_and(|p| p.window_bins != c.window_bins) {
            return Err(malformed(format!(
                "scan {scan}: profile and centroid windows differ"
            )));
        }
        Ok((p, c))
    }

    fn scale(ev: &ScanEvent, raw: u64) -> u64 {
        // round half up of raw * 100 / divisor (ties occur when 8 divides the divisor)
        let d = ev.intensity_divisor;
        (raw * 2 * INTENSITY_NUMERATOR + d) / (2 * d)
    }

    /// Raw centroid peaks of `scan` (1-based): N u64 raw times, then N intensities of the
    /// header's value width.
    fn centroid_raw(&self, scan: usize, ch: &ScanHeader) -> Result<Vec<(u64, u32)>> {
        let e = &self.scans[scan - 1];
        let cp = self.read_at(
            "/QTFL RawData/Centroid Data",
            e.centroid_offset + self.centroid_header as u64,
            ch.payload_size as usize,
        )?;
        let w = ch.value_width as usize;
        let rec = 8 + w;
        if !cp.len().is_multiple_of(rec) {
            return Err(malformed(format!(
                "scan {scan}: centroid payload {} is not a multiple of {rec}",
                cp.len()
            )));
        }
        let n = cp.len() / rec;
        Ok((0..n)
            .map(|i| {
                let o = n * 8 + i * w;
                let y = cp[o..o + w]
                    .iter()
                    .rev()
                    .fold(0u32, |acc, &b| acc << 8 | u32::from(b));
                (u64_at(&cp, i * 8), y)
            })
            .collect())
    }

    /// pwiz precursor m/z of a dependent scan: the recorded m/z, with the file's mass correction
    /// when the record also has the intensity of the survey peak (without it, it stays
    /// uncorrected). This gives all 42,374 MS2 scans of the ten DDA runs compared.
    fn precursor_mz(&self, scan: usize, d: &DdaRecord) -> f64 {
        let mz = d.precursor_mz as f64 / MZ_SCALE;
        let cal = self.calibration_for(self.event(scan));
        if cal.correction.is_none() || d.survey_peak_intensity.is_none() {
            return round4(mz);
        }
        let raw = (mz.sqrt() - cal.intercept) / cal.slope * TIME_SCALE;
        Calibration::rounded(cal.reported_mz(raw))
    }

    /// The profile points of `scan`, between the ends of its m/z window. `empty`: the scan has no
    /// centroids.
    fn profile(
        &self,
        scan: usize,
        ph: &ScanHeader,
        entry: ProfileEntry,
        (min_x, max_x): (f64, f64),
        empty: bool,
    ) -> Result<(Vec<f64>, Vec<f64>)> {
        let ev = self.event(scan);
        let cal = self.calibration_for(ev);
        let (lo_bin, hi_bin) = (u64::from(ph.window_bins.0), u64::from(ph.window_bins.1));
        // profile: prefix, then 24-bit tokens from bin block_lo * 512 to block_hi * 512.
        // A token with bit 23 set skips (value & 0x7FFFFF) + 1 empty bins; any other token
        // v is followed by v + 1 intensities for consecutive bins.
        let pp = self.read_at(
            "/QTFL RawData/Profile Data",
            entry.offset + self.profile_header as u64,
            ph.payload_size as usize,
        )?;
        if ph.block_range.1 < ph.block_range.0 {
            return Err(malformed(format!(
                "scan {scan}: profile block range is reversed"
            )));
        }
        let prefix = profile_prefix_size((ph.block_range.1 - ph.block_range.0) as usize);
        if pp.len() < prefix {
            return Err(malformed(format!("scan {scan}: profile payload too short")));
        }
        let start_bin = u64::from(ph.block_range.0) * PROFILE_BLOCK_BINS;
        let end_bin = u64::from(ph.block_range.1) * PROFILE_BLOCK_BINS;
        let token = |i: usize| -> Result<u32> {
            if i + 3 > pp.len() {
                return Err(malformed(format!(
                    "scan {scan}: profile data ends inside a run"
                )));
            }
            Ok(u24_at(&pp, i))
        };
        // Tokens run from the start bin to the end of the payload (0 to 3 zero bytes of padding
        // after them) and end exactly at the end bin. Positions are relative to the start bin.
        let mut i = prefix;
        let mut bin = 0u64;
        // (first bin, [(raw intensity, reported as a point)])
        let mut runs: Vec<(u64, Vec<(u32, bool)>)> = Vec::new();
        let mut raw_sum = 0u64;
        while pp.len() - i > 3 || pp[i..].iter().any(|&b| b != 0) {
            let v = token(i)?;
            i += 3;
            if v & 0x80_0000 != 0 {
                // repeat: (v & 0xFF) + 1 bins of intensity (v >> 8) & 0x7FFF; intensity 0 is
                // empty bins. The vendor reports only the first and last bin of a repeat.
                let count = (v & 0xFF) as usize + 1;
                let y = (v >> 8) & 0x7FFF;
                if bin + count as u64 > end_bin - start_bin {
                    return Err(malformed(format!(
                        "scan {scan}: profile run past end bin {end_bin}"
                    )));
                }
                if y != 0 {
                    raw_sum += u64::from(y) * count as u64;
                    let rep = (0..count).map(|j| (y, j == 0 || j + 1 == count));
                    match runs.last_mut() {
                        Some((s, vals)) if *s + vals.len() as u64 == bin => vals.extend(rep),
                        _ => runs.push((bin, rep.collect())),
                    }
                }
                let count = count as u64;
                bin += count;
            } else {
                // bound the file's run length by the tokens left and the bins left before
                // allocating for it
                let len = u64::from(v) + 1;
                if len > ((pp.len() - i) / 3) as u64 || bin + len > end_bin - start_bin {
                    return Err(malformed(format!(
                        "scan {scan}: profile run of {len} bins past the payload or end bin {end_bin}"
                    )));
                }
                let mut vals = Vec::with_capacity(len as usize);
                for _ in 0..=v {
                    let y = token(i)?;
                    i += 3;
                    raw_sum += u64::from(y);
                    vals.push((y, true));
                }
                let len = vals.len() as u64;
                match runs.last_mut() {
                    Some((s, prev)) if *s + prev.len() as u64 == bin => prev.extend(vals),
                    _ => runs.push((bin, vals)),
                }
                bin += len;
            }
        }
        if bin != end_bin - start_bin {
            return Err(malformed(format!(
                "scan {scan}: profile data does not end at bin {end_bin} followed by padding"
            )));
        }
        let runs: Vec<(u64, Vec<(u32, bool)>)> =
            runs.into_iter().map(|(s, v)| (start_bin + s, v)).collect();
        // Profile TIC does not count runs outside the scan's bin window (seen below the window of
        // MS2 scans)
        let mut crosses = false;
        for (start, vals) in &runs {
            let end = start + vals.len() as u64; // exclusive
            if end <= lo_bin || *start > hi_bin {
                raw_sum -= vals.iter().map(|&(y, _)| u64::from(y)).sum::<u64>();
            } else {
                crosses |= *start < lo_bin || end > hi_bin + 1;
            }
        }
        if raw_sum != entry.tic && !crosses {
            return Err(malformed(format!(
                "scan {scan}: decoded profile intensities sum to {raw_sum}, Profile TIC says {}",
                entry.tic
            )));
        }
        // a scan with profile data but no centroids was observed (the vendor reports base peak
        // and TIC 0 from the empty centroid list); centroids without profile data were not
        if runs.is_empty() && !empty {
            return Err(unsupported(format!(
                "scan {scan} has centroid peaks but no profile data; not observed"
            )));
        }
        // points: each run with a zero before and after it (runs that touch share no zero)
        let mut points: Vec<(u64, u64)> = Vec::new();
        for (k, (start, vals)) in runs.iter().enumerate() {
            let end = start + vals.len() as u64; // exclusive
            let prev_end = k.checked_sub(1).map(|j| runs[j].0 + runs[j].1.len() as u64);
            match prev_end {
                Some(pe) if pe == *start => {}
                Some(pe) if pe + 1 == *start => {
                    return Err(unsupported(format!(
                        "scan {scan}: profile runs separated by one empty bin at {pe}; not observed"
                    )));
                }
                _ => points.push((start.saturating_sub(1), 0)),
            }
            for (j, &(y, shown)) in vals.iter().enumerate() {
                if !shown {
                    continue;
                }
                let yi = Self::scale(ev, u64::from(y));
                if yi == 0 && y != 0 {
                    return Err(unsupported(format!(
                        "scan {scan}: raw profile intensity {y} rounds to 0; not observed"
                    )));
                }
                points.push((start + j as u64, yi));
            }
            let next_start = runs.get(k + 1).map(|r| r.0);
            if next_start != Some(end) {
                points.push((end, 0));
            }
        }
        // the points inside the m/z window of the method, and the profile at its two ends
        let points: Vec<(f64, f64)> = points
            .into_iter()
            .map(|(b, y)| (cal.bin_mz_exact(b), y as f64))
            .collect();
        let from = points.partition_point(|&(mz, _)| mz <= min_x);
        let to = points.partition_point(|&(mz, _)| mz < max_x).max(from);
        let at = |mz: f64, next: usize| match (next.checked_sub(1), points.get(next)) {
            (Some(i), Some(&(x1, y1))) => {
                let (x0, y0) = points[i];
                (y0 + (y1 - y0) * (mz - x0) / (x1 - x0)).max(0.0).round()
            }
            _ => 0.0,
        };
        let mut p_mz = Vec::with_capacity(to - from + 2);
        let mut p_int = Vec::with_capacity(to - from + 2);
        p_mz.push(min_x);
        p_int.push(at(min_x, from));
        for &(mz, y) in &points[from..to] {
            p_mz.push(Calibration::rounded(mz));
            p_int.push(y);
        }
        p_mz.push(max_x);
        p_int.push(at(max_x, to));

        Ok((p_mz, p_int))
    }

    /// pwiz `getSpectrum(scan)` with both data kinds decoded.
    pub fn spectrum(&self, scan: usize) -> Result<QtofSpectrum> {
        if scan == 0 || scan > self.scans.len() {
            return Err(malformed(format!("scan {scan} out of range")));
        }
        let e = self.scans[scan - 1];
        let ev = self.events[e.event];
        let (ph, ch) = self.headers(scan)?;
        let cal = &self.calibration_for(&ev);
        let min_x = round4(ev.window.0 as f64 / MZ_SCALE);
        let max_x = round4(ev.window.1 as f64 / MZ_SCALE);

        let raw = self.centroid_raw(scan, &ch)?;
        let n = raw.len();
        let mut c_mz = Vec::with_capacity(n);
        let mut c_int = Vec::with_capacity(n);
        let mut raw_max = 0u32;
        let mut base_peak_found = false;
        let mut sum_y = 0u64;
        for (x, y) in raw {
            raw_max = raw_max.max(y);
            base_peak_found |= x == ch.base_peak_x && y == ch.base_peak_y;
            let mz = cal.reported_mz(x as f64);
            // the vendor leaves out what is outside the m/z window of the method, before rounding
            if mz < min_x || mz > max_x {
                continue;
            }
            let yi = Self::scale(&ev, u64::from(y));
            sum_y += yi;
            c_mz.push(Calibration::rounded(mz));
            c_int.push(yi as f64);
        }
        // an empty scan (seen on the DDA runs) has a zero base peak in its header; the vendor
        // reports base peak m/z 0 and no profile points but the window ends
        let empty = n == 0;
        if empty && (ch.base_peak_x != 0 || ch.base_peak_y != 0) {
            return Err(malformed(format!(
                "scan {scan} has no centroid peaks but a base peak in its header"
            )));
        }
        if !empty && (raw_max != ch.base_peak_y || !base_peak_found) {
            return Err(malformed(format!(
                "scan {scan}: centroid base peak in the header is not the most intense peak"
            )));
        }

        let profile = match (&ph, e.profile) {
            (Some(ph), Some(entry)) => self.profile(scan, ph, entry, (min_x, max_x), empty)?,
            _ => Default::default(),
        };

        // the first centroid of highest reported intensity: when two raw intensities round to the
        // same value it can differ from the header's base peak (seen on the DDA runs)
        let top = (0..c_int.len()).reduce(|a, b| if c_int[b] > c_int[a] { b } else { a });
        Ok(QtofSpectrum {
            scan_time_ms: f64::from(e.rt_ms),
            min_x,
            max_x,
            base_peak_x: top.map_or(0.0, |i| c_mz[i]),
            base_peak_y: top.map_or(0.0, |i| c_int[i]),
            sum_y: sum_y as f64,
            profile,
            centroid: (c_mz, c_int),
            precursor_mz: e.dda.map(|d| self.precursor_mz(scan, &d)),
            msconvert_precursor_mz: None,
            precursor_charge: e.dda.map(|d| d.charge).filter(|&c| c != 0),
        })
    }

    /// pwiz `getTIC(ms1Only)`: times in seconds and intensities.
    ///
    /// `ms1_only` (Reader::Config `globalChromatogramsAreMs1Only`, not reachable from msconvert)
    /// is refused: the oracle cannot run it, and pwiz's own reference for it (written by
    /// 3.0.25282) has a different time axis (0.02 per 200 ms scan, in minutes), so the vendor
    /// behaviour is unknown.
    pub fn tic(&self, ms1_only: bool) -> Result<(Vec<f64>, Vec<f64>)> {
        if ms1_only {
            return Err(unsupported(
                "TIC chromatogram with globalChromatogramsAreMs1Only: the vendor time axis for this mode is not verified",
            ));
        }
        if self.ms_levels() != [1] {
            return Err(unsupported(
                "TIC chromatogram of a file with MS2 scans: the vendor's point count differs from the scan count (13283 points for 13073 scans on a DDA run) and the rule is not known",
            ));
        }
        let smoothing = self.smoothing.as_ref().map_err(unsupported)?;
        let sum_tic = self.sum_tic.as_deref().map_err(unsupported)?;
        let ms: Vec<u32> = sum_tic.iter().map(|&(rt, _)| rt).collect();
        let sums: Vec<f64> = sum_tic.iter().map(|&(_, sum)| sum as f64).collect();
        let v = smoothing.apply(&ms, &sums, &mut 0)?;
        let t = ms.iter().map(|&rt| f64::from(rt) * 0.001).collect();
        Ok((t, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_at_past_end_of_stream_is_an_error_without_allocating_the_claim() {
        // A corrupt scan header (payload size 0xFFFFFFFF at 0x18) made `read_at` allocate
        // 4 GiB before finding the stream too short.
        let path = std::env::temp_dir().join(format!("rb-lcd-read-at-{}.lcd", std::process::id()));
        {
            let mut c = cfb::create(&path).unwrap();
            let mut s = c.create_stream("/Data").unwrap();
            std::io::Write::write_all(&mut s, &[7u8; 64]).unwrap();
        }
        let lcd = LcdFile {
            container: Mutex::new(Container::open(&path).unwrap()),
            system_name: String::new(),
            analysis_date: None,
            scans: Vec::new(),
            sum_tic: Ok(Vec::new()),
            smoothing: Err(String::new()),
            calibrations: (None, None),
            events: Vec::new(),
            centroid_header: SCAN_HEADER_SIZE,
            profile_header: SCAN_HEADER_SIZE,
        };
        assert!(lcd.read_at("/Data", 32, u32::MAX as usize).is_err());
        assert!(lcd.read_at("/Data", u64::MAX, 2).is_err());
        assert_eq!(lcd.read_at("/Data", 60, 4).unwrap(), vec![7u8; 4]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn round4_matches_oracle_bits() {
        assert_eq!(round4(102.95100000000001), 102.95100000000001);
        assert_eq!(round4(102.951_000_3), 0.0001 * 1_029_510.0);
        assert_eq!(round4(126.905_49), 126.9055);
    }

    #[test]
    fn fixture_calibration_line() {
        // negative table 3 of the fixture (observed values)
        let pts = [
            (126_904_973_000, 529_495_765_958_000),
            (426_693_459_000, 969_245_377_062_502),
            (876_376_188_000, 1_388_193_774_357_708),
            (1_475_953_160_000, 1_800_932_422_037_012),
            (1_625_847_403_000, 1_890_071_783_910_932),
        ];
        let c = Calibration::fit(&pts).unwrap();
        assert!((c.intercept + 0.042_742_24).abs() < 1e-8, "{c:?}");
        assert!((c.slope - 0.021_356_09).abs() < 1e-8, "{c:?}");
        // scan 1 base peak of the fixture: raw time 529496444447541 -> 126.9055
        assert_eq!(c.time_mz(529_496_444_447_541), 126.9055);
        assert!(Calibration::fit(&pts[..1]).is_err());
    }

    #[test]
    fn mz_ties_round_as_the_oracle() {
        // (calibration points, mass correction, [(raw time, msconvert's m/z)]): the m/z values
        // nearest to a tie in three public runs. The unrounded m/z lie 4.0e-10 to 6.6e-10 below it.
        let tables = [
            (
                [
                    (276_799_262_000, 792_538_110_857_528),
                    (426_693_503_000, 983_838_888_635_042),
                    (876_376_226_000, 1_409_683_701_671_367),
                    (1_475_953_191_000, 1_829_216_825_161_495),
                    (1_625_847_432_000, 1_919_823_445_293_013),
                ],
                (945_977_914.416_301, 0.999_998_381_856_906_5),
                vec![
                    (1_693_659_613_899_239, 1265.2256),
                    (1_736_532_182_171_255, 1330.1171),
                    (1_720_121_132_054_479, 1305.0858),
                    (510_934_433_240_182, 114.9342),
                    (1_800_632_006_934_149, 1430.1649),
                ],
            ),
            (
                [
                    (172_883_462_000, 617_422_120_045_734),
                    (472_671_944_000, 1_020_463_326_993_970),
                    (922_354_668_000, 1_425_228_808_299_184),
                    (1_372_037_391_000, 1_738_126_617_605_726),
                    (1_971_614_356_000, 2_083_441_405_706_991),
                ],
                (36_422_980.208_764_48, 0.999_997_598_529_653_4),
                vec![
                    (856_820_775_215_104, 333.1447),
                    (956_286_153_765_983, 415.0498),
                    (1_140_436_562_126_176, 590.4267),
                ],
            ),
            (
                [
                    (172_883_462_000, 617_434_496_201_029),
                    (472_671_944_000, 1_020_482_995_357_978),
                    (922_354_668_000, 1_425_255_732_954_299),
                    (1_372_037_391_000, 1_738_158_643_659_517),
                    (1_971_614_356_000, 2_083_479_309_420_625),
                ],
                (0.0, 0.999_996_672_095_847_4),
                vec![
                    (904_457_650_230_637, 371.2341),
                    (1_374_519_226_432_929, 857.8200),
                    (895_480_180_896_412, 363.8956),
                ],
            ),
        ];
        for (points, correction, values) in tables {
            let mut c = Calibration::fit(&points).unwrap();
            c.correction = Some(correction);
            for (raw, want) in values {
                assert_eq!(c.time_mz(raw), round4(want), "raw time {raw}");
            }
        }
    }

    #[test]
    fn charges_of_a_group_must_agree() {
        let mz = |x: f64| (x * 1e9) as u64;
        // alone; 50 cycles apart and without a charge; 51 cycles apart
        assert_eq!(agreed_charges(&[(0, mz(300.0), 2)]), [2]);
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (50, mz(300.0), 0)]),
            [0, 0]
        );
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (51, mz(300.0), 0)]),
            [1, 0]
        );
        // two charges; 0.5 m/z apart; more
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (1, mz(300.5), 2)]),
            [0, 0]
        );
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (1, mz(300.6), 2)]),
            [1, 2]
        );
        // the first and the last are linked by the ones between: in time, then in m/z, where the
        // link comes last
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (40, mz(300.1), 1), (80, mz(300.2), 0)]),
            [0, 0, 0]
        );
        assert_eq!(
            agreed_charges(&[(0, mz(300.0), 1), (0, mz(300.8), 0), (1, mz(300.4), 1)]),
            [0, 0, 0]
        );
        assert!(agreed_charges(&[]).is_empty());
    }

    #[test]
    fn agreed_charges_are_fast() {
        // every record in one cycle: comparing all pairs would take minutes
        let scans: Vec<_> = (0..300_000).map(|i| (0, i * 1000, 1)).collect();
        assert!(agreed_charges(&scans).iter().all(|&c| c == 1));
    }

    #[test]
    fn pb_wire_format() {
        // {10: 300, 20: {10: 1}}
        let b = [0x50, 0xAC, 0x02, 0xA2, 0x01, 0x02, 0x50, 0x01];
        let f = pb_fields(&b).unwrap();
        assert_eq!(pb_varints(&f, 10), vec![300]);
        let inner = pb_messages(&f, 20);
        assert_eq!(pb_varints(&pb_fields(inner[0]).unwrap(), 10), vec![1]);
        // wire type 1 (fixed64) is read, wire type 5 (fixed32) is not
        let f = pb_fields(&[0x51, 0, 0, 0, 0, 0, 0, 0xF0, 0x3F]).unwrap();
        assert!(matches!(f[0], (10, PbValue::Fixed64(x)) if f64::from_bits(x) == 1.0));
        assert!(pb_fields(&[0x55, 0, 0, 0, 0]).is_none());
        assert!(pb_fields(&[0x51, 0, 0]).is_none());
    }

    #[test]
    fn intensity_divisor_is_bounded() {
        fn field(number: u64, wire: u64, value: u64, content: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            for mut v in [number << 3 | wire, value] {
                while v >= 0x80 {
                    out.push(v as u8 | 0x80);
                    v >>= 7;
                }
                out.push(v as u8);
            }
            out.extend(content);
            out
        }
        let parse = |divisor: u64| {
            let event: Vec<u8> = [(30, 1), (80, 1), (90, 2), (140, divisor)]
                .iter()
                .flat_map(|&(n, v)| field(n, 0, v, &[]))
                .collect();
            let group = field(10, 2, event.len() as u64, &event);
            let mut b = b"CQTFLParameters\0".to_vec();
            b.resize(64, 0);
            b.extend(field(120, 2, group.len() as u64, &group));
            parse_mass_parameters(&b).map(|e| e[0])
        };
        // the largest divisor that leaves the largest raw intensity above 0
        let largest = MAX_INTENSITY_DIVISOR;
        let ev = parse(largest).unwrap();
        assert_eq!(LcdFile::scale(&ev, u64::from(u32::MAX)), 1);
        for divisor in [0, largest + 1, 1 << 63, u64::MAX] {
            let e = parse(divisor).expect_err("divisor out of range");
            assert!(e.to_string().contains("intensity divisor"), "{e}");
        }
    }

    #[test]
    fn optional_varint_of_another_kind_is_not_absent() {
        let read = |b: &[u8]| pb_optional_varint(&pb_fields(b).unwrap(), 20);
        assert_eq!(read(&[0x50, 1]), Ok(None));
        assert_eq!(read(&[0xA0, 0x01, 1]), Ok(Some(1)));
        // a length-delimited and a repeated field 20
        assert_eq!(read(&[0xA2, 0x01, 1, 1]), Err(()));
        assert_eq!(read(&[0xA0, 0x01, 1, 0xA0, 0x01, 1]), Err(()));
    }

    #[test]
    fn filetime_wall_clock() {
        let fp =
            b"<dwLowDateTime>1545337096</dwLowDateTime><dwHighDateTime>30630377</dwHighDateTime>";
        // 2017-11-20T10:21:42 (fixture)
        assert_eq!(parse_analysis_date(fp), Some(1_511_173_302));
        assert_eq!(
            parse_analysis_date(
                b"<dwLowDateTime>0</dwLowDateTime><dwHighDateTime>0</dwHighDateTime>"
            ),
            None
        );
        // a negative low half (MTBLS13204 QC_2_1_DDA_pos_P2_pos_047): 2024-02-16T09:51:03
        assert_eq!(
            parse_analysis_date(
                b"<dwLowDateTime>-1485319222</dwLowDateTime><dwHighDateTime>31088829</dwHighDateTime>"
            ),
            Some(1_708_077_063)
        );
    }

    #[test]
    fn system_name_from_utf16() {
        let s: Vec<u8> = "<GUD Type=\"SI\"><IN>LCMS</IN><IC>1</IC>"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(parse_system_name(&s).as_deref(), Some("LCMS"));
    }
}
