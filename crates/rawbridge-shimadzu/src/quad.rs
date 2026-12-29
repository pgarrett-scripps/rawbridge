// Reimplemented from black-box study of LabSolutions .lcd data files compared with the oracle's
// output (pwiz msconvert 3.0.26121, ed8dc8a, vendor reader). No Shimadzu SDK, DLL or vendor code
// was used, and no code was copied. Taken from ProteoWizard
// pwiz/data/vendor_readers/Shimadzu/ShimadzuRawData.cs (pwiz master as of 2026-12-20,
// Apache-2.0, see NOTICE): one constant and how it is applied, MASS_MULTIPLIER (1/10000,
// multiplied). The byte layout was derived from the data alone.
// Every rule below is recorded with the file it was observed on in docs/differences.md; anything
// not observed there fails closed with Error::Unsupported.

//! Single-quadrupole LC-MS data (LCMS-2020) in the `Mass Raw Data` storage: centroided scans,
//! one scan event per polarity.
//!
//! Observed on MetaboLights MTBLS1960 `st.lcd` (LCMS-2020, 2400 scans alternating positive and
//! negative, 200-1000 m/z), against pwiz msconvert 3.0.26121: every m/z, intensity, base peak,
//! TIC, scan time, polarity and scan window matches.

use crate::Result;
use crate::lcd::{
    Polarity, QtofSpectrum, malformed, parse_analysis_date, parse_system_name, read_stream, u16_at,
    u32_at, u64_at, unsupported,
};
use rawbridge_core::{AcquisitionType, RunInfo};
use std::path::Path;

/// Size of the header in front of each scan in `Mass Raw Data/MS Raw Data`.
const SCAN_HEADER_SIZE: usize = 64;
/// Scan-header u16 at 0x2C on the verified file: 0xA041 positive, 0xA045 negative (bit 2).
const SCAN_MODE: u16 = 0xA041;
const NEGATIVE_BIT: u16 = 0x0004;
/// The method's mass parameters in `GUC.1.METHOD` (`<UPD ID="Mass">`) start with this name.
const MASS_PARAMETERS_MAGIC: &[u8] = b"CQLM2011Parameters\0";
/// Offset of the first scan event in the mass parameters, the event record size, and the
/// offsets of its scan mode (u16) and m/z window (two u32, 1e-4 m/z) within the record.
const EVENTS_OFFSET: usize = 84;
const EVENT_SIZE: usize = 124;
const EVENT_WINDOW: usize = 48;
const EVENT_MODE: usize = 116;
/// Offset of the event count (u32) in the mass parameters. The verified file has 40 bytes
/// after its two event records (not interpreted).
const EVENT_COUNT_OFFSET: usize = 78;
/// pwiz `MassMultiplier`: 1 / the SDK's mass unit (1e-4 m/z).
const MASS_MULTIPLIER: f64 = 1.0 / 10_000.0;
/// Stored m/z unit: 1/20 m/z, that is 500 SDK mass units.
const MZ_STEP_UNITS: u32 = 500;

/// One scan event of the method: scan mode (polarity) and m/z window in SDK mass units.
#[derive(Clone, Copy, Debug)]
struct QuadEvent {
    mode: u16,
    window: (u32, u32),
}

#[derive(Clone, Copy, Debug)]
struct QuadScan {
    rt_ms: u32,
    offset: usize,
    len: usize,
    event: usize,
    polarity: Polarity,
    tic: u64,
}

/// An open single-quadrupole .lcd file (pwiz `ShimadzuReader` on LCMS-2020 data).
pub struct QuadFile {
    raw: Vec<u8>,
    scans: Vec<QuadScan>,
    events: Vec<QuadEvent>,
    system_name: String,
    analysis_date: Option<i64>,
    warnings: Vec<String>,
}

fn parse_method_events(method: &[u8]) -> Result<Vec<QuadEvent>> {
    // UTF-16LE XML; the value of <UPD ID="Mass"> is "<size>\t<count>\t<hex bytes>"
    let units: Vec<u16> = method
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let bad = || malformed("GUC.1.METHOD has no readable <UPD ID=\"Mass\"> mass parameters");
    let start = text.find("<UPD ID=\"Mass\"><Val>").ok_or_else(bad)? + 20;
    let end = start + text[start..].find("</Val>").ok_or_else(bad)?;
    let mut fields = text[start..end].split('\t');
    let size: usize = fields
        .next()
        .and_then(|f| f.trim().parse().ok())
        .ok_or_else(bad)?;
    let _count = fields.next().ok_or_else(bad)?;
    let hex = fields.next().ok_or_else(bad)?.trim();
    if size.checked_mul(2) != Some(hex.len()) || !hex.is_ascii() {
        return Err(bad());
    }
    let b: Vec<u8> = (0..size)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| bad())?;
    if !b.starts_with(MASS_PARAMETERS_MAGIC) || b.len() < EVENTS_OFFSET {
        return Err(unsupported(
            "single-quadrupole method parameters are not the verified CQLM2011Parameters layout",
        ));
    }
    let n = u32_at(&b, EVENT_COUNT_OFFSET) as usize;
    if n == 0 || EVENTS_OFFSET + n * EVENT_SIZE > b.len() {
        return Err(unsupported(format!(
            "single-quadrupole method: {n} scan events in {} bytes; not the verified layout",
            b.len()
        )));
    }
    Ok((0..n)
        .map(|i| {
            let e = &b[EVENTS_OFFSET + i * EVENT_SIZE..];
            QuadEvent {
                mode: u16_at(e, EVENT_MODE),
                window: (u32_at(e, EVENT_WINDOW), u32_at(e, EVENT_WINDOW + 4)),
            }
        })
        .collect())
}

fn polarity_of(mode: u16) -> Result<Polarity> {
    match mode & !NEGATIVE_BIT {
        SCAN_MODE if mode & NEGATIVE_BIT != 0 => Ok(Polarity::Negative),
        SCAN_MODE => Ok(Polarity::Positive),
        _ => Err(unsupported(format!(
            "single-quadrupole scan mode {mode:#06x} was not observed (verified: 0xa041, 0xa045)"
        ))),
    }
}

impl QuadFile {
    /// Opens a single-quadrupole `.lcd` (storage `Mass Raw Data`) and checks every scan
    /// against the verified layout.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut c =
            cfb::open(path).map_err(|e| malformed(format!("not an OLE2 compound file ({e})")))?;
        if !c.is_stream("/Mass Raw Data/MS Raw Data") {
            return Err(unsupported(
                "no Mass Raw Data/MS Raw Data stream (not single-quadrupole data)",
            ));
        }
        let method = "/GUMM_Information/ShimadzuLCMS2020.1/GUC.1.METHOD";
        // The method gives only the scan windows; polarity, time and peaks are in the scan
        // itself, whose size and intensity sum are checked. Models other than the LCMS-2020
        // keep their method elsewhere.
        let events = if c.exists(method) {
            read_stream(&mut c, method).and_then(|b| parse_method_events(&b))
        } else {
            Err(unsupported(format!(
                "no {method}; only the LCMS-2020 method layout is known"
            )))
        };
        let mut warnings = Vec::new();
        let events = events.unwrap_or_else(|e| {
            warnings.push(format!("scan windows left out: {e}"));
            Vec::new()
        });
        let raw = read_stream(&mut c, "/Mass Raw Data/MS Raw Data")?;
        let idx = read_stream(&mut c, "/Mass Raw Data/Spectrum Index")?;
        let rt = read_stream(&mut c, "/Mass Raw Data/Retention Time")?;
        let tic = read_stream(&mut c, "/Mass Raw Data/TIC Data")?;
        if !idx.len().is_multiple_of(4) || idx.is_empty() {
            return Err(malformed(
                "Mass Raw Data/Spectrum Index is not a list of u32 offsets",
            ));
        }
        let n = idx.len() / 4;
        if rt.len() != 4 * n || tic.len() != 8 * n {
            return Err(malformed(format!(
                "Mass Raw Data: {n} index entries, but Retention Time has {} and TIC Data {} bytes",
                rt.len(),
                tic.len()
            )));
        }
        let mut scans = Vec::with_capacity(n);
        for i in 0..n {
            let offset = u32_at(&idx, 4 * i) as usize;
            let next = if i + 1 < n {
                u32_at(&idx, 4 * (i + 1)) as usize
            } else {
                raw.len()
            };
            if next < offset + SCAN_HEADER_SIZE || next > raw.len() {
                return Err(malformed(format!(
                    "scan {}: bad offset in Spectrum Index",
                    i + 1
                )));
            }
            let h = &raw[offset..offset + SCAN_HEADER_SIZE];
            let scan = i + 1;
            if u32_at(h, 0) as usize != i || u32_at(h, 4) != u32_at(&rt, 4 * i) {
                return Err(malformed(format!(
                    "scan {scan}: header scan index or time disagrees with the index"
                )));
            }
            let event = usize::from(u16_at(h, 8));
            let ev = events.get(event);
            if ev.is_none() && warnings.is_empty() {
                warnings.push(format!(
                    "scan windows left out where unknown: scan {scan}: scan event {event} is not in the method"
                ));
            }
            let mode = u16_at(h, 0x2C);
            if let Some(ev) = ev
                && mode != ev.mode
            {
                return Err(unsupported(format!(
                    "scan {scan}: scan mode {mode:#06x} differs from its method event's {:#06x}",
                    ev.mode
                )));
            }
            let polarity = polarity_of(mode)?;
            let width = usize::from(u16_at(h, 0x34));
            let peaks = usize::from(u16_at(h, 0x36));
            if !matches!(width, 2 | 3) {
                return Err(unsupported(format!(
                    "scan {scan}: intensity width {width} bytes was not observed (2 or 3)"
                )));
            }
            if SCAN_HEADER_SIZE + peaks * (2 + width) != next - offset {
                return Err(malformed(format!(
                    "scan {scan}: {peaks} peaks of {} bytes do not fill the record",
                    2 + width
                )));
            }
            scans.push(QuadScan {
                rt_ms: u32_at(&rt, 4 * i),
                offset,
                len: next - offset,
                event,
                polarity,
                tic: u64_at(&tic, 8 * i),
            });
        }
        let system_name = if c.exists("/GUMM_Information/GUMMSubStg/SystemInformation") {
            parse_system_name(&read_stream(
                &mut c,
                "/GUMM_Information/GUMMSubStg/SystemInformation",
            )?)
        } else {
            None
        }
        // empty is an unknown instrument, like a name without a known model
        .unwrap_or_default();
        let analysis_date = if c.exists("/File Property") {
            parse_analysis_date(&read_stream(&mut c, "/File Property")?)
        } else {
            None
        };
        let file = QuadFile {
            raw,
            scans,
            events,
            system_name,
            analysis_date,
            warnings,
        };
        // every scan must decode before any output is written
        for scan in 1..=file.scans.len() {
            file.spectrum(scan)?;
        }
        Ok(file)
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// pwiz `getSystemName`; empty when the file has none.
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

    /// pwiz `getMSLevels`: the SDK reports MS1 for the file (pwiz writes fileContent
    /// `MS1 spectrum`), although each scan's level is 0.
    pub fn ms_levels(&self) -> Vec<i32> {
        vec![1]
    }

    /// pwiz `getSpectrumInfo(scan).msLevel`: 0 for every single-quadrupole scan (pwiz then
    /// writes `ms level 0` and `MSn spectrum`).
    pub fn ms_level(&self, _scan: usize) -> i32 {
        0
    }

    /// Polarity of a scan (1-based; out of range gives the first scan's).
    pub fn polarity(&self, scan: usize) -> Polarity {
        let i = scan.saturating_sub(1).min(self.scans.len() - 1);
        self.scans[i].polarity
    }

    /// pwiz `getSpectrum(scan)`: centroid peaks only (no profile), sorted by m/z with equal
    /// m/z kept in stored order.
    pub fn spectrum(&self, scan: usize) -> Result<QtofSpectrum> {
        let s = scan
            .checked_sub(1)
            .and_then(|i| self.scans.get(i))
            .ok_or_else(|| malformed(format!("scan {scan} out of range")))?;
        let b = &self.raw[s.offset..s.offset + s.len];
        let width = usize::from(u16_at(b, 0x34));
        let rec = 2 + width;
        let mut peaks: Vec<(u32, u32)> = b[SCAN_HEADER_SIZE..]
            .chunks_exact(rec)
            .map(|p| {
                let y = p[2..]
                    .iter()
                    .rev()
                    .fold(0u32, |acc, &v| acc << 8 | u32::from(v));
                (u32::from(u16_at(p, 0)), y)
            })
            .collect();
        peaks.sort_by_key(|&(m, _)| m); // stable
        let sum: u64 = peaks.iter().map(|&(_, y)| u64::from(y)).sum();
        if sum != s.tic {
            return Err(malformed(format!(
                "scan {scan}: peak intensities sum to {sum}, TIC Data says {}",
                s.tic
            )));
        }
        let mz = |m: u32| f64::from(m * MZ_STEP_UNITS) * MASS_MULTIPLIER;
        let mut base = (0.0, 0u32);
        for &(m, y) in &peaks {
            if y > base.1 {
                base = (mz(m), y);
            }
        }
        // 0 to 0 when the method does not give it
        let window = self.events.get(s.event).map_or((0, 0), |e| e.window);
        Ok(QtofSpectrum {
            scan_time_ms: f64::from(s.rt_ms),
            min_x: f64::from(window.0) * MASS_MULTIPLIER,
            max_x: f64::from(window.1) * MASS_MULTIPLIER,
            base_peak_x: base.0,
            base_peak_y: f64::from(base.1),
            sum_y: s.tic as f64,
            profile: (Vec::new(), Vec::new()),
            centroid: (
                peaks.iter().map(|&(m, _)| mz(m)).collect(),
                peaks.iter().map(|&(_, y)| f64::from(y)).collect(),
            ),
            precursor_mz: None,
            precursor_charge: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// A stored byte count near usize::MAX must be refused, not overflow `2 * size` (which
    /// wraps to 2 here and would let the hex loop index past the 2-character string).
    #[test]
    fn method_size_overflow_is_malformed() {
        let size = usize::MAX / 2 + 2;
        let method = utf16(&format!("<UPD ID=\"Mass\"><Val>{size}\t1\t00</Val>"));
        let r = std::panic::catch_unwind(|| parse_method_events(&method));
        assert!(
            matches!(r, Ok(Err(crate::Error::Malformed(_)))),
            "expected a Malformed error, got {r:?}"
        );
    }
}
