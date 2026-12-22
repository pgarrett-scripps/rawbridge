// What pwiz's vendor API (BAF2SQL through pwiz_aux CompassData) reports for a BAF acquisition,
// reconstructed on the open BAF decoder `sage-plus-baf` (a fork of OpenReadout
// `openreadout-bruker-tims`, MIT OR Apache-2.0; module `baf`, layout in its
// docs/formats/bruker-baf.md). No vendor binary or vendor API source was consulted; every rule
// below that is not a direct decoder value was observed against msconvert 3.0.26121 output on
// the pwiz corpus fixture CsI_Pos_0_G1_000003.d (apex FT-ICR) and on public acquisitions:
// maXis plus PXD078006, compact PXD073886, impact II PXD071586, maXis MTBLS7727, maXis 4G
// PXD013039, micrOTOF-Q II MTBLS2, solariX 2xR MTBLS14041 (docs/differences/reader-bruker-baf.md).

//! The catalog of one `analysis.baf` and the gates that keep output inside what an oracle
//! fixture verified.

use rawbridge_bruker::baf::baf::calibration::{Calibration, parse_payload};
use rawbridge_bruker::baf::baf::dataset::BafDataset;
use rawbridge_bruker::baf::baf::records::{
    AcquisitionHeader, TAG_ACQUISITION, TAG_LINES, TAG_PROFILE, TAG_SPECTRUM, TAG_SUMMARY,
    TAG_TRAILER, TAG_WRITER, cstr, parse_acquisition, parse_pointers, parse_summary, parse_trailer,
};
use rawbridge_bruker::baf::baf::spectrum::{
    GOLOMB_MARKER, PACKED_MARKER, parse_spectrum, variable,
};
use rawbridge_bruker::baf::common::source::Input;
use rawbridge_msdata::io::{Error, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The writer id of the FT-ICR BAF verified against oracle output (fixture CsI_Pos_0_G1_000003.d).
pub(crate) const VERIFIED_FTMS_WRITER: &str = "BCC4_3_72_0";
/// The instrument serial number the vendor API reports for that writer and an apex instrument.
/// Its source in the file is unknown (no field holds it); see the differences file.
pub(crate) const OBSERVED_FTMS_SERIAL: &str = "-1.3";
/// The writer id of the Q-TOF (maXis, impact, compact) BAFs verified against oracle output
/// (otofControl 4.0; PXD078006, PXD073886, PXD071586).
pub(crate) const VERIFIED_QTOF_WRITER: &str = "AIDA5.2.0.3";
/// The writer id of the maXis 4G BAF verified against oracle output (otofControl 3.2; PXD013039).
pub(crate) const MAXIS_4G_WRITER: &str = "AIDA4.7.374.0";
/// The writer id of the micrOTOF-Q II BAF verified against oracle output (micrOTOFcontrol 3.0;
/// MTBLS2).
pub(crate) const MICROTOF_Q_WRITER: &str = "BCC4_4_4_8";
/// The writer id of the solariX BAF verified against oracle output (ftmsControl 2.3; MTBLS14041).
pub(crate) const SOLARIX_WRITER: &str = "AIDA4.7.436.6";
/// Tag of the instrument record (serial number, instrument name, second number) that Q-TOF
/// writers put after the compressor record.
const TAG_INSTRUMENT: u32 = 0xBFA0_0024;
/// First bytes of the HyStar LC trace file `<name>.u2` beside analysis.baf. pwiz reads a BAF+U2
/// acquisition's spectra from the BAF only: msconvert 3.0.26121 writes no spectrum or
/// chromatogram from the `.u2`, whether it is the empty 7168-byte file (compact PXD073886,
/// impact II PXD071586, maXis MTBLS7727 and maXis 4G PXD013039) or a 14 MB UV trace (micrOTOF-Q
/// II MTBLS2). A `.u2` without this header fails closed.
pub(crate) const U2_MAGIC: &[u8] = b"#BFALCCHROM#";

/// The instrument string and writer id of the one FT-ICR MS/MS acquisition an oracle verified
/// (PXD048811).
const SOLARIX_MSMS_INSTRUMENT: &str = "solariX XR";
const SOLARIX_MSMS_WRITER: &str = "AIDA4.7.436.6";

/// Largest record read whole.
const MAX_RECORD: u64 = 1 << 30;

fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("[Reader_Bruker] Bruker BAF: {what}"))
}

fn malformed(what: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("[Reader_Bruker] Bruker BAF: {what}"))
}

fn decoder(e: rawbridge_bruker::baf::Error) -> Error {
    malformed(format!("the BAF decoder (sage-plus-baf) failed: {e}"))
}

/// One spectrum as the vendor API reports it (everything pwiz asks `MSSpectrum` for).
#[derive(Clone, Debug)]
pub(crate) struct BafSpectrum {
    /// Spectrum id in the file (1-based, consecutive; pwiz's `scan=` number).
    pub id: u32,
    pub ms_level: i32,
    /// Retention time in seconds.
    pub retention_time: f64,
    pub scan_range: (f64, f64),
    /// `true` positive, `false` negative.
    pub positive: bool,
    pub tic: f64,
    pub bpi: f64,
    /// Number of profile samples (`getProfileDataSize`), or of lines (`getLineDataSize`) for a
    /// spectrum without a profile.
    pub data_size: usize,
    /// No profile block: the vendor API returns the line (centroid) data.
    pub centroid: bool,
    /// What `getFragmentationData`/`getIsolationData` report for an MS2 spectrum.
    pub precursor: Option<BafPrecursor>,
}

/// The precursor of an MS2 spectrum as the vendor API reports it. Activation is always CID
/// (Q-TOF: `MSMS_FragmentationMode_Act` 0, other modes fail closed; solariX XR: as the vendor API
/// reports its MS/MS, ECD in the method included).
#[derive(Clone, Debug)]
pub(crate) struct BafPrecursor {
    /// The record's (float32) isolation m/z: both the selected ion and the isolation target.
    pub mz: f64,
    /// `Quadrupole_IsolationResolution_Act`, the isolation width.
    pub isolation_width: f64,
    /// `Collision_Energy_Act`.
    pub collision_energy: f64,
    /// `MSMS_PreCursorChargeState` (0: not determined).
    pub charge: i32,
}

/// pwiz vendor_api `InstrumentFamily` of the acquisitions this reader admits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// apex FT-ICR.
    Ftms,
    /// solariX FT-ICR.
    SolariX,
    /// maXis, impact and compact Q-TOFs (one CV series and component list in pwiz).
    MaxisImpactCompact,
    /// micrOTOF-Q Q-TOFs (micrOTOFcontrol).
    MicrOtofQ,
}

impl Family {
    /// FT-ICR (FT-ICR calibration, float32 profiles, MW_low/MW_high scan range).
    pub(crate) fn is_ft(self) -> bool {
        matches!(self, Family::Ftms | Family::SolariX)
    }
}

/// Writer ids, instrument-name prefixes (lowercase) and families of the BAF acquisitions an
/// oracle verified: apex CsI_Pos_0_G1_000003.d (pwiz corpus); maXis plus, compact and impact
/// II (otofControl 4.0: PXD078006, PXD073886, PXD071586) and maXis negative (MTBLS7727); maXis
/// 4G (otofControl 3.2: PXD013039); micrOTOF-Q II (micrOTOFcontrol 3.0: MTBLS2); solariX 2xR
/// (ftmsControl 2.3: MTBLS14041).
const VERIFIED_WRITERS: &[(&str, &[&str], Family)] = &[
    (VERIFIED_FTMS_WRITER, &["apex"], Family::Ftms),
    (
        VERIFIED_QTOF_WRITER,
        &["maxis", "impact", "compact"],
        Family::MaxisImpactCompact,
    ),
    (MAXIS_4G_WRITER, &["maxis"], Family::MaxisImpactCompact),
    (MICROTOF_Q_WRITER, &["micrOTOF-Q"], Family::MicrOtofQ),
    (SOLARIX_WRITER, &["solarix"], Family::SolariX),
];

/// Whether a packed profile whose first word is `marker` is verified for this family and
/// writer (the decoder reads both codings whatever wrote the file). Each pairing names the
/// fixture whose profiles matched pwiz; anything else fails closed.
pub(crate) fn packed_marker_verified(family: Family, writer: &str, marker: u32) -> bool {
    match (marker, family) {
        // 0xEE77: maXis plus PXD078006, compact PXD073886, impact II PXD071586
        // (otofControl 4.0) and maXis 4G PXD013039 (otofControl 3.2).
        (PACKED_MARKER, Family::MaxisImpactCompact) => {
            writer == VERIFIED_QTOF_WRITER || writer == MAXIS_4G_WRITER
        }
        // 0xBCA2: micrOTOF-Q II MTBLS2 (micrOTOFcontrol 3.0).
        (GOLOMB_MARKER, Family::MicrOtofQ) => writer == MICROTOF_Q_WRITER,
        _ => false,
    }
}

/// The polarity of scan-type code `code` (`true` positive), when it is verified for this
/// family and writer (and, for the solariX, the exact instrument string).
pub(crate) fn polarity_verified(
    family: Family,
    writer: &str,
    instrument: &str,
    code: u8,
) -> Option<bool> {
    match (code, family) {
        // Positive: apex CsI_Pos_0_G1_000003.d.
        (0, Family::Ftms) => (writer == VERIFIED_FTMS_WRITER).then_some(true),
        // Positive: PXD078006, PXD073886, PXD071586 (otofControl 4.0), PXD013039 (3.2).
        (0, Family::MaxisImpactCompact) => {
            (writer == VERIFIED_QTOF_WRITER || writer == MAXIS_4G_WRITER).then_some(true)
        }
        // Positive: micrOTOF-Q II MTBLS2.
        (0, Family::MicrOtofQ) => (writer == MICROTOF_Q_WRITER).then_some(true),
        // Negative: maXis MTBLS7727 (otofControl 4.0).
        (1, Family::MaxisImpactCompact) => (writer == VERIFIED_QTOF_WRITER).then_some(false),
        // Negative: solariX 2xR MTBLS14041 (ftmsControl 2.3).
        (1, Family::SolariX) => {
            (writer == SOLARIX_WRITER && instrument == "solariX 2xR").then_some(false)
        }
        // Positive: solariX XR PXD048811 (ftmsControl 2.3, LC MS/MS).
        (0, Family::SolariX) => {
            (writer == SOLARIX_WRITER && instrument == SOLARIX_MSMS_INSTRUMENT).then_some(true)
        }
        _ => None,
    }
}

/// Whether a spectrum with neither a profile nor a line block is verified for this family and
/// writer: the vendor API then reports an empty line spectrum, no scan range, TIC and base
/// peak 0.
pub(crate) fn empty_spectrum_verified(family: Family, writer: &str) -> bool {
    // maXis 4G PXD013039 (otofControl 3.2): its first 135 spectra.
    family == Family::MaxisImpactCompact && writer == MAXIS_4G_WRITER
}

/// pwiz vendor_api `InstrumentSource` values observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IonSource {
    /// `Source_Type`/`SourceType` 1.
    Esi,
    /// `Source_Type` 11 (the compact of PXD073886; BAF2SQL's InstrumentSourceType 11).
    NanoEsi,
}

/// pwiz `CompassData` for one BAF acquisition.
pub(crate) struct BafData {
    pub spectra: Vec<BafSpectrum>,
    /// Acquisition software name (string 4 of the header's string table).
    pub acquisition_software: String,
    /// Its version (string 5).
    pub acquisition_software_version: String,
    /// `getAnalysisDateTime`, already as pwiz writes it.
    pub start_time_stamp: String,
    pub family: Family,
    pub source: IonSource,
    /// `getInstrumentSerialNumber`.
    pub serial_number: String,
    /// File name of the empty `<name>.u2` of a BAF+U2 acquisition.
    pub u2_name: Option<String>,
    dataset: Mutex<BafDataset>,
}

fn read_at(file: &mut File, path: &Path, at: u64, n: u64) -> Result<Vec<u8>> {
    let len = usize::try_from(n).map_err(|_| malformed("record too large"))?;
    let mut buf = vec![0u8; len];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut buf).map_err(|e| {
        malformed(format!(
            "{}: cannot read {n} bytes at offset {at}: {e}",
            path.display()
        ))
    })?;
    Ok(buf)
}

fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().expect("4 bytes")))
}

/// (length, tag) of the record at `at`.
fn record_head(file: &mut File, path: &Path, at: u64, file_len: u64) -> Result<(u64, u32)> {
    let h = read_at(file, path, at, 8)?;
    let len = u64::from(le_u32(&h, 0).unwrap_or(0));
    let tag = le_u32(&h, 4).unwrap_or(0);
    if len < 8 || at.saturating_add(len) > file_len || tag & 0xFFFF_0000 != 0xBFA0_0000 {
        return Err(malformed(format!(
            "offset {at} is not a BAF record (length {len}, tag {tag:#010x})"
        )));
    }
    if len > MAX_RECORD {
        return Err(malformed(format!("record of {len} bytes at offset {at}")));
    }
    Ok((len, tag))
}

fn read_record(file: &mut File, path: &Path, at: u64, file_len: u64) -> Result<(u32, Vec<u8>)> {
    let (len, tag) = record_head(file, path, at, file_len)?;
    Ok((tag, read_at(file, path, at, len)?))
}

/// `encode_xml_datetime(getAnalysisDateTime())`: the vendor API reports the local acquisition
/// time (UTC plus the recorded offset); pwiz writes it truncated to seconds and marked `Z`.
/// Observed on CsI_Pos_0_G1_000003.d: UTC 2008-11-04T16:55:29.157, offset -360 min ->
/// `2008-11-04T10:55:29Z`.
pub(crate) fn local_time_stamp(utc: &str, offset_minutes: i16) -> Option<String> {
    let num = |a: usize, b: usize| utc.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let secs = days_from_civil(y, mo, d) * 86_400
        + h * 3600
        + mi * 60
        + s
        + i64::from(offset_minutes) * 60;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    Some(format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    ))
}

// Howard Hinnant's civil calendar algorithms (public domain).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The vendor API's scan-range bound from an FT-ICR acquisition variable (`MW_low`, `MW_high`):
/// rounded to the nearest whole m/z. Observed: `MW_low` 346.5081143496826 -> 347.0 (apex CsI),
/// 100.35360432809158 -> 100.0 (solariX XR PXD048811), whole values as stored. A fraction of
/// exactly one half, where the rounding direction is unverified, fails closed.
pub(crate) fn scan_bound(name: &str, v: f64) -> Result<f64> {
    if !v.is_finite() || v <= 0.0 {
        return Err(unsupported(format!(
            "scan range variable {name} = {v} is not a positive m/z; the reported scan window is unverified"
        )));
    }
    let frac = v - v.floor();
    if frac == 0.5 {
        return Err(unsupported(format!(
            "scan range variable {name} = {v}: a fraction of exactly one half is unverified (the vendor API rounds 346.508 up and 100.354 down)"
        )));
    }
    Ok(v.round())
}

/// Where the ion source of an acquisition comes from.
#[derive(Clone, Copy)]
enum SourceRule {
    /// apex: the `SourceType` variable of every spectrum (must be 1, ESI).
    FtmsSource(u16),
    /// Q-TOF: `Source_Type` of the segment variable lists.
    QtofSource(IonSource),
}
use SourceRule::{FtmsSource, QtofSource};

/// `getInstrumentSerialNumber` of a Q-TOF: the instrument record holds three strings, a
/// number, the instrument name and a second number; the vendor API reports
/// `"<first>.<third>"`. Observed: "1822843", "maXis plus", "20208" -> "1822843.20208";
/// "8255754", "compact", "20128" -> "8255754.20128"; "1825265", "impact II", "10020" ->
/// "1825265.10020".
pub(crate) fn qtof_serial(rec: &[u8], instrument: &str) -> Result<String> {
    let body = rec.get(40..).unwrap_or(&[]);
    let parts: Vec<&[u8]> = body.split(|&b| b == 0).collect();
    let text = |p: &[u8]| std::str::from_utf8(p).ok().map(str::to_string);
    let (Some(a), Some(name), Some(c)) = (
        parts.first().and_then(|p| text(p)),
        parts.get(1).and_then(|p| text(p)),
        parts.get(2).and_then(|p| text(p)),
    ) else {
        return Err(unsupported("the instrument record is not three strings"));
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if name != instrument || !digits(&a) || !digits(&c) {
        return Err(unsupported(format!(
            "the instrument record holds {a:?}, {name:?}, {c:?} for instrument {instrument:?}; only two numbers around the instrument name are verified"
        )));
    }
    Ok(format!("{a}.{c}"))
}

/// `getInstrumentSerialNumber` of a solariX: its instrument record holds a number, "FTMS" and
/// `"<number>.<digits>"`; the vendor API reports the third string. Observed: "1272500",
/// "FTMS", "1272500.00192" -> "1272500.00192" (solariX 2xR, MTBLS14041).
pub(crate) fn solarix_serial(rec: &[u8]) -> Result<String> {
    let body = rec.get(40..).unwrap_or(&[]);
    let parts: Vec<&str> = body
        .split(|&b| b == 0)
        .map(|p| std::str::from_utf8(p).unwrap_or("\u{fffd}"))
        .collect();
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    match parts.as_slice() {
        [a, "FTMS", c, ..]
            if digits(a)
                && c.strip_prefix(a)
                    .and_then(|r| r.strip_prefix('.'))
                    .is_some_and(digits) =>
        {
            Ok((*c).to_string())
        }
        _ => Err(unsupported(format!(
            "the instrument record holds {:?}; only a number, \"FTMS\" and \"<number>.<digits>\" are verified for solariX acquisitions",
            parts.iter().take(3).collect::<Vec<_>>()
        ))),
    }
}

/// `getInstrumentSource` of a Q-TOF from `Source_Type` in the segment variable lists (the
/// decoder's vendor metadata): 1 is ESI (maXis plus PXD078006, impact II PXD071586, maXis
/// MTBLS7727, micrOTOF-Q II MTBLS2), 9 is nano-ESI (maXis 4G PXD013039), 11 is
/// nano-ESI (compact PXD073886). Other values, or lists that disagree, fail closed.
pub(crate) fn qtof_source(meta: &serde_json::Value) -> Result<IonSource> {
    let mut values = Vec::new();
    for seg in meta["segments"].as_array().into_iter().flatten() {
        for list in seg["lists"].as_array().into_iter().flatten() {
            if let Some(v) = list["values"]["Source_Type"].as_f64() {
                values.push(v);
            }
        }
    }
    values.dedup();
    match values.as_slice() {
        [v] if *v == 1.0 => Ok(IonSource::Esi),
        [v] if *v == 11.0 || *v == 9.0 => Ok(IonSource::NanoEsi),
        other => Err(unsupported(format!(
            "Source_Type {other:?}; only one value, 1 (ESI), 9 or 11 (nano-ESI), is verified"
        ))),
    }
}

impl BafData {
    /// Open `analysis.baf` in `dir` and check that everything pwiz would report lies inside
    /// what an oracle fixture verified.
    pub(crate) fn open(dir: &Path) -> Result<BafData> {
        let baf = find_ci(dir, "analysis.baf")
            .ok_or_else(|| malformed(format!("{} holds no analysis.baf", dir.display())))?;
        if find_ci(dir, "chromatography-data.sqlite").is_some() {
            return Err(unsupported(
                "chromatography-data.sqlite traces of BAF acquisitions are unverified",
            ));
        }
        let mut file = File::open(&baf)?;
        let len = file.metadata()?.len();

        // Leading records: the pointer record, then the writer, the instrument record (Q-TOF
        // writers) and the acquisition header.
        let (tag, first) = read_record(&mut file, &baf, 0, len)?;
        let pointers = (tag == 0xBFA0_0009)
            .then(|| parse_pointers(&first))
            .flatten()
            .ok_or_else(|| malformed("the first record is not the BAF pointer record"))?;
        if pointers.trailer == 0 || pointers.trailer >= len {
            return Err(unsupported(
                "no trailer index (an acquisition that did not finish?); reading such files is unverified",
            ));
        }
        let mut writer = String::new();
        let mut instrument_record = None;
        let mut acquisition = None;
        let mut at = first.len() as u64;
        while at < len && acquisition.is_none() {
            let (rlen, tag) = record_head(&mut file, &baf, at, len)?;
            if tag == TAG_WRITER {
                let r = read_at(&mut file, &baf, at, rlen)?;
                writer = cstr(&r, 8, 40);
            } else if tag == TAG_INSTRUMENT {
                instrument_record = Some(read_at(&mut file, &baf, at, rlen)?);
            } else if tag == TAG_ACQUISITION {
                acquisition = Some(read_at(&mut file, &baf, at, rlen)?);
            }
            at += rlen;
        }
        let acquisition = acquisition.ok_or_else(|| malformed("no acquisition header record"))?;
        let header: AcquisitionHeader = parse_acquisition(&acquisition).map_err(decoder)?;
        let strings = header.strings.clone();
        let string = |k: usize| strings.get(k).cloned().unwrap_or_default();
        let instrument = string(1);

        // Metadata gate: the vendor API's instrument family, description and serial number come
        // from places the open decoder does not read, so they are reconstructed only for the
        // writers and instruments an oracle verified.
        let lower = instrument.to_ascii_lowercase();
        let Some(family) = VERIFIED_WRITERS.iter().find_map(|(w, prefixes, f)| {
            (writer == *w
                && prefixes
                    .iter()
                    .any(|p| lower.starts_with(&p.to_ascii_lowercase())))
            .then_some(*f)
        }) else {
            let known: Vec<String> = VERIFIED_WRITERS
                .iter()
                .map(|(w, p, _)| format!("{} by {w}", p.join("/")))
                .collect();
            return Err(unsupported(format!(
                "only these instruments and writers are verified: {}; this acquisition was written by {writer:?} on instrument {instrument:?}, for which the vendor API's instrument family, description and serial number are unknown",
                known.join(", ")
            )));
        };
        let (serial_number, source) = match family {
            Family::Ftms => {
                if find_ci(dir, "Calibrator.ami").is_some() {
                    return Err(unsupported(
                        "a recalibration (Calibrator.ami) is present; whether the vendor API applies it to FT-ICR m/z is unverified",
                    ));
                }
                let id = header.variable_id("SourceType").ok_or_else(|| {
                    unsupported("no SourceType variable: the ion source is unknown")
                })?;
                (OBSERVED_FTMS_SERIAL.to_string(), FtmsSource(id))
            }
            Family::SolariX => {
                if find_ci(dir, "Calibrator.ami").is_some() {
                    return Err(unsupported(
                        "a recalibration (Calibrator.ami) is present; whether the vendor API applies it to FT-ICR m/z is unverified",
                    ));
                }
                let rec = instrument_record.ok_or_else(|| {
                    unsupported("no instrument record (serial number): the vendor API's serial number is unknown")
                })?;
                let id = header.variable_id("API_SourceType").ok_or_else(|| {
                    unsupported("no API_SourceType variable: the ion source is unknown")
                })?;
                (solarix_serial(&rec)?, FtmsSource(id))
            }
            Family::MaxisImpactCompact | Family::MicrOtofQ => {
                let rec = instrument_record.ok_or_else(|| {
                    unsupported("no instrument record (serial number): the vendor API's serial number is unknown")
                })?;
                let serial = qtof_serial(&rec, &instrument)?;
                let dataset = BafDataset::open(&Input::local(dir)).map_err(decoder)?;
                let source = qtof_source(&dataset.vendor_metadata().map_err(decoder)?)?;
                (serial, QtofSource(source))
            }
        };

        let (started, offset) = header
            .started_utc
            .clone()
            .ok_or_else(|| unsupported("no acquisition date in the header"))?;
        let start_time_stamp = local_time_stamp(&started, offset)
            .ok_or_else(|| malformed(format!("acquisition date {started:?}")))?;

        // Record offsets from the trailer index.
        let (tag, trailer) = read_record(&mut file, &baf, pointers.trailer, len)?;
        if tag != TAG_TRAILER {
            return Err(unsupported(
                "the pointer record does not lead to a trailer index; reading such files is unverified",
            ));
        }
        let mut spectra_at: BTreeMap<u32, u64> = BTreeMap::new();
        let mut profiles_at: BTreeMap<u32, u64> = BTreeMap::new();
        let mut lines_at: BTreeMap<u32, u64> = BTreeMap::new();
        for (id, off) in parse_trailer(&trailer) {
            // Skipping an entry would lose its spectrum, or turn a profile into centroids.
            let t = (off.saturating_add(8) <= len)
                .then(|| record_head(&mut file, &baf, off, len).ok())
                .flatten()
                .map(|(_, t)| t)
                .ok_or_else(|| {
                    malformed(format!(
                        "the trailer index leads to no record at offset {off} (id {id})"
                    ))
                })?;
            let at = match t {
                TAG_SPECTRUM => &mut spectra_at,
                TAG_PROFILE => &mut profiles_at,
                TAG_LINES => &mut lines_at,
                _ => continue,
            };
            if at.insert(id, off).is_some() {
                return Err(malformed(format!(
                    "the trailer index names two records {t:#010x} for id {id}"
                )));
            }
        }
        let (tag, summary) = read_record(&mut file, &baf, pointers.summary, len)?;
        if tag != TAG_SUMMARY {
            return Err(unsupported(
                "no summary table: TIC and base peak intensity are unknown",
            ));
        }
        let summary: BTreeMap<u32, _> = parse_summary(&summary)
            .map_err(decoder)?
            .into_iter()
            .map(|e| (e.id, e))
            .collect();
        if summary.len() != spectra_at.len() {
            return Err(malformed(format!(
                "the trailer index holds {} spectra, the summary table {}",
                spectra_at.len(),
                summary.len()
            )));
        }

        // The decoder's scan window (Mode_ScanBegin/Mode_ScanEnd of TOF segments,
        // MW_low/MW_high of FT-ICR acquisitions).
        let mut dataset = BafDataset::open(&Input::local(dir)).map_err(decoder)?;
        let mut windows: BTreeMap<u64, Option<[f64; 2]>> = BTreeMap::new();
        dataset
            .visit_scan_headers(0, 0, &mut |h| {
                windows.insert(h.scan_number, h.scan_window_mz);
                true
            })
            .map_err(decoder)?;
        // Before anything is written: every spectrum's m/z calibration is known.
        dataset
            .check_calibrations()
            .map_err(|e| unsupported(format!("m/z calibration: {e}")))?;
        let var = |name: &str| header.variable_id(name);
        let msms_vars = [
            var("Quadrupole_IsolationResolution_Act"),
            var("Collision_Energy_Act"),
            var("MSMS_PreCursorChargeState"),
            var("MSMS_FragmentationMode_Act"),
        ];
        let mut spectra = Vec::with_capacity(spectra_at.len());
        for (n, (&id, &off)) in spectra_at.iter().enumerate() {
            // pwiz numbers spectra 1..N (`scan=` ids); the vendor API's numbering of files
            // whose ids are not 1..N is unverified.
            if id as usize != n + 1 {
                return Err(unsupported(format!(
                    "spectrum ids are not 1..N (position {} holds id {id}); the vendor API's numbering of such files is unverified",
                    n + 1
                )));
            }
            let (_, rec) = read_record(&mut file, &baf, off, len)?;
            let s = parse_spectrum(&rec).map_err(decoder)?;
            if s.id != id {
                return Err(malformed(format!(
                    "the trailer index names spectrum {id} at offset {off}, the record says {}",
                    s.id
                )));
            }
            let calibration = s.calibration.as_deref().map(parse_payload);
            match (family, calibration) {
                (f, Some(Ok(Calibration::Ft(_)))) if f.is_ft() => {}
                (f, Some(Ok(Calibration::Tof(t)))) if !f.is_ft() && matches!(t.kind, 3 | 10) => {}
                (_, Some(Ok(c))) => {
                    return Err(unsupported(format!(
                        "spectrum {id} has a {} calibration; only FT-ICR calibrations of apex and solariX acquisitions and time-of-flight kinds 3 and 10 of Q-TOF acquisitions are verified",
                        c.name()
                    )));
                }
                (_, Some(Err(e))) => {
                    return Err(unsupported(format!(
                        "spectrum {id}: calibration not readable by the open decoder ({e})"
                    )));
                }
                (_, None) => return Err(unsupported(format!("spectrum {id} has no calibration"))),
            }
            // Block flags: 3 profile and lines, 2 lines, 0 neither (every fixture).
            let blocks = match (profiles_at.contains_key(&id), lines_at.contains_key(&id)) {
                (true, true) => Some(3),
                (false, true) => Some(2),
                (false, false) => Some(0),
                (true, false) => None,
            };
            if blocks != Some(s.flags) {
                return Err(malformed(format!(
                    "spectrum {id} has block flags {}, which disagree with the blocks the trailer index names",
                    s.flags
                )));
            }
            // The MS level is the number of precursors plus one; on Q-TOFs only full scans (mode
            // 0) and MS/MS with a precursor (mode 2) were verified, not broad-band CID.
            let mode = s.scan_type[2];
            if !family.is_ft() && !matches!((mode, s.precursors.len()), (0, 0) | (2, 1..)) {
                return Err(unsupported(format!(
                    "spectrum {id} has scan mode {mode} with {} precursors; only full scans (0) and MS/MS (2) are verified",
                    s.precursors.len()
                )));
            }
            let Some(positive) = polarity_verified(family, &writer, &instrument, s.scan_type[0])
            else {
                return Err(unsupported(format!(
                    "spectrum {id} has polarity code {}; only the polarities an oracle fixture verified for {family:?} acquisitions written by {writer:?} are read",
                    s.scan_type[0]
                )));
            };
            if family == Family::Ftms && s.rt_ms != 0 {
                return Err(unsupported(format!(
                    "spectrum {id} has retention time {} ms; only FT-ICR spectra at retention time 0 are verified (the vendor API's time for others is unverified)",
                    s.rt_ms
                )));
            }
            if let FtmsSource(source_type) = source {
                let v = variable(&s.variables, &header.variables, Some(source_type));
                if v != Some(1.0) {
                    return Err(unsupported(format!(
                        "spectrum {id} has SourceType {v:?}; only 1 (ESI) is verified"
                    )));
                }
            }
            let precursor = match s.precursors.len() {
                0 => None,
                1 if family == Family::MaxisImpactCompact => {
                    let get = |k: usize| variable(&s.variables, &header.variables, msms_vars[k]);
                    let mode = get(3);
                    if mode != Some(0.0) {
                        return Err(unsupported(format!(
                            "spectrum {id} has MSMS_FragmentationMode_Act {mode:?}; only 0 (CID) is verified"
                        )));
                    }
                    let (Some(width), Some(ce), Some(charge)) = (get(0), get(1), get(2)) else {
                        return Err(unsupported(format!(
                            "spectrum {id} lacks Quadrupole_IsolationResolution_Act, Collision_Energy_Act or MSMS_PreCursorChargeState: its isolation window, collision energy or charge is unknown"
                        )));
                    };
                    if width.is_nan()
                        || width <= 0.0
                        || charge < 0.0
                        || charge.fract() != 0.0
                        || charge > 1e6
                    {
                        return Err(unsupported(format!(
                            "spectrum {id}: isolation width {width} or charge {charge} outside what an oracle verified"
                        )));
                    }
                    Some(BafPrecursor {
                        mz: f64::from(s.precursors[0]),
                        isolation_width: width,
                        collision_energy: ce,
                        charge: charge as i32,
                    })
                }
                // solariX XR MS/MS (PXD048811: ftmsControl 2.3, positive, ECD switched on in
                // the method): the vendor API reports the record's m/z as selected ion and
                // isolation target, CID, and no isolation width, collision energy or charge.
                1 if family == Family::SolariX
                    && instrument == SOLARIX_MSMS_INSTRUMENT
                    && writer == SOLARIX_MSMS_WRITER
                    && positive =>
                {
                    let mz = f64::from(s.precursors[0]);
                    if !mz.is_finite() || mz <= 0.0 {
                        return Err(unsupported(format!(
                            "spectrum {id}: precursor m/z {mz} is not a positive number"
                        )));
                    }
                    Some(BafPrecursor {
                        mz,
                        isolation_width: 0.0,
                        collision_energy: 0.0,
                        charge: 0,
                    })
                }
                k => {
                    return Err(unsupported(format!(
                        "spectrum {id} is MS{}; only MS2 spectra of maXis/impact/compact acquisitions and positive MS2 of {SOLARIX_MSMS_INSTRUMENT} acquisitions written by {SOLARIX_MSMS_WRITER} are verified (precursors, isolation and activation of other BAF MS/MS spectra are unverified)",
                        k + 1
                    )));
                }
            };
            // Data: the profile when there is one (float32 verified on the apex fixture, the
            // packed coding on the Q-TOFs), else the line (centroid) data (Q-TOFs only).
            let (data_size, centroid) = if let Some(&poff) = profiles_at.get(&id) {
                let h = read_at(&mut file, &baf, poff, 28)?;
                let coding = h.get(20..24).unwrap_or(&[]);
                let size = match coding {
                    [0x09, 0x04, 0xFF, 0x00] if family.is_ft() => {
                        le_u32(&h, 24).unwrap_or(0) as usize
                    }
                    [_, 0x01, c, _] if !family.is_ft() && *c != 9 => {
                        let hdr = u64::from(le_u32(&h, 8).unwrap_or(0));
                        let p = read_at(&mut file, &baf, poff + hdr, 8)?;
                        let marker = le_u32(&p, 0).unwrap_or(0);
                        if !packed_marker_verified(family, &writer, marker) {
                            return Err(unsupported(format!(
                                "spectrum {id}: packed profile marker {marker:#x}; this coding is unverified for {family:?} acquisitions written by {writer:?}"
                            )));
                        }
                        le_u32(&p, 4).unwrap_or(0) as usize
                    }
                    _ => {
                        return Err(unsupported(format!(
                            "spectrum {id}: profile coding {coding:02x?}; only float32 profiles (09 04 ff 00) of FT-ICR acquisitions and the packed coding of Q-TOF acquisitions are verified"
                        )));
                    }
                };
                if size == 0 {
                    return Err(unsupported(format!(
                        "spectrum {id}: empty profile (the vendor API then returns line data, which is unverified for this case)"
                    )));
                }
                (size, false)
            } else if !family.is_ft()
                && let Some(&loff) = lines_at.get(&id)
            {
                // Element code 3 on otofControl 4.0 Q-TOFs, 1 on the micrOTOF-Q II (MTBLS2).
                let h = read_at(&mut file, &baf, loff, 28)?;
                let code = le_u32(&h, 20);
                let verified = match family {
                    Family::MicrOtofQ => code == Some(1),
                    _ => code == Some(3),
                };
                if !verified {
                    return Err(unsupported(format!(
                        "spectrum {id}: line block element code {code:?}; only code 3 of otofControl 4.0 Q-TOFs and code 1 of the micrOTOF-Q II are verified"
                    )));
                }
                (le_u32(&h, 24).unwrap_or(0) as usize, true)
            } else if !lines_at.contains_key(&id) && empty_spectrum_verified(family, &writer) {
                // Neither block (the first 135 spectra of the maXis 4G PXD013039): the vendor
                // API reports an empty line spectrum with no scan range.
                (0, true)
            } else if lines_at.contains_key(&id) {
                return Err(unsupported(format!(
                    "spectrum {id} has no profile block; line-only spectra are verified only for Q-TOF acquisitions"
                )));
            } else {
                return Err(unsupported(format!(
                    "spectrum {id} has neither a profile nor a line block; such spectra are verified only for maXis 4G acquisitions written by {MAXIS_4G_WRITER} (PXD013039)"
                )));
            };
            let sm = summary.get(&id).ok_or_else(|| {
                unsupported(format!(
                    "spectrum {id} has no summary-table entry: its TIC and base peak intensity are unknown"
                ))
            })?;
            let (low_name, high_name) = if family.is_ft() {
                ("MW_low", "MW_high")
            } else {
                ("Mode_ScanBegin", "Mode_ScanEnd")
            };
            // Only a spectrum without any data block lacks a scan range (an empty line block
            // keeps it: 14 compact PXD073886 spectra).
            let no_block = !profiles_at.contains_key(&id) && !lines_at.contains_key(&id);
            let scan_range = if no_block {
                (0.0, 0.0)
            } else {
                let Some(Some([low, high])) = windows.get(&u64::from(id)).copied() else {
                    return Err(unsupported(format!(
                        "spectrum {id} lacks a scan range (Mode_ScanBegin/Mode_ScanEnd or MW_low/MW_high): the scan window is unknown"
                    )));
                };
                // Q-TOF bounds were whole in every fixture: a fractional one stays unverified.
                if !family.is_ft() && (low.fract() != 0.0 || high.fract() != 0.0) {
                    return Err(unsupported(format!(
                        "spectrum {id}: scan range {low}-{high} is not whole; only whole Q-TOF scan ranges are verified"
                    )));
                }
                (scan_bound(low_name, low)?, scan_bound(high_name, high)?)
            };
            spectra.push(BafSpectrum {
                id,
                ms_level: 1 + i32::from(precursor.is_some()),
                retention_time: f64::from(s.rt_ms) / 1000.0,
                scan_range,
                positive,
                // A spectrum without data blocks has TIC and base peak 0 in the vendor API's
                // chromatograms (maXis 4G PXD013039), whatever its summary entry holds.
                tic: if no_block {
                    0.0
                } else {
                    f64::from(sm.stats[4])
                },
                bpi: if no_block {
                    0.0
                } else {
                    f64::from(sm.stats[3])
                },
                data_size,
                centroid,
                precursor,
            });
        }

        // BAF+U2: the `.u2` is named in the source files only; its traces are not reported.
        let u2_name = match dir.file_name().map(|n| Path::new(n).with_extension("u2")) {
            Some(n) if dir.join(&n).exists() => {
                let mut head = [0u8; 12];
                let ok = File::open(dir.join(&n))
                    .and_then(|mut f| f.read_exact(&mut head))
                    .is_ok();
                if !ok || head != U2_MAGIC {
                    return Err(unsupported(format!(
                        "{} does not start with the HyStar trace header #BFALCCHROM#; only HyStar trace files are verified beside a BAF",
                        n.display()
                    )));
                }
                Some(n.to_string_lossy().into_owned())
            }
            _ => None,
        };

        Ok(BafData {
            spectra,
            acquisition_software: string(3),
            acquisition_software_version: string(4),
            start_time_stamp,
            family,
            source: match source {
                FtmsSource(_) => IonSource::Esi,
                QtofSource(s) => s,
            },
            serial_number,
            u2_name,
            dataset: Mutex::new(dataset),
        })
    }

    /// `getProfileData`, or `getLineData` for a spectrum without a profile: m/z and
    /// intensities of spectrum `index` (0-based).
    pub(crate) fn data(&self, index: usize) -> Result<(Vec<f64>, Vec<f64>)> {
        let want = &self.spectra[index];
        if want.data_size == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut ds = self
            .dataset
            .lock()
            .map_err(|_| malformed("decoder lock poisoned"))?;
        let sp = ds.read_spectrum(0, index as u64).map_err(decoder)?;
        if sp.scan_number != u64::from(want.id) || sp.centroided != want.centroid {
            return Err(malformed(format!(
                "the decoder returned spectrum {} ({}) for id {}",
                sp.scan_number,
                if sp.centroided { "centroid" } else { "profile" },
                want.id
            )));
        }
        if sp.mz.len() != want.data_size {
            return Err(malformed(format!(
                "spectrum {}: the block declares {} points, the decoder returned {}",
                want.id,
                want.data_size,
                sp.mz.len()
            )));
        }
        Ok((sp.mz, sp.intensity.into_iter().map(f64::from).collect()))
    }
}

/// `dir/name`, matching the name case-insensitively.
pub(crate) fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_applies_offset() {
        assert_eq!(
            local_time_stamp("2008-11-04T16:55:29.157", -360).as_deref(),
            Some("2008-11-04T10:55:29Z")
        );
        assert_eq!(
            local_time_stamp("2008-01-01T02:00:00.000", -180).as_deref(),
            Some("2007-12-31T23:00:00Z")
        );
        assert_eq!(
            local_time_stamp("2024-02-28T23:30:00.000", 60).as_deref(),
            Some("2024-02-29T00:30:00Z")
        );
        assert_eq!(local_time_stamp("bad", 0), None);
    }

    fn instrument_record(strings: &[&str]) -> Vec<u8> {
        let mut r = vec![0u8; 40];
        for t in strings {
            r.extend(t.as_bytes());
            r.push(0);
        }
        r
    }

    #[test]
    fn qtof_serial_is_first_dot_third() {
        for (a, name, c, want) in [
            ("1822843", "maXis plus", "20208", "1822843.20208"),
            ("8255754", "compact", "20128", "8255754.20128"),
            ("1825265", "impact II", "10020", "1825265.10020"),
        ] {
            let r = instrument_record(&[a, name, c]);
            assert_eq!(qtof_serial(&r, name).unwrap(), want);
        }
        // the record names another instrument, or holds no numbers: fail closed
        let r = instrument_record(&["1822843", "maXis plus", "20208"]);
        assert!(qtof_serial(&r, "compact").is_err());
        let r = instrument_record(&["", "compact", "20128"]);
        assert!(qtof_serial(&r, "compact").is_err());
        assert!(qtof_serial(&[0u8; 20], "compact").is_err());
    }

    #[test]
    fn qtof_source_from_segment_lists() {
        let meta = |vals: &[f64]| serde_json::json!({"segments": [{"lists": vals.iter().map(|v| serde_json::json!({"values": {"Source_Type": v}})).collect::<Vec<_>>()}]});
        assert_eq!(qtof_source(&meta(&[1.0])).unwrap(), IonSource::Esi);
        assert_eq!(
            qtof_source(&meta(&[11.0, 11.0])).unwrap(),
            IonSource::NanoEsi
        );
        assert_eq!(qtof_source(&meta(&[9.0])).unwrap(), IonSource::NanoEsi);
        assert!(qtof_source(&meta(&[2.0])).is_err());
        assert!(qtof_source(&meta(&[1.0, 11.0])).is_err());
        assert!(qtof_source(&meta(&[])).is_err());
    }

    #[test]
    fn solarix_serial_is_the_third_string() {
        let r = instrument_record(&["1272500", "FTMS", "1272500.00192"]);
        assert_eq!(solarix_serial(&r).unwrap(), "1272500.00192");
        // the third string does not extend the first, or the second is not FTMS: fail closed
        let r = instrument_record(&["1272500", "FTMS", "1272501.00192"]);
        assert!(solarix_serial(&r).is_err());
        let r = instrument_record(&["1272500", "solariX", "1272500.00192"]);
        assert!(solarix_serial(&r).is_err());
        assert!(solarix_serial(&[0u8; 20]).is_err());
    }

    #[test]
    fn verified_writers_name_families() {
        let family = |w: &str, i: &str| {
            let l = i.to_ascii_lowercase();
            VERIFIED_WRITERS.iter().find_map(|(vw, p, f)| {
                (*vw == w && p.iter().any(|p| l.starts_with(&p.to_ascii_lowercase()))).then_some(*f)
            })
        };
        assert_eq!(
            family("AIDA4.7.374.0", "maXis"),
            Some(Family::MaxisImpactCompact)
        );
        assert_eq!(
            family("BCC4_4_4_8", "micrOTOF-Q II"),
            Some(Family::MicrOtofQ)
        );
        assert_eq!(
            family("AIDA4.7.436.6", "solariX 2xR"),
            Some(Family::SolariX)
        );
        assert_eq!(family("AIDA4.7.436.6", "maXis"), None);
        assert_eq!(family("BCC4_4_4_8", "micrOTOF"), None);
    }

    /// Each packed coding is read only for the family and writer whose fixture verified it:
    /// 0xEE77 on otofControl 4.0 (PXD078006, PXD073886, PXD071586) and 3.2 (PXD013039)
    /// maXis/impact/compact acquisitions, 0xBCA2 on the micrOTOF-Q II (MTBLS2).
    #[test]
    fn packed_markers_follow_their_fixtures() {
        use Family::*;
        assert!(packed_marker_verified(
            MaxisImpactCompact,
            VERIFIED_QTOF_WRITER,
            PACKED_MARKER
        ));
        assert!(packed_marker_verified(
            MaxisImpactCompact,
            MAXIS_4G_WRITER,
            PACKED_MARKER
        ));
        assert!(packed_marker_verified(
            MicrOtofQ,
            MICROTOF_Q_WRITER,
            GOLOMB_MARKER
        ));
        assert!(!packed_marker_verified(
            MaxisImpactCompact,
            VERIFIED_QTOF_WRITER,
            GOLOMB_MARKER
        ));
        assert!(!packed_marker_verified(
            MaxisImpactCompact,
            MAXIS_4G_WRITER,
            GOLOMB_MARKER
        ));
        assert!(!packed_marker_verified(
            MicrOtofQ,
            MICROTOF_Q_WRITER,
            PACKED_MARKER
        ));
        assert!(!packed_marker_verified(
            MaxisImpactCompact,
            VERIFIED_QTOF_WRITER,
            0x1234
        ));
        assert!(!packed_marker_verified(
            Ftms,
            VERIFIED_FTMS_WRITER,
            PACKED_MARKER
        ));
        assert!(!packed_marker_verified(
            SolariX,
            SOLARIX_WRITER,
            GOLOMB_MARKER
        ));
    }

    /// Positive spectra are read where a positive fixture exists (apex CsI_Pos_0_G1_000003.d,
    /// PXD078006/PXD073886/PXD071586, PXD013039, MTBLS2, solariX XR PXD048811), negative ones
    /// only on the maXis written by otofControl 4.0 (MTBLS7727) and the solariX 2xR (MTBLS14041).
    #[test]
    fn polarities_follow_their_fixtures() {
        use Family::*;
        let p = |f, w, c| {
            let i = if f == SolariX { "solariX 2xR" } else { "" };
            polarity_verified(f, w, i, c)
        };
        assert_eq!(p(Ftms, VERIFIED_FTMS_WRITER, 0), Some(true));
        assert_eq!(p(MaxisImpactCompact, VERIFIED_QTOF_WRITER, 0), Some(true));
        assert_eq!(p(MaxisImpactCompact, MAXIS_4G_WRITER, 0), Some(true));
        assert_eq!(p(MicrOtofQ, MICROTOF_Q_WRITER, 0), Some(true));
        assert_eq!(p(MaxisImpactCompact, VERIFIED_QTOF_WRITER, 1), Some(false));
        assert_eq!(p(SolariX, SOLARIX_WRITER, 1), Some(false));
        assert_eq!(
            polarity_verified(SolariX, SOLARIX_WRITER, "solariX XR", 0),
            Some(true)
        );
        // no fixture: fail closed
        assert_eq!(p(SolariX, SOLARIX_WRITER, 0), None);
        assert_eq!(
            polarity_verified(SolariX, SOLARIX_WRITER, "solariX XR", 1),
            None
        );
        assert_eq!(
            polarity_verified(SolariX, SOLARIX_WRITER, "solariX", 1),
            None
        );
        assert_eq!(p(Ftms, VERIFIED_FTMS_WRITER, 1), None);
        assert_eq!(p(MicrOtofQ, MICROTOF_Q_WRITER, 1), None);
        assert_eq!(p(MaxisImpactCompact, MAXIS_4G_WRITER, 1), None);
        assert_eq!(p(MaxisImpactCompact, VERIFIED_QTOF_WRITER, 2), None);
    }

    /// A spectrum with no data block is read as empty only on the maXis 4G written by
    /// otofControl 3.2 (PXD013039).
    #[test]
    fn empty_spectra_follow_their_fixture() {
        use Family::*;
        assert!(empty_spectrum_verified(MaxisImpactCompact, MAXIS_4G_WRITER));
        assert!(!empty_spectrum_verified(
            MaxisImpactCompact,
            VERIFIED_QTOF_WRITER
        ));
        assert!(!empty_spectrum_verified(MicrOtofQ, MICROTOF_Q_WRITER));
        assert!(!empty_spectrum_verified(Ftms, VERIFIED_FTMS_WRITER));
        assert!(!empty_spectrum_verified(SolariX, SOLARIX_WRITER));
    }

    #[test]
    fn scan_bound_rounding_gate() {
        assert_eq!(scan_bound("MW_low", 346.5081143496826).unwrap(), 347.0);
        assert_eq!(scan_bound("MW_high", 2000.0).unwrap(), 2000.0);
        assert_eq!(scan_bound("MW_low", 100.35360432809158).unwrap(), 100.0);
        assert!(scan_bound("MW_low", 346.5).is_err());
        assert!(scan_bound("MW_low", 0.0).is_err());
    }
}
