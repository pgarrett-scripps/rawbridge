// Reimplemented from black-box study of LabSolutions .lcd data files compared with the oracle's
// output (pwiz msconvert 3.0.26121, ed8dc8a, vendor reader). No Shimadzu SDK, DLL or vendor code
// was used, and no code was copied. Taken from ProteoWizard
// pwiz/data/vendor_readers/Shimadzu/ShimadzuRawData.cs (pwiz master as of 2026-12-20,
// Apache-2.0, see NOTICE): one constant and how it is applied, MASS_MULTIPLIER (1/10000,
// multiplied). The byte layout was derived from the data alone.
// Every rule below is recorded with the file it was observed on in docs/differences.md; anything
// not observed there fails closed with Error::Unsupported.

//! Triple-quadrupole scans (LCMS-8040, 8045, 8050, 8060) in the `TLM Raw Data` storage: full,
//! product ion, precursor ion and neutral loss scans as profiles, and SIM as centroids.
//!
//! Compared with pwiz msconvert 3.0.26121 on five public files (28,363 spectra): every m/z,
//! intensity, time, polarity, MS level, precursor and scan window matches. Base peak and TIC of
//! the profiles do not: the SDK takes them from its own peak picking.

use crate::Result;
use crate::container::Container;
use crate::lcd::{
    Polarity, QtofSpectrum, malformed, parse_analysis_date, parse_system_name, u16_at, u32_at,
    u64_at, unsupported,
};
use crate::srm::{
    BLOCK_CHANNEL, BLOCK_HEADER, BLOCK_MODE, BLOCK_MZ_UNITS, Event, INDEX_RECORD, INTENSITY,
    MASS_MULTIPLIER, Method, SRM_MODE, block_polarity, inflate, mass_parameters,
    parse_mass_parameters,
};
use rawbridge_core::{AcquisitionType, RunInfo};
use std::path::Path;

/// Scan modes of the events, in the method and in the blocks.
const FULL: u16 = 0x0A;
const SIM: u16 = 0x0B;
const PRODUCT: u16 = 0x0E;
const PRECURSOR: u16 = 0x10;
const NEUTRAL_LOSS: u16 = 0x12;

/// The kind of a triple-quadrupole scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScanMode {
    /// Full scan (MS1).
    Full,
    /// Selected ion monitoring (MS1).
    Sim,
    /// Product ion scan: Q1 fixed on the precursor.
    ProductIon,
    /// Precursor ion scan: Q3 fixed on a product ion.
    PrecursorIon,
    /// Neutral loss scan: Q1 and Q3 at a fixed distance.
    NeutralLoss,
}

/// Offsets in a block of the scan mode (u16), the polarity (u32, 1 negative), the point count
/// (u32), and the ranges of Q1 and Q3 (two u32 each, 1e-2 m/z). SIM blocks have no Q3 range: their
/// channels, laid out as those of SRM blocks, start at [`BLOCK_HEADER`].
const SCAN_MODE: usize = 20;
const SCAN_POLARITY: usize = 36;
const SCAN_COUNT: usize = 40;
const SCAN_Q1: usize = 44;
const SCAN_Q3: usize = 52;
/// Header of a scan block, then one u32 count per point.
const SCAN_HEADER: usize = 60;
/// Distance of two points: 0.1 m/z, in the blocks' unit.
const STEP: u32 = 10;

/// The SDK's filter over a profile: Savitzky-Golay, quadratic, 9 points.
const FILTER: [i64; 9] = [-21, 14, 39, 54, 59, 54, 39, 14, -21];
const FILTER_SUM: i64 = 231;

/// The profile as the SDK gives it: filtered, with zeros beyond both ends, negative values 0,
/// rounded down.
fn filtered(counts: &[u32]) -> Vec<i64> {
    let half = FILTER.len() / 2;
    (0..counts.len())
        .map(|i| {
            let sum: i64 = FILTER
                .iter()
                .enumerate()
                .filter_map(|(j, c)| Some(c * i64::from(*counts.get((i + j).checked_sub(half)?)?)))
                .sum();
            sum.max(0) / FILTER_SUM
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
struct ScanEntry {
    time: u32,
    event: u32,
    mode: u16,
    polarity: Polarity,
    offset: usize,
    size: usize,
}

/// An open `.lcd` file of triple-quadrupole scans.
pub struct ScanFile {
    system_name: String,
    analysis_date: Option<i64>,
    warnings: Vec<String>,
    method: Method,
    raw: Vec<u8>,
    scans: Vec<ScanEntry>,
}

/// m/z of a value in the blocks' unit.
fn mz(q: u32) -> f64 {
    (u64::from(q) * BLOCK_MZ_UNITS) as f64 * MASS_MULTIPLIER
}

/// A decompressed block, its size checked against its own fields.
fn block(b: &[u8], what: &str) -> Result<Vec<u8>> {
    if b.len() < 12 || u32_at(b, 0) != u32::MAX || u32_at(b, 8) as usize != b.len() - 12 {
        return Err(unsupported(format!(
            "{what}: not a compressed block; triple-quadrupole scans were only observed in those"
        )));
    }
    let size = u32_at(b, 4) as usize;
    let d = inflate(&b[12..], size, what)?;
    let (header, point) = match d.len() {
        n if n < BLOCK_HEADER + 8 => (usize::MAX, 1),
        _ if u16_at(&d, SCAN_MODE) == SIM => (BLOCK_HEADER, BLOCK_CHANNEL),
        _ => (SCAN_HEADER, 4),
    };
    let points = u32_at(d.get(..SCAN_Q1).unwrap_or(&[0; SCAN_Q1]), SCAN_COUNT) as usize;
    if d.len() != size
        || points
            .checked_mul(point)
            .and_then(|n| n.checked_add(header))
            != Some(size)
    {
        return Err(malformed(format!(
            "{what}: {} bytes do not hold {points} points",
            d.len()
        )));
    }
    Ok(d)
}

/// The scanned range of a block (start, end) in its unit, and the precursor m/z in the same unit
/// as msconvert reports it: the start of Q1's range, of a precursor ion scan the product, and of a
/// neutral loss scan the loss.
fn axis(d: &[u8], mode: u16) -> Option<((u32, u32), u32)> {
    let q1 = (u32_at(d, SCAN_Q1), u32_at(d, SCAN_Q1 + 4));
    let q3 = (u32_at(d, SCAN_Q3), u32_at(d, SCAN_Q3 + 4));
    match mode {
        FULL if q1 == q3 => Some((q1, q1.0)),
        PRODUCT if q1.0 == q1.1 => Some((q3, q1.0)),
        PRECURSOR if q3.0 == q3.1 => Some((q1, q3.0)),
        NEUTRAL_LOSS => {
            let loss = q1.0.checked_sub(q3.0)?;
            (q1.1.checked_sub(q3.1) == Some(loss)).then_some((q1, loss))
        }
        _ => None,
    }
}

impl ScanFile {
    /// Opens a triple-quadrupole `.lcd` (storage `TLM Raw Data`) whose events are scans, and
    /// checks every block against the method.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut c = Container::open(path)?;
        let mut warnings = Vec::new();
        let method = parse_mass_parameters(&mass_parameters(&mut c)?, &mut warnings)?;
        for (number, event) in &method {
            match event.mode {
                FULL | SIM | PRODUCT | PRECURSOR | NEUTRAL_LOSS => {}
                SRM_MODE => {
                    return Err(unsupported(format!(
                        "SRM (event {number}) and scans in one file were not observed"
                    )));
                }
                mode => {
                    return Err(unsupported(format!(
                        "event {number}: triple-quadrupole scan mode {mode:#04x} was not observed"
                    )));
                }
            }
        }
        let idx = c.read("/TLM Raw Data/Spectrum Index")?;
        let raw = c.read("/TLM Raw Data/MS Raw Data")?;
        let times = c.read("/TLM Raw Data/Retention Time")?;
        let n = idx.len() / INDEX_RECORD;
        if n == 0 || !idx.len().is_multiple_of(INDEX_RECORD) || times.len() != 4 * n {
            return Err(malformed(format!(
                "TLM Raw Data: Spectrum Index has {} bytes, Retention Time {}",
                idx.len(),
                times.len()
            )));
        }
        let mut scans = Vec::with_capacity(n);
        for (k, r) in idx.as_chunks::<INDEX_RECORD>().0.iter().enumerate() {
            let what = format!("TLM block {}", k + 1);
            let size = u32_at(r, 0) as usize;
            let number = u32_at(r, 4);
            let offset = usize::try_from(u64_at(r, 8)).unwrap_or(usize::MAX);
            let bytes = offset
                .checked_add(size)
                .and_then(|end| raw.get(offset..end))
                .ok_or_else(|| malformed(format!("{what}: past the end of MS Raw Data")))?;
            let d = block(bytes, &what)?;
            let event = method.get(&number).ok_or_else(|| {
                unsupported(format!(
                    "{what}: event {number} is not in the mass parameters"
                ))
            })?;
            let time = u32_at(&d, 0);
            if time != u32_at(&times, 4 * k)
                || u32_at(&d, 8) != number
                || u32_at(&d, 16) as usize != k
                || u16_at(&d, SCAN_MODE) != event.mode
            {
                return Err(malformed(format!(
                    "{what}: time, event, number or scan mode differ from the index or the method"
                )));
            }
            let polarity = block_polarity(u16_at(&d, BLOCK_MODE), &what)?;
            let negative = u32::from(polarity == Polarity::Negative);
            if u32_at(&d, SCAN_POLARITY) != negative || u32::from(event.polarity) != negative {
                return Err(unsupported(format!("{what}: the polarity is not clear")));
            }
            let scan = ScanEntry {
                time,
                event: number,
                mode: event.mode,
                polarity,
                offset,
                size,
            };
            if event.mode == SIM {
                check_sim(&d, event, &what)?;
            } else {
                check_scan(&d, event, &what)?;
            }
            scans.push(scan);
        }
        warnings.push(
            if scans.iter().any(|s| s.mode != SIM) {
                "base peak and total ion current of triple-quadrupole scans are those of the profile, and no TIC chromatogram is written: msconvert's come from Shimadzu's peak picking, which is not reproduced"
            } else {
                "no TIC chromatogram is written: msconvert's was not reproduced for triple-quadrupole SIM"
            }
            .into(),
        );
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
        Ok(ScanFile {
            system_name,
            analysis_date,
            warnings,
            method,
            raw,
            scans,
        })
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

    fn entry(&self, scan: usize) -> Option<&ScanEntry> {
        self.scans.get(scan.checked_sub(1)?)
    }

    /// The MS levels of the scans.
    pub fn ms_levels(&self) -> Vec<i32> {
        (1..=2)
            .filter(|&level| (1..=self.scans.len()).any(|scan| self.ms_level(scan) == level))
            .collect()
    }

    /// MS level of a scan (1-based): 1 for full scans and SIM, else 2; 0 out of range.
    pub fn ms_level(&self, scan: usize) -> i32 {
        match self.entry(scan).map(|s| s.mode) {
            None => 0,
            Some(FULL | SIM) => 1,
            Some(_) => 2,
        }
    }

    /// The kind of a scan (1-based); `None` out of range.
    pub fn scan_mode(&self, scan: usize) -> Option<ScanMode> {
        match self.entry(scan)?.mode {
            FULL => Some(ScanMode::Full),
            SIM => Some(ScanMode::Sim),
            PRODUCT => Some(ScanMode::ProductIon),
            PRECURSOR => Some(ScanMode::PrecursorIon),
            NEUTRAL_LOSS => Some(ScanMode::NeutralLoss),
            _ => None, // `open` refuses others
        }
    }

    /// Polarity of a scan (1-based; out of range gives the first scan's).
    pub fn polarity(&self, scan: usize) -> Polarity {
        self.entry(scan).unwrap_or(&self.scans[0]).polarity
    }

    /// Whether a scan (1-based) is a profile; SIM scans are centroids.
    pub fn is_profile(&self, scan: usize) -> bool {
        self.entry(scan).is_some_and(|s| s.mode != SIM)
    }

    /// pwiz `getSpectrum(scan)`: a profile without centroids, or for SIM the centroids. Base peak
    /// and TIC are those of the points returned.
    pub fn spectrum(&self, scan: usize) -> Result<QtofSpectrum> {
        let s = self
            .entry(scan)
            .ok_or_else(|| malformed(format!("scan {scan} out of range")))?;
        let what = format!("scan {scan}");
        let d = block(&self.raw[s.offset..s.offset + s.size], &what)?;
        let mut spectrum = QtofSpectrum {
            scan_time_ms: f64::from(s.time),
            ..Default::default()
        };
        let points: Vec<(f64, f64)> = if s.mode == SIM {
            let mut channels: Vec<(u32, u32)> = d[BLOCK_HEADER..]
                .as_chunks::<BLOCK_CHANNEL>()
                .0
                .iter()
                .map(|c| (u32_at(c, 0), u32_at(c, 8) & INTENSITY))
                .collect();
            // msconvert reports the first channel as the precursor and the window's start
            let first = mz(channels.first().map_or(0, |c| c.0));
            spectrum.msconvert_precursor_mz = Some(first);
            spectrum.min_x = first;
            channels.sort_by_key(|c| c.0); // stable
            channels
                .into_iter()
                .map(|(q, y)| (mz(q), f64::from(y)))
                .collect()
        } else {
            let event = &self.method[&s.event];
            let ((start, _), precursor) = check_scan(&d, event, &what)?;
            let (low, high) = event.scan_window();
            if s.mode == PRODUCT {
                spectrum.precursor_mz = Some(mz(precursor));
            } else {
                spectrum.msconvert_precursor_mz = Some(mz(precursor));
            }
            spectrum.min_x = f64::from(low) * MASS_MULTIPLIER;
            spectrum.max_x = f64::from(high) * MASS_MULTIPLIER;
            let counts: Vec<u32> = d[SCAN_HEADER..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&y| u32::from_le_bytes(y) & INTENSITY)
                .collect();
            // the block has a margin on both sides of the window, which the filter uses
            let window = u64::from(low)..=u64::from(high);
            (u64::from(start)..)
                .step_by(STEP as usize)
                .map(|q| q * BLOCK_MZ_UNITS)
                .zip(filtered(&counts))
                .filter(|(q, _)| window.contains(q))
                .map(|(q, y)| (q as f64 * MASS_MULTIPLIER, y as f64))
                .collect()
        };
        for &(x, y) in &points {
            spectrum.sum_y += y;
            if y > spectrum.base_peak_y {
                (spectrum.base_peak_x, spectrum.base_peak_y) = (x, y);
            }
        }
        let points = points.into_iter().unzip();
        if s.mode == SIM {
            spectrum.centroid = points;
        } else {
            spectrum.profile = points;
        }
        Ok(spectrum)
    }
}

impl Event {
    /// The scan window of a scan event: Q3's range for a product ion scan, else Q1's (1e-4 m/z).
    fn scan_window(&self) -> (u32, u32) {
        if self.mode == PRODUCT {
            self.q3
        } else {
            self.q1
        }
    }
}

/// Checks a scan block's ranges, point count and the method's window; gives its [`axis`].
fn check_scan(d: &[u8], event: &Event, what: &str) -> Result<((u32, u32), u32)> {
    let (range, precursor) = axis(d, event.mode).ok_or_else(|| {
        unsupported(format!(
            "{what}: the ranges of Q1 and Q3 do not fit scan mode {:#04x}",
            event.mode
        ))
    })?;
    let (start, end) = range;
    let (low, high) = event.scan_window();
    let units = |q: u32| u64::from(q) * BLOCK_MZ_UNITS;
    if end.checked_sub(start).map(|n| n / STEP) != Some(u32_at(d, SCAN_COUNT))
        || low >= high
        || u64::from(low) < units(start)
        || u64::from(high) > units(end)
    {
        return Err(unsupported(format!(
            "{what}: points, scanned range and the method's scan window do not fit"
        )));
    }
    Ok((range, precursor))
}

/// Checks a SIM block's channels: as many as the method's, Q1 equal to Q3.
fn check_sim(d: &[u8], event: &Event, what: &str) -> Result<()> {
    let channels = d[BLOCK_HEADER..].as_chunks::<BLOCK_CHANNEL>().0;
    if channels.is_empty()
        || channels.len() != event.channels.len()
        || channels
            .iter()
            .zip(&event.channels)
            .any(|(c, m)| u32_at(c, 0) != u32_at(c, 4) || !crate::srm::q_agrees(u32_at(c, 0), m.0))
    {
        return Err(unsupported(format!(
            "{what}: SIM channels differ from the mass parameters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_is_savitzky_golay() {
        // a constant and a parabola stay, away from the ends
        assert_eq!(filtered(&[7; 20])[4..16], [7; 12]);
        let parabola: Vec<u32> = (0..20).map(|x| x * x).collect();
        let want: Vec<i64> = (4..16).map(|x| x * x).collect();
        assert_eq!(filtered(&parabola)[4..16], want);
        // a lone count: rounded down, negative values 0
        let mut lone = [0; 9];
        lone[4] = 1000;
        assert_eq!(filtered(&lone), [0, 60, 168, 233, 255, 233, 168, 60, 0]);
        assert!(filtered(&[]).is_empty());
    }

    fn header(q1: (u32, u32), q3: (u32, u32), n: u32) -> Vec<u8> {
        let mut d = vec![0; SCAN_HEADER];
        for (at, v) in [(40, n), (44, q1.0), (48, q1.1), (52, q3.0), (56, q3.1)] {
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        d
    }

    #[test]
    fn precursor_and_range_by_scan_mode() {
        let scan = (34900, 125_100);
        for (mode, q1, q3, want) in [
            (FULL, scan, scan, Some((scan, 34900))),
            (PRODUCT, (15000, 15000), scan, Some((scan, 15000))),
            (PRECURSOR, scan, (18400, 18400), Some((scan, 18400))),
            (NEUTRAL_LOSS, scan, (16400, 106_600), Some((scan, 18500))),
            // ranges that do not fit the mode
            (FULL, scan, (18400, 18400), None),
            (PRODUCT, scan, scan, None),
            (PRECURSOR, scan, scan, None),
            (NEUTRAL_LOSS, scan, (16400, 16400), None),
            (NEUTRAL_LOSS, (100, 200), (300, 400), None),
        ] {
            assert_eq!(
                axis(&header(q1, q3, 0), mode),
                want,
                "{mode:#x} {q1:?} {q3:?}"
            );
        }
    }

    #[test]
    fn window_outside_the_scanned_range_is_refused() {
        let event = |low, high| Event {
            mode: FULL,
            q1: (low, high),
            ..Default::default()
        };
        let d = header((4900, 200_100), (4900, 200_100), 19520);
        assert!(check_scan(&d, &event(500_000, 20_000_000), "t").is_ok());
        assert!(check_scan(&d, &event(480_000, 20_000_000), "t").is_err());
        assert!(check_scan(&d, &event(500_000, 20_020_000), "t").is_err());
        assert!(check_scan(&d, &event(500_000, 500_000), "t").is_err());
        // one point more than the range holds
        let d = header((4900, 200_100), (4900, 200_100), 19521);
        assert!(check_scan(&d, &event(500_000, 20_000_000), "t").is_err());
    }
}
