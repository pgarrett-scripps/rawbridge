//! Sample index to m/z for BAF spectra: the time-of-flight calibrations (kinds 3 and 10) with
//! their temperature drift compensation, the FT-ICR calibration, and the recalibration stored
//! in `Calibrator.ami`. `docs/formats/bruker-baf.md` § Calibration.

use rawbridge_core::bytes::{le_f64, le_u16, le_u32};

/// Largest residual polynomial accepted.
const MAX_POLY: usize = 32;

/// A calibration the reader can apply.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Calibration {
    /// Time of flight, kinds 3 (residual polynomial) and 10 (mass shift).
    Tof(TofCalibration),
    /// FT-ICR: `f + c2 = c3 / m + c1 / m²`, `f = f_high · (1 − index / n_fft)`.
    Ft(FtCalibration),
}

/// Time-of-flight constants.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TofCalibration {
    /// Payload kind: 3 or 10.
    pub kind: u16,
    /// Delay of the first sample, ns.
    pub delay_ns: f64,
    /// Time per sample, ns.
    pub timebase_ns: f64,
    /// Time offset, ns.
    pub t0_ns: f64,
    /// Field constant K (k1 = 1e6 / √K).
    pub k: f64,
    /// Quadratic term Q.
    pub q: f64,
    /// Residual polynomial (kind 3), lowest order first, and the m/z range it applies to.
    pub poly: Vec<f64>,
    /// See `poly`.
    pub poly_range: (f64, f64),
    /// Mass shift subtracted (kind 10).
    pub shift: f64,
    /// Detector temperatures the constants belong to; the second is NaN in files that store
    /// only one (otofControl 3.2, MSV000092141).
    pub temperatures: Option<(f64, f64)>,
}

/// FT-ICR constants.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FtCalibration {
    /// `c1`, the quadratic term (m/z² · Hz); 0 in calibrations without one.
    pub c1: f64,
    /// `c2`, a frequency offset (Hz).
    pub c2: f64,
    /// `c3`, the scale (m/z · Hz).
    pub c3: f64,
    /// Transform size.
    pub n_fft: u32,
    /// Highest frequency (Hz).
    pub f_high: f64,
}

/// Why a payload is not read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalibrationIssue {
    /// A kind no development file showed.
    Unknown(String),
    /// The bytes do not hold what the kind needs.
    Damaged(String),
}

impl std::fmt::Display for CalibrationIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CalibrationIssue::Unknown(s) | CalibrationIssue::Damaged(s) => f.write_str(s),
        }
    }
}

fn d(p: &[u8], at: usize) -> Result<f64, CalibrationIssue> {
    le_f64(p, at).ok_or_else(|| CalibrationIssue::Damaged("calibration payload cut short".into()))
}

fn find(p: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    p.get(from..)
        .and_then(|b| rawbridge_core::bytes::find(b, pat))
        .map(|i| i + from)
}

/// Parse a calibration payload (sub-record `0xBFA00006` after its 12 bytes, or a payload found
/// in `Calibrator.ami`).
pub fn parse_payload(p: &[u8]) -> Result<Calibration, CalibrationIssue> {
    let kind = le_u16(p, 0).ok_or_else(|| CalibrationIssue::Damaged("empty calibration".into()))?;
    match kind {
        3 => {
            let mut c = TofCalibration {
                kind,
                delay_ns: d(p, 4)?,
                timebase_ns: d(p, 12)?,
                t0_ns: d(p, 20)?,
                k: d(p, 28)?,
                q: d(p, 36)?,
                poly: Vec::new(),
                poly_range: (0.0, 0.0),
                shift: 0.0,
                temperatures: None,
            };
            let tail = residual_block(p, 56, &mut c)?;
            if p.get(tail + 24..tail + 26) == Some(&[0xA0, 0xCF]) {
                c.temperatures = Some((d(p, tail + 44)?, d(p, tail + 52)?));
            } else {
                // One temperature only; 0 stands for none.
                let t = d(p, 48)?;
                c.temperatures = (t != 0.0).then_some((t, f64::NAN));
            }
            check_tof(&c)?;
            Ok(Calibration::Tof(c))
        }
        10 => {
            let extra = d(p, 44)?;
            if extra != 0.0 {
                return Err(CalibrationIssue::Unknown(
                    "a kind-10 calibration with a non-zero sixth constant".into(),
                ));
            }
            let mut c = TofCalibration {
                kind,
                delay_ns: d(p, 4)?,
                timebase_ns: d(p, 12)?,
                t0_ns: d(p, 20)?,
                k: d(p, 28)?,
                q: d(p, 36)?,
                poly: Vec::new(),
                poly_range: (0.0, 0.0),
                shift: d(p, 52)?,
                temperatures: None,
            };
            if let Some(i) = find(p, 60, &0xBFACu32.to_le_bytes())
                && i >= 76
            {
                c.temperatures = Some((d(p, i - 16)?, d(p, i - 8)?));
            }
            check_tof(&c)?;
            Ok(Calibration::Tof(c))
        }
        2 | 12 => Err(CalibrationIssue::Unknown(format!(
            "calibration kind {kind} (the reference, uncompensated form) on a spectrum"
        ))),
        _ if matches!(le_u32(p, 4), Some(4 | 5)) => {
            // Type 5 has a quadratic term and stores its frequency offset with the other sign.
            let quadratic = le_u32(p, 4) == Some(5);
            let (c1, sign) = if quadratic {
                (d(p, 8)?, -1.0)
            } else {
                (0.0, 1.0)
            };
            let c = FtCalibration {
                c1,
                c2: sign * d(p, 16)?,
                c3: d(p, 24)?,
                n_fft: le_u32(p, 36).unwrap_or(0),
                f_high: d(p, 52)?,
            };
            if c.n_fft == 0 || ![c.f_high, c.c3, c.c2, c.c1].iter().all(|v| v.is_finite()) {
                return Err(CalibrationIssue::Damaged(
                    "FT-ICR calibration with a zero transform size or non-finite constants".into(),
                ));
            }
            Ok(Calibration::Ft(c))
        }
        _ => Err(CalibrationIssue::Unknown(format!(
            "calibration kind {kind} ({:#06x} {:#010x})",
            kind,
            le_u32(p, 4).unwrap_or(0)
        ))),
    }
}

/// The residual polynomial of kinds 2 and 3, whose block starts at `at` when the flag after the
/// kind word is 1 (0: the payload has none); returns where the block ends.
fn residual_block(p: &[u8], at: usize, c: &mut TofCalibration) -> Result<usize, CalibrationIssue> {
    match le_u16(p, 2) {
        Some(0) => return Ok(at),
        Some(1) => {}
        v => {
            return Err(CalibrationIssue::Unknown(format!(
                "calibration kind {} with residual flag {v:?}",
                c.kind
            )));
        }
    }
    c.poly_range = (d(p, at + 16)?, d(p, at + 24)?);
    let n = usize::from(
        le_u16(p, at + 34)
            .ok_or_else(|| CalibrationIssue::Damaged("calibration payload cut short".into()))?,
    );
    if n > MAX_POLY {
        return Err(CalibrationIssue::Damaged(format!(
            "residual polynomial of {n} terms"
        )));
    }
    for k in 0..n {
        c.poly.push(d(p, at + 40 + 8 * k)?);
    }
    if n > 0 && !(c.poly_range.0.is_finite() && c.poly_range.1.is_finite()) {
        return Err(CalibrationIssue::Damaged(format!(
            "residual polynomial for m/z {} to {}",
            c.poly_range.0, c.poly_range.1
        )));
    }
    Ok(at + 40 + 8 * n)
}

fn check_tof(c: &TofCalibration) -> Result<(), CalibrationIssue> {
    let ok = [c.delay_ns, c.timebase_ns, c.t0_ns, c.k, c.q, c.shift]
        .iter()
        .all(|v| v.is_finite())
        && c.k > 0.0
        && c.timebase_ns > 0.0
        && c.poly.iter().all(|v| v.is_finite());
    if ok {
        Ok(())
    } else {
        Err(CalibrationIssue::Damaged(
            "time-of-flight calibration with a non-positive K or time base, or non-finite constants".into(),
        ))
    }
}

impl Calibration {
    /// m/z of a (fractional) sample index.
    pub fn mz(&self, index: f64) -> f64 {
        match self {
            Calibration::Tof(c) => c.mz(index),
            Calibration::Ft(c) => {
                let f = c.f_high - index * c.f_high / f64::from(c.n_fft);
                let g = f + c.c2;
                if c.c1 == 0.0 {
                    c.c3 / g
                } else {
                    (c.c3 + (c.c3 * c.c3 + 4.0 * g * c.c1).sqrt()) / (2.0 * g)
                }
            }
        }
    }

    /// Short name for `info` and assurance.
    pub fn name(&self) -> String {
        match self {
            Calibration::Tof(c) => format!("time of flight, kind {}", c.kind),
            Calibration::Ft(_) => "FT-ICR".into(),
        }
    }
}

impl TofCalibration {
    /// m/z of a sample index: `t = delay + timebase · index`, √(m/z) from the quadratic, then
    /// the residual polynomial (kind 3, fading as exp(−d²) outside its range) or the shift
    /// (kind 10).
    pub fn mz(&self, index: f64) -> f64 {
        let t = self.delay_ns + self.timebase_ns * index;
        let k1 = 1e6 / self.k.sqrt();
        // The root of Q x² + k1 x = t − t0 without a difference of nearly equal terms, as the
        // vendor library takes it: the other form is off by up to 4e-9 (relative) for a small Q.
        let dt = t - self.t0_ns;
        let x = 2.0 * dt / (k1 + (k1 * k1 + 4.0 * self.q * dt).sqrt());
        let m = x * x;
        if self.kind == 10 {
            return m - self.shift;
        }
        if self.poly.is_empty() {
            return m;
        }
        // m = mz + p(mz): the vendor library takes one step and iterates only when that leaves an
        // error of 1e-5 Th or more, near the ends of the range (as timsTOF ModelType 2 does).
        let mut mz = m - self.residual(m);
        if (mz + self.residual(mz) - m).abs() >= 1e-5 {
            for _ in 0..200 {
                mz = m - self.residual(mz);
                if (mz + self.residual(mz) - m).abs() <= 1e-14 * m.abs() {
                    break;
                }
            }
        }
        mz
    }

    /// The residual polynomial at `m`, fading as exp(−d²) outside its range.
    fn residual(&self, m: f64) -> f64 {
        let (lo, hi) = self.poly_range;
        let xc = m.clamp(lo.min(hi), hi.max(lo));
        let c = self.poly.iter().rev().fold(0.0, |c, p| c * xc + p);
        let dist = m - xc;
        c * (-dist * dist).exp()
    }
}

/// Temperature drift compensation of the time-of-flight constants.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct DriftSettings {
    /// Reference temperatures 1 and 2.
    pub reference: (f64, f64),
    /// Gradients 1 and 2 (ppm per degree).
    pub gradient: (f64, f64),
    /// Whether compensation is on (`TOF_SwitchTempCompensation`).
    pub enabled: bool,
    /// Whether only temperature 1 is used (`TOF_UseOnlyOneTemperature`).
    pub one_sensor: bool,
}

impl DriftSettings {
    /// The factor K is multiplied (and Q divided) by at temperatures `t`.
    pub fn factor(&self, t: (f64, f64)) -> f64 {
        if !self.enabled {
            return 1.0;
        }
        let mut s = self.gradient.0 * (t.0 - self.reference.0);
        // Without a second gradient there is no second temperature either.
        if !self.one_sensor && self.gradient.1 != 0.0 {
            s += self.gradient.1 * (t.1 - self.reference.1);
        }
        1.0 - 1e-6 * s
    }
}

/// A reference calibration of the acquisition header (kinds 2 and 12): its t0, K, Q and the
/// drift reference temperatures and gradients after the marker `2, 2`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ReferenceCalibration {
    /// Time offset, ns (matches the spectra it belongs to).
    pub t0_ns: f64,
    /// K at the reference temperatures.
    pub k: f64,
    /// Q at the reference temperatures.
    pub q: f64,
    /// Reference temperatures.
    pub reference: (f64, f64),
    /// Gradients (ppm per degree).
    pub gradient: (f64, f64),
}

/// Parse a reference calibration payload.
pub fn parse_reference(p: &[u8]) -> Option<ReferenceCalibration> {
    let kind = le_u16(p, 0)?;
    if kind != 2 && kind != 12 {
        return None;
    }
    let i = find(p, 44, &[2, 0, 2, 0])?;
    let r = ReferenceCalibration {
        t0_ns: le_f64(p, 20)?,
        k: le_f64(p, 28)?,
        q: le_f64(p, 36)?,
        reference: (le_f64(p, i + 4)?, le_f64(p, i + 12)?),
        gradient: (le_f64(p, i + 20)?, le_f64(p, i + 28)?),
    };
    [
        r.t0_ns,
        r.k,
        r.q,
        r.reference.0,
        r.reference.1,
        r.gradient.0,
        r.gradient.1,
    ]
    .iter()
    .all(|v| v.is_finite())
    .then_some(r)
}

/// What `Calibrator.ami` holds. Its layout is `docs/formats/bruker-baf.md` § Calibrator.ami.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Recalibration {
    /// One calibration per spectrum, in the order of the spectra (after a lock-mass calibration
    /// that found lock masses): used as they are.
    PerSpectrum(Vec<TofCalibration>),
    /// The same when the lock mass was lost before the end of the run: the last `without` spectra
    /// have the last calibration, brought to their temperatures with the reference temperatures
    /// and gradients of their polarity.
    LockMassLost {
        /// The calibrations of the spectra up to the last lock mass.
        calibrated: Vec<TofCalibration>,
        /// Number of spectra after it.
        without: usize,
        /// The calibration of each polarity.
        polarities: Vec<PolarityCalibration>,
    },
    /// One calibration per polarity: used at each spectrum's temperatures. Empty when the file
    /// holds no calibration.
    PerPolarity(Vec<PolarityCalibration>),
    /// The older form, with the calibration in force stored as text (micrOTOFcontrol 3.0). The
    /// vendor library does not apply it: pwiz's m/z of MTBLS2 are the acquisition's, 14 ppm
    /// from those of the calibrations in the file.
    Text,
}

/// The calibration of one polarity in `Calibrator.ami`: kinds 2 and 12, the forms at reference
/// temperatures of kinds 3 and 10, or an FT-ICR calibration, which has no temperatures.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PolarityCalibration {
    /// Whether it applies to negative spectra.
    pub negative: bool,
    /// The constants (time of flight: at the reference temperatures, as a kind 3 or 10
    /// calibration).
    pub constants: Calibration,
    /// Reference temperatures (0 for FT-ICR).
    pub reference: (f64, f64),
    /// Gradients (ppm per degree; 0 for FT-ICR).
    pub gradient: (f64, f64),
}

const TAG_FILE: u32 = 0xBFA0_70CD;
const TAG_CURRENT: u32 = 0xBFA3_6DF5;
const TAG_LIST: u32 = 0xBFA0_0001;
const TAG_ENTRY: u32 = 0xBFA1_F2D3;
const TAG_TEXT: u32 = 0xBFAB_271D;
const TAG_SPECTRUM_ENTRY: u32 = 0xBFA4_1C49;

/// Read words of `Calibrator.ami` in order, each of which must have the value the file format
/// gives it.
struct Words<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Words<'a> {
    fn next(&mut self) -> Result<u32, CalibrationIssue> {
        let v = le_u32(self.b, self.at)
            .ok_or_else(|| CalibrationIssue::Damaged("Calibrator.ami is cut short".into()))?;
        self.at += 4;
        Ok(v)
    }

    fn expect(&mut self, want: &[u32]) -> Result<(), CalibrationIssue> {
        for &w in want {
            let at = self.at;
            let v = self.next()?;
            if v != w {
                return Err(CalibrationIssue::Unknown(format!(
                    "Calibrator.ami has {v:#x} at byte {at}, where {w:#x} was expected"
                )));
            }
        }
        Ok(())
    }

    /// A calibration payload: list tag, size, bytes.
    fn payload(&mut self) -> Result<&'a [u8], CalibrationIssue> {
        self.expect(&[TAG_LIST])?;
        let n = self.next()? as usize;
        let p = self
            .at
            .checked_add(n)
            .and_then(|end| self.b.get(self.at..end))
            .ok_or_else(|| CalibrationIssue::Damaged("Calibrator.ami is cut short".into()))?;
        self.at += n;
        Ok(p)
    }
}

/// Parse `Calibrator.ami`.
pub fn parse_calibrator(ami: &[u8]) -> Result<Recalibration, CalibrationIssue> {
    let per_spectrum = per_spectrum(ami)?;
    if let Some((list, 0)) = per_spectrum {
        return Ok(Recalibration::PerSpectrum(list));
    }
    let mut w = Words { b: ami, at: 12 };
    w.expect(&[TAG_FILE])?;
    let version = w.next()?;
    w.at += 1;
    w.expect(&[TAG_CURRENT])?;
    w.next()?;
    w.expect(&[TAG_LIST])?;
    let count = w.next()?;
    let mut out: Vec<PolarityCalibration> = Vec::new();
    for _ in 0..count {
        w.expect(&[TAG_ENTRY, 0x3_0000])?;
        let negative = match w.next()? {
            0 => false,
            1 => true,
            v => {
                return Err(CalibrationIssue::Unknown(format!(
                    "Calibrator.ami has a calibration for polarity {v}"
                )));
            }
        };
        w.expect(&[1, TAG_ENTRY])?;
        let entry_version = w.next()?;
        if version == 1
            && entry_version == 0x2_0000
            && le_u32(ami, w.at) == Some(TAG_TEXT)
            && per_spectrum.is_none()
        {
            return Ok(Recalibration::Text);
        }
        if entry_version != 1 {
            return Err(CalibrationIssue::Unknown(format!(
                "Calibrator.ami has a calibration of version {entry_version:#x}"
            )));
        }
        let c = parse_at_reference(w.payload()?, negative)?;
        if out.iter().any(|o| o.negative == negative) {
            return Err(CalibrationIssue::Unknown(
                "Calibrator.ami has two calibrations for one polarity".into(),
            ));
        }
        out.push(c);
    }
    Ok(match per_spectrum {
        Some((calibrated, without)) => Recalibration::LockMassLost {
            calibrated,
            without,
            polarities: out,
        },
        None => Recalibration::PerPolarity(out),
    })
}

/// The list with one calibration per spectrum, found by the tag of its entries, and the number of
/// spectra after the last calibration. `None` without
/// the list, or when a lock-mass calibration found no lock mass in any spectrum (MSV000081080).
fn per_spectrum(ami: &[u8]) -> Result<Option<(Vec<TofCalibration>, usize)>, CalibrationIssue> {
    // List tag and count come before the first entry.
    let Some(first) = find(ami, 0, &TAG_SPECTRUM_ENTRY.to_le_bytes()).filter(|i| *i >= 8) else {
        return Ok(None);
    };
    let mut w = Words {
        b: ami,
        at: first - 8,
    };
    w.expect(&[TAG_LIST])?;
    let count = w.next()?;
    let (mut out, mut without) = (Vec::<TofCalibration>::new(), 0usize);
    for _ in 0..count {
        w.expect(&[TAG_SPECTRUM_ENTRY, 0x3_0001])?;
        if le_u32(ami, w.at) == Some(0) {
            w.next()?;
            without += 1;
            continue;
        }
        if without > 0 {
            return Err(CalibrationIssue::Unknown(format!(
                "Calibrator.ami has no calibration for {without} spectra before the last that has one"
            )));
        }
        w.expect(&[1])?;
        match parse_payload(w.payload()?)? {
            Calibration::Tof(c) => out.push(c),
            Calibration::Ft(_) => {
                return Err(CalibrationIssue::Unknown(
                    "Calibrator.ami has FT-ICR calibrations".into(),
                ));
            }
        }
    }
    if find(ami, w.at, &TAG_SPECTRUM_ENTRY.to_le_bytes()).is_some() {
        return Err(CalibrationIssue::Unknown(
            "Calibrator.ami has two lists of calibrations per spectrum".into(),
        ));
    }
    Ok((!out.is_empty()).then_some((out, without)))
}

/// Parse the payload of one polarity with everything it holds.
fn parse_at_reference(p: &[u8], negative: bool) -> Result<PolarityCalibration, CalibrationIssue> {
    let kind = match le_u16(p, 0) {
        Some(2) => 3,
        Some(12) => 10,
        Some(0x0101) => {
            return Ok(PolarityCalibration {
                negative,
                constants: parse_payload(p)?,
                reference: (0.0, 0.0),
                gradient: (0.0, 0.0),
            });
        }
        k => {
            return Err(CalibrationIssue::Unknown(format!(
                "Calibrator.ami has a calibration of kind {k:?}"
            )));
        }
    };
    let mut c = TofCalibration {
        kind,
        delay_ns: d(p, 4)?,
        timebase_ns: d(p, 12)?,
        t0_ns: d(p, 20)?,
        k: d(p, 28)?,
        q: d(p, 36)?,
        poly: Vec::new(),
        poly_range: (0.0, 0.0),
        shift: 0.0,
        temperatures: None,
    };
    let from = if kind == 3 {
        residual_block(p, 68, &mut c)?
    } else {
        if d(p, 44)? != 0.0 {
            return Err(CalibrationIssue::Unknown(
                "a kind-12 calibration with a non-zero sixth constant".into(),
            ));
        }
        c.shift = d(p, 52)?;
        60
    };
    check_tof(&c)?;
    let (reference, gradient) = if let Some(i) = find(p, from, &[2, 0, 2, 0]) {
        (
            (d(p, i + 4)?, d(p, i + 12)?),
            (d(p, i + 20)?, d(p, i + 28)?),
        )
    } else if kind == 3 {
        // One temperature only (otofControl 3.2, MSV000092141).
        ((d(p, 52)?, 0.0), (d(p, 60)?, 0.0))
    } else {
        return Err(CalibrationIssue::Unknown(
            "a kind-12 calibration without reference temperatures".into(),
        ));
    };
    if ![reference.0, reference.1, gradient.0, gradient.1]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(CalibrationIssue::Damaged(
            "non-finite reference temperatures".into(),
        ));
    }
    Ok(PolarityCalibration {
        negative,
        constants: Calibration::Tof(c),
        reference,
        gradient,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tof_and_ft_formulas() {
        // With Q = 0 and no polynomial: √m = (t − t0) / k1.
        let c = TofCalibration {
            kind: 3,
            delay_ns: 0.0,
            timebase_ns: 1.0,
            t0_ns: 0.0,
            k: 1e12, // k1 = 1
            q: 0.0,
            poly: Vec::new(),
            poly_range: (0.0, 0.0),
            shift: 0.0,
            temperatures: None,
        };
        assert_eq!(c.mz(10.0), 100.0);
        // A constant residual of 1 inside [0, 200]; it fades outside.
        let mut p = c.clone();
        p.poly = vec![1.0];
        p.poly_range = (0.0, 50.0);
        assert_eq!(p.mz(5.0), 24.0);
        assert!((p.mz(10.0) - (100.0 - (-(50.0f64 * 50.0)).exp())).abs() < 1e-12);
        let mut s = c.clone();
        s.kind = 10;
        s.shift = 0.5;
        assert_eq!(s.mz(10.0), 99.5);
        let quadratic = Calibration::Ft(FtCalibration {
            c1: 1e6,
            c2: 0.0,
            c3: 1e6,
            n_fft: 4,
            f_high: 1000.0,
        });
        let m = quadratic.mz(0.0);
        assert!((1e6 / m + 1e6 / (m * m) - 1000.0).abs() < 1e-9);
        let ft = Calibration::Ft(FtCalibration {
            c1: 0.0,
            c2: 0.0,
            c3: 1e6,
            n_fft: 4,
            f_high: 1000.0,
        });
        assert_eq!(ft.mz(2.0), 2000.0);
        let drift = DriftSettings {
            reference: (30.0, 30.0),
            gradient: (2.0, 1.0),
            enabled: true,
            one_sensor: false,
        };
        assert!((drift.factor((31.0, 32.0)) - (1.0 - 4e-6)).abs() < 1e-15);
    }

    #[test]
    fn payloads() {
        let mut p = vec![0u8; 140];
        p[0..2].copy_from_slice(&3u16.to_le_bytes());
        for (at, v) in [
            (4, 1.0f64),
            (12, 0.5),
            (20, 2.0),
            (28, 1e8),
            (36, 0.0),
            (72, 10.0),
            (80, 900.0),
        ] {
            p[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        p[2..4].copy_from_slice(&1u16.to_le_bytes());
        p[88..90].copy_from_slice(&1u16.to_le_bytes());
        p[90..92].copy_from_slice(&1u16.to_le_bytes());
        p[96..104].copy_from_slice(&0.25f64.to_le_bytes());
        let Ok(Calibration::Tof(c)) = parse_payload(&p) else {
            panic!("kind 3")
        };
        assert_eq!(
            (c.poly.clone(), c.poly_range, c.temperatures),
            (vec![0.25], (10.0, 900.0), None)
        );
        let mut one = p.clone();
        one[48..56].copy_from_slice(&33.5f64.to_le_bytes());
        let Ok(Calibration::Tof(c)) = parse_payload(&one) else {
            panic!("one temperature")
        };
        let (first, second) = c.temperatures.unwrap();
        assert!(first == 33.5 && second.is_nan());
        let mut bad = p.clone();
        bad[28..36].copy_from_slice(&(-1.0f64).to_le_bytes());
        assert!(matches!(
            parse_payload(&bad),
            Err(CalibrationIssue::Damaged(_))
        ));
        assert!(matches!(
            parse_payload(&[7, 0, 1, 0, 0, 0, 0, 0]),
            Err(CalibrationIssue::Unknown(_))
        ));
        assert!(parse_payload(&p[..50]).is_err());
    }
}
