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

use super::self_check::SelfCheck;
use rawbridge_bruker::baf::baf::calibration::{Calibration, parse_payload};
use rawbridge_bruker::baf::baf::dataset::BafDataset;
use rawbridge_bruker::baf::baf::records::{
    AcquisitionHeader, SummaryEntry, TAG_ACQUISITION, TAG_LINES, TAG_PROFILE, TAG_SPECTRUM,
    TAG_SUMMARY, TAG_TRAILER, TAG_WRITER, cstr, parse_acquisition, parse_pointers, parse_summary,
    parse_trailer,
};
use rawbridge_bruker::baf::baf::spectrum::{
    GOLOMB_MARKER, PACKED_MARKER, parse_lines, parse_profile, parse_spectrum, variable,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning;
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

/// Scan mode (scan-type byte 2) of broad-band CID on Q-TOFs.
const BROAD_BAND_CID: u8 = 5;

/// Each summary statistic of a spectrum without data (PXD013039, MSV000089596, PXD010741).
const NO_DATA: f32 = -1.0;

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
    pub activation: BafActivation,
}

/// The activation of an MS/MS spectrum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BafActivation {
    Cid,
    /// Broad-band CID, which the vendor API reports as in-source CID.
    InSourceCid,
    /// `MSMS_FragmentationMode_Act` missing or not 0: written without an activation.
    Unknown,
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
    /// A timsTOF run without mobility: the vendor API names no family, so pwiz writes neither
    /// a series nor analyzers and detectors.
    Unknown,
}

impl Family {
    /// FT-ICR (FT-ICR calibration, float32 profiles, MW_low/MW_high scan range).
    pub(crate) fn is_ft(self) -> bool {
        matches!(self, Family::Ftms | Family::SolariX)
    }
}

/// What pwiz output verified for the acquisitions of one writer (the acquisition software's
/// BAF library) and instrument family. The file layout is the same in all of them; anything not
/// listed fails closed.
#[derive(Debug)]
pub(crate) struct Verified {
    writer: &'static str,
    /// Instrument-name prefixes, lowercase.
    instruments: &'static [&'static str],
    pub(crate) family: Family,
    /// Scan-type codes: 0 positive, 1 negative.
    polarities: &'static [u8],
    /// First words of packed profiles.
    markers: &'static [u32],
    /// Element codes of line blocks read without a profile.
    lines: &'static [u32],
}

const POSITIVE: &[u8] = &[0];
const NEGATIVE: &[u8] = &[1];
const BOTH: &[u8] = &[0, 1];

/// Each entry names its public runs (docs/differences/reader-bruker-baf.md).
static VERIFIED: &[Verified] = &[
    // CsI_Pos_0_G1_000003.d (pwiz corpus).
    ft(VERIFIED_FTMS_WRITER, &["apex"], Family::Ftms, POSITIVE),
    // ftmsControl 2.3: solariX 2xR MTBLS14041; solariX XR PXD048811, MSV000100692,
    // MSV000092130, MSV000102979 and MSV000088013 (negative); solariX MSV000088109 and
    // MSV000083374 (negative). The 2xR comes first: names match by their start.
    ft(SOLARIX_WRITER, &["solarix 2xr"], Family::SolariX, NEGATIVE),
    ft(SOLARIX_WRITER, &["solarix"], Family::SolariX, BOTH),
    // otofControl 3.2: maXis 4G PXD013039 (with empty spectra); maXis impact MSV000092141,
    // MSV000096835 and MSV000102267 (negative).
    qtof(MAXIS_4G_WRITER, &["maxis"], POSITIVE, &[3]),
    qtof("AIDA4.7.378.0", &["maxis"], BOTH, &[2]),
    // otofControl 3.3: maXis impact MSV000078567.
    qtof("AIDA4.7.428.0", &["maxis"], POSITIVE, &[]),
    // otofControl 3.4: maXis impact MSV000081080, maXis MSV000080036, negative MSV000080382 and
    // MSV000089596 (with empty spectra), impact HD MSV000095821 (both polarities).
    qtof("AIDA4.7.436.7", &["maxis"], BOTH, &[3]),
    qtof("AIDA4.7.436.7", &["impact"], BOTH, &[3]),
    // otofControl 4.0: maXis plus PXD078006, compact PXD073886, impact II PXD071586, maXis
    // MTBLS7727 (negative), maXis II PXD010741 (with empty spectra).
    qtof(
        VERIFIED_QTOF_WRITER,
        &["maxis", "impact", "compact"],
        BOTH,
        &[3],
    ),
    // otofControl 4.1: impact HD MSV000087224, impact II MSV000089104 (negative), maXis II
    // MSV000102663, compact MSV000102129 (negative).
    qtof("AIDA5.5.0.7", &["impact"], BOTH, &[3]),
    qtof("AIDA5.5.0.7", &["compact"], NEGATIVE, &[]),
    qtof("AIDA5.5.0.7", &["maxis"], POSITIVE, &[]),
    // otofControl 5.2: compact MSV000093095 and MSV000098901 (negative), maXis plus
    // MSV000091278, impact II MSV000100513 and MSV000092681 (negative).
    qtof("AIDA5.6.2.14", &["maxis", "impact", "compact"], BOTH, &[3]),
    // otofControl 6: impact II MSV000093506 and MSV000092408 (negative), compact MSV000101737
    // (negative).
    qtof("AIDA6.4.1.0", &["impact"], BOTH, &[3]),
    qtof("AIDA6.4.3.0", &["compact"], NEGATIVE, &[3]),
    // timsTOF without mobility: MSV000092410, MSV000096502; timsTOF Pro MSV000092140, PXD044484,
    // MSV000102015.
    Verified {
        family: Family::Unknown,
        ..qtof("AIDA5.6.2.11", &["timstof"], POSITIVE, &[])
    },
    Verified {
        family: Family::Unknown,
        ..qtof("AIDA6.4.0.2", &["timstof"], POSITIVE, &[])
    },
    Verified {
        family: Family::Unknown,
        ..qtof("AIDA6.1.0.5", &["timstof"], POSITIVE, &[])
    },
    Verified {
        family: Family::Unknown,
        ..qtof("AIDA6.4.0.1", &["timstof"], POSITIVE, &[3])
    },
    Verified {
        family: Family::Unknown,
        ..qtof("AIDA6.4.3.0", &["timstof"], POSITIVE, &[])
    },
    // micrOTOFcontrol 2.3 and 3.0: micrOTOF-Q MSV000080312, micrOTOF-Q II MTBLS2.
    Verified {
        family: Family::MicrOtofQ,
        markers: &[GOLOMB_MARKER],
        ..qtof("BCC4_3_84_1", &["microtof-q"], POSITIVE, &[])
    },
    Verified {
        family: Family::MicrOtofQ,
        markers: &[GOLOMB_MARKER],
        ..qtof(MICROTOF_Q_WRITER, &["microtof-q"], POSITIVE, &[1])
    },
    // micrOTOFcontrol 3.4: micrOTOF-Q MSV000086335 and MSV000091217 (negative, lines of code 2),
    // micrOTOF-Q II MSV000092553 (negative).
    Verified {
        family: Family::MicrOtofQ,
        ..qtof("AIDA4.7.436.7", &["microtof-q"], BOTH, &[1, 2])
    },
];

/// What is read of writers and Q-TOF instruments `VERIFIED` does not list, when the file confirms its
/// own decoding ([`SelfCheck`]): every polarity and coding the decoder knows.
const fn unlisted(family: Family) -> Verified {
    Verified {
        writer: "",
        instruments: &[],
        family,
        polarities: BOTH,
        markers: &[PACKED_MARKER, GOLOMB_MARKER],
        lines: &[1, 2, 3],
    }
}
static UNLISTED_MAXIS: Verified = unlisted(Family::MaxisImpactCompact);
static UNLISTED_MICROTOF_Q: Verified = unlisted(Family::MicrOtofQ);
static UNLISTED_OTHER: Verified = unlisted(Family::Unknown);

/// The refusal of a run that fails a check; `known` says what was compared with msconvert.
fn unconfirmed(known: &str, e: &str) -> Error {
    unsupported(format!(
        "{known}, and this one does not confirm its own decoding: {e}. The check can be wrong on a good file: please report this writer version to rawbridge"
    ))
}

const fn qtof(
    writer: &'static str,
    instruments: &'static [&'static str],
    polarities: &'static [u8],
    lines: &'static [u32],
) -> Verified {
    Verified {
        writer,
        instruments,
        family: Family::MaxisImpactCompact,
        polarities,
        markers: &[PACKED_MARKER],
        lines,
    }
}

const fn ft(
    writer: &'static str,
    instruments: &'static [&'static str],
    family: Family,
    polarities: &'static [u8],
) -> Verified {
    Verified {
        writer,
        instruments,
        family,
        polarities,
        markers: &[],
        lines: &[],
    }
}

impl Verified {
    pub(crate) fn find(writer: &str, instrument: &str) -> Option<&'static Verified> {
        // Some timsTOF writers put a space before the name.
        let name = instrument.trim().to_ascii_lowercase();
        VERIFIED
            .iter()
            .find(|v| v.writer == writer && v.instruments.iter().any(|p| name.starts_with(p)))
    }

    /// The rules for an acquisition [`Self::find`] does not know: the family by the instrument name.
    /// `None` for FT-ICR instruments, whose scan range is stored too coarsely to check m/z with. An
    /// FT-ICR of another name is refused by its calibration.
    fn unlisted(instrument: &str) -> Option<&'static Verified> {
        let name = instrument.trim().to_ascii_lowercase();
        let is = |names: &[&str]| names.iter().any(|n| name.starts_with(n));
        if is(&["apex", "solarix", "scimax", "ftms"]) {
            None
        } else if is(&["maxis", "impact", "compact"]) {
            Some(&UNLISTED_MAXIS)
        } else if is(&["microtof-q"]) {
            Some(&UNLISTED_MICROTOF_Q)
        } else {
            Some(&UNLISTED_OTHER)
        }
    }

    /// What of a spectrum this entry does not name but [`Self::unlisted`] does: such runs are read
    /// when they confirm their own decoding. `marker` and `code` are those of the spectrum's data.
    fn not_named(&self, polarity: u8, marker: Option<u32>, code: Option<u32>) -> Vec<String> {
        let mut out = Vec::new();
        let all = &UNLISTED_OTHER;
        if self.positive(polarity).is_none()
            && let Some(positive) = all.positive(polarity)
        {
            let sign = if positive { "positive" } else { "negative" };
            out.push(format!("{sign} spectra"));
        }
        if let Some(m) = marker.filter(|&m| !self.marker(m) && all.marker(m)) {
            out.push(format!("profiles of coding {m:#x}"));
        }
        if let Some(c) = code.filter(|c| !self.lines.contains(c) && all.lines.contains(c)) {
            out.push(format!("line blocks of code {c}"));
        }
        out
    }

    /// Whether scan-type code `code` is positive, when its polarity was verified.
    pub(crate) fn positive(&self, code: u8) -> Option<bool> {
        self.polarities.contains(&code).then_some(code == 0)
    }

    /// Whether a packed profile whose first word is `marker` was verified (the decoder reads
    /// both codings whatever wrote the file).
    pub(crate) fn marker(&self, marker: u32) -> bool {
        self.markers.contains(&marker)
    }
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
    /// `None` when the file's source code is not a known one (written as no source component).
    pub source: Option<IonSource>,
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

/// The vendor API's scan-range bound from a variable of the acquisition (`MW_low`, `Mode_ScanBegin`):
/// rounded to the nearest whole m/z. Observed: `MW_low` 346.5081143496826 -> 347.0 (apex CsI),
/// 100.35360432809158 -> 100.0 (solariX XR PXD048811), `Mode_ScanBegin` 19.993676860099768 -> 20.0
/// (timsTOF Pro MSV000092140), whole values as stored. A fraction of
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

/// What a warning about the ion source names.
const ION_SOURCE: &str = "ion source of the instrument configuration";

/// The variables that describe an MS/MS spectrum's isolation and activation, and what they give.
const MSMS_VALUES: [(&str, &str); 4] = [
    ("Quadrupole_IsolationResolution_Act", "isolation width"),
    ("Collision_Energy_Act", "collision energy"),
    ("MSMS_PreCursorChargeState", "precursor charge"),
    ("MSMS_FragmentationMode_Act", "activation (0 is CID)"),
];

/// Where the ion source of an acquisition comes from.
#[derive(Clone, Copy)]
enum SourceRule {
    /// apex: the `SourceType` variable of every spectrum (must be 1, ESI).
    FtmsSource(u16),
    /// Q-TOF: `Source_Type` of the segment variable lists.
    QtofSource(Option<IonSource>),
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
        // 10: MSV000100513 (impact II).
        [v] if *v == 10.0 => Ok(IonSource::Esi),
        [v] if *v == 11.0 || *v == 9.0 => Ok(IonSource::NanoEsi),
        other => Err(unsupported(format!(
            "Source_Type {other:?}; only one value, 1 or 10 (ESI), 9 or 11 (nano-ESI), is verified"
        ))),
    }
}

impl BafData {
    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        let dataset = self.dataset.lock();
        let dataset = dataset.unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut info = dataset.info();
        let serial = Some(self.serial_number.trim()).filter(|s| !s.is_empty());
        info.serial_number = serial.map(str::to_string);
        info
    }

    /// Open `analysis.baf` in `dir` and check that everything pwiz would report lies inside
    /// what an oracle fixture verified.
    pub(crate) fn open(dir: &Path) -> Result<BafData> {
        let baf = find_ci(dir, "analysis.baf")
            .ok_or_else(|| malformed(format!("{} holds no analysis.baf", dir.display())))?;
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

        // Runs of the writers and instruments an oracle verified are read as they are; those of
        // other writers on Q-TOFs when the file confirms its own decoding (below).
        let listed = Verified::find(&writer, &instrument);
        let mut self_check = listed.is_none().then(SelfCheck::default);
        let mut known = format!(
            "no run of writer {writer:?} on instrument {instrument:?} was compared with msconvert"
        );
        let Some(mut verified) = listed.or_else(|| Verified::unlisted(&instrument)) else {
            let known: Vec<String> = VERIFIED
                .iter()
                .map(|v| format!("{} by {}", v.instruments.join("/"), v.writer))
                .collect();
            return Err(unsupported(format!(
                "only these instruments and writers are verified: {}; this acquisition was written by {writer:?} on instrument {instrument:?}, for which the vendor API's instrument family, description and serial number are unknown",
                known.join(", ")
            )));
        };
        let family = verified.family;
        // Labels: no spectrum needs them, so what is not known is left out.
        let serial = |parse: &dyn Fn(&[u8]) -> Result<String>| {
            let record = instrument_record
                .as_deref()
                .ok_or_else(|| unsupported("no instrument record"));
            warning::optional("instrument serial number", record.and_then(parse))
                .unwrap_or_default()
        };
        let ftms_source = |id: Result<u16>| {
            warning::optional(ION_SOURCE, id).map_or(QtofSource(None), FtmsSource)
        };
        let (serial_number, mut source) = match family {
            Family::Ftms => {
                let id = header
                    .variable_id("SourceType")
                    .ok_or_else(|| unsupported("no SourceType variable"));
                (OBSERVED_FTMS_SERIAL.to_string(), ftms_source(id))
            }
            Family::SolariX => {
                let id = header
                    .variable_id("API_SourceType")
                    .ok_or_else(|| unsupported("no API_SourceType variable"));
                (serial(&solarix_serial), ftms_source(id))
            }
            Family::MaxisImpactCompact | Family::MicrOtofQ | Family::Unknown => {
                let dataset = BafDataset::open(dir).map_err(decoder)?;
                let source = dataset
                    .vendor_metadata()
                    .map_err(decoder)
                    .and_then(|m| qtof_source(&m));
                (
                    serial(&|rec| qtof_serial(rec, &instrument)),
                    QtofSource(warning::optional(ION_SOURCE, source)),
                )
            }
        };

        let start_time_stamp = header
            .started_utc
            .as_ref()
            .ok_or_else(|| unsupported("the header holds no date"))
            .and_then(|(started, offset)| {
                local_time_stamp(started, *offset)
                    .ok_or_else(|| malformed(format!("the header holds {started:?}")))
            });
        let start_time_stamp =
            warning::optional("acquisition date", start_time_stamp).unwrap_or_default();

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

        // What a Q-TOF run holds beyond its entry is checked as an unlisted run is.
        if self_check.is_none()
            && !family.is_ft()
            && let Some(all) = Verified::unlisted(&instrument)
        {
            let mut beyond = std::collections::BTreeSet::new();
            for (id, &off) in &spectra_at {
                let (_, rec) = read_record(&mut file, &baf, off, len)?;
                let polarity = parse_spectrum(&rec).map_err(decoder)?.scan_type[0];
                let (profile, lines) = (profiles_at.get(id), lines_at.get(id));
                let (mut marker, mut code) = (None, None);
                if let Some(&at) = profile {
                    let h = read_at(&mut file, &baf, at, 12)?;
                    let data = at + u64::from(le_u32(&h, 8).unwrap_or(0));
                    // a damaged offset is reported below
                    marker = read_at(&mut file, &baf, data, 4)
                        .ok()
                        .and_then(|p| le_u32(&p, 0));
                } else if let Some(&at) = lines {
                    code = le_u32(&read_at(&mut file, &baf, at, 24)?, 20);
                }
                beyond.extend(verified.not_named(polarity, marker, code));
            }
            if !beyond.is_empty() {
                let beyond: Vec<String> = beyond.into_iter().collect();
                known = format!(
                    "runs of writer {writer:?} on instrument {instrument:?} were compared with msconvert, but none with {}",
                    beyond.join(" or ")
                );
                verified = all;
                self_check = Some(SelfCheck::default());
            }
        }

        // The decoder's scan window (Mode_ScanBegin/Mode_ScanEnd of TOF segments,
        // MW_low/MW_high of FT-ICR acquisitions).
        let mut dataset = BafDataset::open(dir).map_err(decoder)?;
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
        let msms_vars = MSMS_VALUES.map(|(name, _)| var(name));
        let mut warned = [false; MSMS_VALUES.len()];
        let mut warned_scan_window = false;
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
            // On Q-TOFs: full scans (mode 0), MS/MS with a precursor (2) and broad-band CID
            // without one (5, compact MSV000093095).
            let mode = s.scan_type[2];
            let broad_band = !family.is_ft() && mode == BROAD_BAND_CID;
            if !family.is_ft()
                && !matches!(
                    (mode, s.precursors.len()),
                    (0, 0) | (2, 1..) | (BROAD_BAND_CID, 0)
                )
            {
                return Err(unsupported(format!(
                    "spectrum {id} has scan mode {mode} with {} precursors; only full scans (0), MS/MS (2) and broad-band CID (5) are verified",
                    s.precursors.len()
                )));
            }
            let Some(positive) = verified.positive(s.scan_type[0]) else {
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
                // 3 on other solariX XR (MSV000100692, MSV000092130, MSV000102979).
                let esi = v == Some(1.0) || (v == Some(3.0) && family == Family::SolariX);
                if !esi {
                    warning::warn(&format!(
                        "{ION_SOURCE} left out: spectrum {id} has SourceType {v:?}; only 1 and, on solariX, 3 (both ESI) are known"
                    ));
                    source = QtofSource(None);
                }
            }
            let precursor = match s.precursors.len() {
                0 if broad_band => {
                    // The vendor API reports the whole scan range as isolation window, its middle
                    // as selected ion, and in-source CID.
                    let (Some(Some([low, high])), Some(ce)) = (
                        windows.get(&u64::from(id)).copied(),
                        variable(&s.variables, &header.variables, msms_vars[1]),
                    ) else {
                        return Err(unsupported(format!(
                            "broad-band CID spectrum {id} lacks a scan range or Collision_Energy_Act"
                        )));
                    };
                    Some(BafPrecursor {
                        mz: f64::midpoint(low, high),
                        isolation_width: high - low,
                        collision_energy: ce,
                        charge: 0,
                        activation: BafActivation::InSourceCid,
                    })
                }
                0 => None,
                1 if !family.is_ft() => {
                    let get = |k: usize| variable(&s.variables, &header.variables, msms_vars[k]);
                    // The peaks and the precursor m/z do not depend on these; an unknown one is
                    // left out (0 writes nothing), with one warning per run and value.
                    let mut known = |k: usize, ok: fn(f64) -> bool| {
                        let v = get(k);
                        let v = v.filter(|v| v.is_finite() && ok(*v));
                        if v.is_none() && !std::mem::replace(&mut warned[k], true) {
                            warning::warn(&format!(
                                "{} left out where unknown: spectrum {id} has {} {:?}",
                                MSMS_VALUES[k].1,
                                MSMS_VALUES[k].0,
                                get(k)
                            ));
                        }
                        v
                    };
                    let width = known(0, |v| v > 0.0).unwrap_or(0.0);
                    let ce = known(1, |_| true).unwrap_or(0.0);
                    let charge =
                        known(2, |v| (0.0..=1e6).contains(&v) && v.fract() == 0.0).unwrap_or(0.0);
                    let activation = match known(3, |v| v == 0.0) {
                        Some(_) => BafActivation::Cid,
                        None => BafActivation::Unknown,
                    };
                    Some(BafPrecursor {
                        mz: f64::from(s.precursors[0]),
                        isolation_width: width,
                        collision_energy: ce,
                        charge: charge as i32,
                        activation,
                    })
                }
                // solariX XR MS/MS (PXD048811: ftmsControl 2.3, positive, ECD switched on in
                // the method): the vendor API reports the record's m/z as selected ion and
                // isolation target, CID, and no isolation width, collision energy or charge.
                1 if family == Family::SolariX && positive => {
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
                        activation: BafActivation::Cid,
                    })
                }
                k => {
                    return Err(unsupported(format!(
                        "spectrum {id} is MS{}; only MS2 spectra of Q-TOF acquisitions and positive MS2 of solariX acquisitions are verified (precursors, isolation and activation of other BAF MS/MS spectra are unverified)",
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
                        if !verified.marker(marker) {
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
                let h = read_at(&mut file, &baf, loff, 28)?;
                let code = le_u32(&h, 20);
                if !code.is_some_and(|c| verified.lines.contains(&c)) {
                    return Err(unsupported(format!(
                        "spectrum {id}: line block element code {code:?}, unverified for {instrument:?} acquisitions written by {writer:?}"
                    )));
                }
                (le_u32(&h, 24).unwrap_or(0) as usize, true)
            } else if lines_at.contains_key(&id) {
                return Err(unsupported(format!(
                    "spectrum {id} has no profile block; line-only spectra are verified only for Q-TOF acquisitions"
                )));
            } else if family.is_ft() {
                return Err(unsupported(format!(
                    "spectrum {id} has neither a profile nor a line block; such spectra are verified only for Q-TOF acquisitions"
                )));
            } else {
                // Neither block, as the record's block flags say (above): the vendor API reports
                // an empty line spectrum with no scan range. The summary table must say so too, or
                // the data were lost.
                let blank = |e: &SummaryEntry| e.flags == 0 && e.stats == [NO_DATA; 5];
                if let Some(e) = summary.get(&id).filter(|e| !blank(e)) {
                    return Err(malformed(format!(
                        "spectrum {id} has neither a profile nor a line block, but the summary table holds block flags {}, base peak {} and TIC {} for it: its data are missing",
                        e.flags, e.stats[3], e.stats[4]
                    )));
                }
                (0, true)
            };
            let sm = summary.get(&id).ok_or_else(|| {
                unsupported(format!(
                    "spectrum {id} has no summary-table entry: its TIC and base peak intensity are unknown"
                ))
            })?;
            if let Some(check) = &mut self_check {
                let failed = |e: String| unconfirmed(&known, &format!("spectrum {id}: {e}"));
                let profile = profiles_at.get(&id);
                let lines = lines_at.get(&id);
                if profile.is_some() || lines.is_some() {
                    let Some(Ok(calibration)) = s.calibration.as_deref().map(parse_payload) else {
                        return Err(unsupported(format!("spectrum {id} has no calibration")));
                    };
                    let mz = |k: usize| calibration.mz(f64::from(sm.stats[k]));
                    let window = windows.get(&u64::from(id)).copied().flatten();
                    SelfCheck::range((mz(0), mz(1)), window).map_err(failed)?;
                }
                if let Some(&at) = lines {
                    let (_, rec) = read_record(&mut file, &baf, at, len)?;
                    let lines = parse_lines(&rec).map_err(decoder)?;
                    SelfCheck::totals(&lines, sm.stats[3], sm.stats[4]).map_err(failed)?;
                    if let Some(&at) = profile {
                        let (_, rec) = read_record(&mut file, &baf, at, len)?;
                        let (_, samples) = parse_profile(&rec).map_err(decoder)?;
                        check.profile(&lines, &samples).map_err(failed)?;
                    }
                }
            }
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
                let range = match windows.get(&u64::from(id)).copied() {
                    Some(Some([low, high])) => scan_bound(low_name, low)
                        .and_then(|low| Ok((low, scan_bound(high_name, high)?))),
                    _ => Err(unsupported(format!("no {low_name} and {high_name}"))),
                };
                match range {
                    Ok(range) => range,
                    // written without a scan window
                    Err(e) => {
                        if !std::mem::replace(&mut warned_scan_window, true) {
                            warning::warn(&format!(
                                "scan window left out where unknown: spectrum {id}: {e}"
                            ));
                        }
                        (0.0, 0.0)
                    }
                }
            };
            spectra.push(BafSpectrum {
                id,
                ms_level: 1 + i32::from(precursor.is_some()),
                // not / 1000: msconvert's last bit
                retention_time: f64::from(s.rt_ms) * 0.001,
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

        if let Some(check) = self_check {
            let unchecked = check.finish().map_err(|e| unconfirmed(&known, &e))?;
            let also = unchecked.map_or(String::new(), |u| format!(" Not checked: {u}."));
            warning::warn(&format!(
                "Bruker BAF: {known}. The scan ranges, base peaks and TICs stored in the file agree with what was read. Not proven: an m/z error of a few ppm in the middle of the range could go unseen.{also}"
            ));
        }

        // BAF+U2: the `.u2` is named in the source files only; its traces are not reported.
        let u2_name = match dir.file_name().map(|n| Path::new(n).with_extension("u2")) {
            Some(n) if dir.join(&n).exists() => {
                let mut head = [0u8; 12];
                let ok = File::open(dir.join(&n))
                    .and_then(|mut f| f.read_exact(&mut head))
                    .is_ok();
                if !ok || head != U2_MAGIC {
                    warning::warn(&format!(
                        "{} is named as a source file only: it does not start with the HyStar trace header #BFALCCHROM#",
                        n.display()
                    ));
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
                FtmsSource(_) => Some(IonSource::Esi),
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

    /// Every entry of the evidence table is found by its own names; anything else fails closed.
    #[test]
    fn only_verified_acquisitions_are_admitted() {
        for (i, v) in VERIFIED.iter().enumerate() {
            for name in v.instruments {
                let found = Verified::find(v.writer, name).unwrap();
                assert!(std::ptr::eq(found, &raw const VERIFIED[i]), "{name}");
            }
        }
        let family = |w, i| Verified::find(w, i).map(|v| v.family);
        let mic = Some(Family::MaxisImpactCompact);
        assert_eq!(family(VERIFIED_QTOF_WRITER, "maXis plus"), mic);
        assert_eq!(family(VERIFIED_QTOF_WRITER, "impact II"), mic);
        assert_eq!(family("AIDA4.7.436.7", "maXis impact"), mic);
        assert_eq!(
            family("AIDA4.7.436.7", "micrOTOF-Q"),
            Some(Family::MicrOtofQ)
        );
        assert_eq!(family("AIDA6.1.0.5", " timsTOF Pro"), Some(Family::Unknown));
        for (w, i) in [
            (VERIFIED_QTOF_WRITER, "micrOTOF-Q"),
            (VERIFIED_QTOF_WRITER, "timsTOF Pro"),
            (MAXIS_4G_WRITER, "impact II"),
            ("AIDA4.7.436.7", "compact"),
            ("AIDA9.9.9.9", "impact II"),
        ] {
            assert_eq!(family(w, i), None, "{w} {i}");
        }
    }

    /// Polarities and profile codings are admitted per entry.
    #[test]
    fn verified_features_follow_their_fixtures() {
        let v = |w, i| Verified::find(w, i).unwrap();
        let maxis = v(VERIFIED_QTOF_WRITER, "maXis");
        assert_eq!(maxis.positive(0), Some(true));
        assert_eq!(maxis.positive(1), Some(false));
        assert_eq!(maxis.positive(2), None);
        assert!(maxis.marker(PACKED_MARKER) && !maxis.marker(GOLOMB_MARKER));
        assert!(!maxis.marker(0x1234));
        let maxis_4g = v(MAXIS_4G_WRITER, "maXis 4G");
        assert_eq!(maxis_4g.positive(1), None);
        let otof_q = v(MICROTOF_Q_WRITER, "micrOTOF-Q II");
        assert_eq!(otof_q.positive(1), None);
        assert!(otof_q.marker(GOLOMB_MARKER) && !otof_q.marker(PACKED_MARKER));
        // what an entry does not name and the checks cover
        let packed = Some(PACKED_MARKER);
        assert!(maxis.not_named(1, packed, None).is_empty());
        assert_eq!(maxis_4g.not_named(1, packed, None).len(), 1);
        assert_eq!(otof_q.not_named(1, packed, None).len(), 2);
        assert_eq!(otof_q.not_named(0, None, Some(3)).len(), 1);
        // unknown codes stay errors
        assert!(otof_q.not_named(2, Some(0x1234), Some(9)).is_empty());
        assert_eq!(v(SOLARIX_WRITER, "solariX 2xR").positive(0), None);
        assert_eq!(v(SOLARIX_WRITER, "solariX 2xR").positive(1), Some(false));
        assert_eq!(v(SOLARIX_WRITER, "solariX XR").positive(0), Some(true));
        assert_eq!(v(SOLARIX_WRITER, "solariX XR").positive(1), Some(false));
        let apex = v(VERIFIED_FTMS_WRITER, "apex-Qe");
        assert!(apex.positive(1).is_none() && !apex.marker(PACKED_MARKER));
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
