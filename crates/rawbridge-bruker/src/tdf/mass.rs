//! Bruker `MzCalibration` ModelTypes 1 and 2 and the timsrust-compatible linear m/z scale.
use crate::tdf::{Error, Result, field, invalid};

/// One `MzCalibration` row, typed. Column names follow the TDF schema.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MzCalibration {
    pub id: u64,
    pub model_type: i64,
    pub digitizer_timebase: f64,
    pub digitizer_delay: f64,
    /// Calibration temperatures matched against `Frames.T1` and `Frames.T2`.
    pub t1: f64,
    pub t2: f64,
    /// Drift of `C1`, in ppm per degree of `T1` and `T2`.
    pub dc1: f64,
    pub dc2: f64,
    pub c0: f64,
    pub c1: f64,
    pub c2: f64,
    pub c3: f64,
    pub c4: f64,
    /// `C5` to `C14`, present in TSF schemas. ModelType 2 reads them; a missing
    /// column is `None`.
    pub c5_to_c14: [Option<f64>; 10],
}

/// The mass calibration of one frame, as computed by Bruker's
/// `tims_index_to_mz` / `tsf_index_to_mz` and their inverses.
///
/// ModelType 1 (TDF and TSF):
///
/// ```text
/// t      = DigitizerDelay + tof_index * DigitizerTimebase
/// C1'    = C1 * (1 + (dC1 * (T1 - frame T1) + dC2 * (T2 - frame T2)) / 1e6)
/// r      = C1 / C1'
/// m      = mz + C4
/// t - C0 = 1e6 * sqrt(m / C1') + r * (C2 * m + C3 * m^1.5)
/// ```
///
/// ModelType 2 has the same core without the `C3` and `C4` terms (those columns repeat `C0` and
/// `C2`), with `m = mz + P(x) * exp(-(mz - x)^2)`, where `x = clamp(mz, C5, C6)` and
/// `P(x) = sum C(8+k) x^k`, `k < C7`: a polynomial fitted on `[C5, C6]` that fades as a Gaussian
/// of unit width (in Th) outside it. The SDK solves this for `mz` with one step,
/// `mz = m - P(x) * exp(-(m - x)^2)`, and only iterates if that leaves an error of 1e-5 Th or more.
///
/// ModelType 2 is reconstructed from SDK output, not a specification: ProteoWizard's output for
/// public runs and for copies with simple polynomials agrees to 1.5e-10 Th for real corrections.
/// For a correction above `sqrt(e) / 2` (0.82) Th the SDK widens the Gaussian;
/// real corrections are a few mTh, so such rows are refused, as are rows where `C3`/`C4` differ
/// from `C0`/`C2`.
///
/// m/z to TOF is closed form. TOF to m/z solves the cubic in `sqrt(m)` by Newton iteration, and
/// ModelType 2's `mz` as above. ModelType 1 agrees with libtimsdata to better
/// than 0.001 ppm on real calibrations (see `tests/fixtures/tdf/mz_calibration_sdk.json`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MzModel {
    timebase: f64,
    delay: f64,
    c0: f64,
    c4: f64,
    /// Coefficients of `sqrt(m)`, `m` and `m^1.5` in `t - C0`.
    a1: f64,
    a2: f64,
    a3: f64,
    correction: Option<Correction>,
}

/// The ModelType 2 polynomial correction.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Correction {
    lower: f64,
    upper: f64,
    terms: usize,
    coefficients: [f64; MAX_STATE_TERMS],
}

/// Most polynomial terms of an acquisition's ModelType 2 row (`C8` to `C14`), and of a row in
/// `calibration.sqlite` (`C8` to `C18`, the most seen in public files).
const MAX_TERMS: usize = 7;
const MAX_STATE_TERMS: usize = 11;

impl Correction {
    /// From columns `C5` and up, given by index.
    fn new(max_terms: usize, get: impl Fn(usize) -> Result<Option<f64>>) -> Result<Self> {
        let column = |i: usize| {
            get(i)?.ok_or_else(|| {
                field(
                    invalid("missing ModelType 2 coefficient"),
                    "MzCalibration",
                    &format!("C{i}"),
                )
            })
        };
        let (lower, upper, terms) = (column(5)?, column(6)?, column(7)?);
        if !(lower.is_finite() && upper.is_finite() && lower < upper) {
            return Err(field(
                invalid("invalid ModelType 2 correction range"),
                "MzCalibration",
                "C5",
            ));
        }
        if terms.fract() != 0.0 || !(0.0..=max_terms as f64).contains(&terms) {
            return Err(field(
                invalid(format!(
                    "ModelType 2 term count must be an integer from 0 to {max_terms}"
                )),
                "MzCalibration",
                "C7",
            ));
        }
        let terms = terms as usize;
        let mut coefficients = [0.0; MAX_STATE_TERMS];
        for (k, value) in coefficients.iter_mut().enumerate().take(terms) {
            *value = column(8 + k)?;
            if !value.is_finite() {
                return Err(field(
                    invalid("nonfinite ModelType 2 coefficient"),
                    "MzCalibration",
                    &format!("C{}", 8 + k),
                ));
            }
        }
        let correction = Self {
            lower,
            upper,
            terms,
            coefficients,
        };
        // Beyond this the SDK fades the correction more slowly than modelled here.
        if [lower, upper]
            .iter()
            .any(|&m| correction.offset(m).abs() > 0.8)
        {
            return Err(field(
                Error::Unsupported("m/z ModelType 2 with a correction above 0.8 Th".into()),
                "MzCalibration",
                "C8",
            ));
        }
        Ok(correction)
    }

    /// Uncorrected minus corrected m/z, at the corrected m/z `mz`.
    fn offset(&self, mz: f64) -> f64 {
        let x = mz.clamp(self.lower, self.upper);
        let p = self.coefficients[..self.terms]
            .iter()
            .rev()
            .fold(0.0, |sum, c| sum * x + c);
        p * (-(mz - x) * (mz - x)).exp()
    }

    /// Error of `mz` as the corrected m/z of the uncorrected `m`.
    fn residual(&self, m: f64, mz: f64) -> f64 {
        mz + self.offset(mz) - m
    }

    /// The corrected m/z of the uncorrected `m`, as the SDK computes it.
    fn correct(&self, m: f64) -> Result<f64> {
        let mut mz = m - self.offset(m);
        if self.residual(m, mz).abs() < STEP_TOLERANCE {
            return Ok(mz);
        }
        // The offset varies by at most a few parts in 100 per Th, so this converges fast.
        for _ in 0..200 {
            mz = m - self.offset(mz);
            if self.residual(m, mz).abs() <= 1e-14 * m.abs() {
                return Ok(mz);
            }
        }
        if self.residual(m, mz).abs() <= 1e-9 {
            return Ok(mz);
        }
        Err(invalid("m/z correction does not converge"))
    }

    /// The uncorrected m/z that [`Self::correct`] takes to `mz`.
    fn uncorrect(&self, mz: f64) -> f64 {
        // The one-step branch: `m = mz + offset(m)`.
        let mut m = mz;
        for _ in 0..200 {
            let next = mz + self.offset(m);
            let step = next - m;
            m = next;
            if step.abs() <= 1e-15 * m.abs() {
                break;
            }
        }
        if self.residual(m, mz).abs() < STEP_TOLERANCE {
            m
        } else {
            mz + self.offset(mz)
        }
    }
}

/// Error in Th above which the SDK iterates a ModelType 2 correction (between 5.4e-6 and
/// 1.16e-5 at m/z 260, 7.0e-6 and 1.8e-5 over m/z 400 to 1250).
const STEP_TOLERANCE: f64 = 1e-5;

impl MzModel {
    /// Model for a frame recorded at temperatures `frame_t1` and `frame_t2`.
    pub fn new(calibration: &MzCalibration, frame_t1: f64, frame_t2: f64) -> Result<Self> {
        let c = calibration;
        let correction = match c.model_type {
            1 => None,
            2 => {
                if c.c3 != c.c0 || c.c4 != c.c2 {
                    return Err(field(
                        Error::Unsupported(
                            "m/z ModelType 2 with C3/C4 differing from C0/C2".into(),
                        ),
                        "MzCalibration",
                        "C3",
                    ));
                }
                Some(Correction::new(MAX_TERMS, |i| Ok(c.c5_to_c14[i - 5]))?)
            }
            other => {
                return Err(field(
                    Error::Unsupported(format!("m/z ModelType {other} (only 1 and 2 are known)")),
                    "MzCalibration",
                    "ModelType",
                ));
            }
        };
        let (c3, c4) = if correction.is_some() {
            (0.0, 0.0)
        } else {
            (c.c3, c.c4)
        };
        let values = [
            c.digitizer_timebase,
            c.digitizer_delay,
            c.t1,
            c.t2,
            c.dc1,
            c.dc2,
            c.c0,
            c.c1,
            c.c2,
            c3,
            c4,
            frame_t1,
            frame_t2,
        ];
        if values.iter().any(|v| !v.is_finite()) {
            return Err(field(
                invalid("nonfinite m/z calibration or frame temperature"),
                "MzCalibration",
                "C0",
            ));
        }
        let c1 = c.c1 * (1.0 + (c.dc1 * (c.t1 - frame_t1) + c.dc2 * (c.t2 - frame_t2)) / 1e6);
        if c.digitizer_timebase <= 0.0 || c.c1 <= 0.0 || c1 <= 0.0 || !c1.is_finite() {
            return Err(field(
                invalid("invalid m/z calibration scale"),
                "MzCalibration",
                "C1",
            ));
        }
        let ratio = c.c1 / c1;
        Ok(Self {
            timebase: c.digitizer_timebase,
            delay: c.digitizer_delay,
            c0: c.c0,
            c4,
            a1: 1e6 / c1.sqrt(),
            a2: c.c2 * ratio,
            a3: c3 * ratio,
            correction,
        })
    }

    /// Model of a `FrameMzCalibration` row of `calibration.sqlite`. The row is fitted to its
    /// frame, so there is no temperature term. In ModelType 2 rows `C3` repeats `C0` and `C4` is
    /// a reference value of `C2`, equal to it to 2e-6 (relative) in every public file read; the
    /// SDK does not use it.
    pub(crate) fn of_frame(
        model_type: i64,
        timebase: f64,
        delay: f64,
        column: impl Fn(&str) -> Result<Option<f64>>,
    ) -> Result<Self> {
        const TABLE: &str = "FrameMzCalibration";
        let get = |name: &str| {
            column(name)?.ok_or_else(|| field(invalid("missing coefficient"), TABLE, name))
        };
        let (c0, c1, c2) = (get("C0")?, get("C1")?, get("C2")?);
        let (c3, c4) = (get("C3")?, get("C4")?);
        let (c3, c4, correction) = match model_type {
            1 => (c3, c4, None),
            2 if c3 == c0 && (c4 - c2).abs() <= 1e-9 + 1e-5 * c2.abs() => {
                let correction = Correction::new(MAX_STATE_TERMS, |i| column(&format!("C{i}")))?;
                (0.0, 0.0, Some(correction))
            }
            2 => {
                return Err(field(
                    Error::Unsupported("m/z ModelType 2 with C3/C4 differing from C0/C2".into()),
                    TABLE,
                    "C3",
                ));
            }
            other => {
                return Err(field(
                    Error::Unsupported(format!("m/z ModelType {other} (only 1 and 2 are known)")),
                    TABLE,
                    "ModelType",
                ));
            }
        };
        if [timebase, delay, c0, c1, c2, c3, c4]
            .iter()
            .any(|v| !v.is_finite())
            || timebase <= 0.0
            || c1 <= 0.0
        {
            return Err(field(invalid("invalid m/z calibration scale"), TABLE, "C1"));
        }
        Ok(Self {
            timebase,
            delay,
            c0,
            c4,
            a1: 1e6 / c1.sqrt(),
            a2: c2,
            a3: c3,
            correction,
        })
    }

    /// m/z of a (possibly fractional) TOF index.
    pub fn mz(&self, tof_index: f64) -> Result<f64> {
        let flight = tof_index * self.timebase + self.delay - self.c0;
        if !flight.is_finite() || flight <= 0.0 {
            return Err(invalid("TOF index is outside the m/z calibration domain"));
        }
        let (a1, a2, a3) = (self.a1, self.a2, self.a3);
        // Stable root of the quadratic part, then Newton steps for the m^1.5 term.
        let discriminant = a1 * a1 + 4.0 * a2 * flight;
        let mut x = if discriminant > 0.0 {
            2.0 * flight / (a1 + discriminant.sqrt())
        } else {
            flight / a1
        };
        for _ in 0..64 {
            let value = ((a3 * x + a2) * x + a1) * x - flight;
            let slope = (3.0 * a3 * x + 2.0 * a2) * x + a1;
            if slope.is_nan() || slope <= 0.0 {
                return Err(invalid(
                    "m/z calibration is not monotonic at this TOF index",
                ));
            }
            let step = value / slope;
            x -= step;
            if step.abs() <= 1e-15 * x.abs() {
                break;
            }
        }
        let mut mz = x * x - self.c4;
        if let Some(correction) = &self.correction {
            mz = correction.correct(mz)?;
        }
        if !mz.is_finite() || x <= 0.0 || mz <= 0.0 {
            return Err(invalid("invalid calibrated m/z"));
        }
        Ok(mz)
    }

    /// Fractional TOF index of an m/z value, the inverse of [`MzModel::mz`].
    pub fn tof_index(&self, mz: f64) -> Result<f64> {
        let mut m = mz + self.c4;
        if let Some(correction) = &self.correction {
            m = correction.uncorrect(mz);
        }
        if !m.is_finite() || m <= 0.0 {
            return Err(invalid("m/z is outside the calibration domain"));
        }
        let x = m.sqrt();
        let flight = ((self.a3 * x + self.a2) * x + self.a1) * x;
        let tof = (flight + self.c0 - self.delay) / self.timebase;
        if !tof.is_finite() {
            return Err(invalid("invalid calibrated TOF index"));
        }
        Ok(tof)
    }
}

/// The uncalibrated m/z scale of timsrust 0.6 (`Tof2MzConverter::from_boundaries`).
///
/// `sqrt(m/z)` is linear in the TOF index from `mz_min` at index 0 to `mz_max` at
/// `tof_max_index`. [`crate::tdf::TdfReader::linear_mz_scale`] builds it from
/// GlobalMetadata exactly as timsrust does. Kept for output compatibility only;
/// [`MzModel`] gives calibrated masses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearMzScale {
    intercept: f64,
    slope: f64,
}

impl LinearMzScale {
    pub fn new(mz_min: f64, mz_max: f64, tof_max_index: u32) -> Result<Self> {
        let intercept = mz_min.sqrt();
        let slope = (mz_max.sqrt() - intercept) / f64::from(tof_max_index);
        if !intercept.is_finite() || !slope.is_finite() || slope <= 0.0 {
            return Err(invalid("invalid m/z acquisition range"));
        }
        Ok(Self { intercept, slope })
    }

    pub fn mz(&self, tof_index: f64) -> f64 {
        let root = self.intercept + self.slope * tof_index;
        root * root
    }

    /// Fractional TOF index. timsrust truncates this to an integer.
    pub fn tof_index(&self, mz: f64) -> f64 {
        (mz.sqrt() - self.intercept) / self.slope
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calibration() -> MzCalibration {
        MzCalibration {
            id: 1,
            model_type: 1,
            digitizer_timebase: 0.2,
            digitizer_delay: 24864.0,
            t1: 25.5,
            t2: 26.2,
            dc1: 77.0,
            dc2: -3.7,
            c0: 313.6,
            c1: 157424.0,
            c2: 0.01,
            c3: 0.02,
            c4: 0.3,
            c5_to_c14: [None; 10],
        }
    }

    const SDK_POINTS: [(f64, f64); 8] = [
        (221.5, 20.155193851563446),
        (77259.97916666667, 111.04787914506481),
        (78425.64772727272, 112.98545043063426),
        (227807.9090909091, 499.86573762004514),
        (331255.0294117647, 928.991931919409),
        (331486.875, 930.1019414903158),
        (331749.01666666666, 931.3590318575407),
        (400391.14, 1289.3342981641363),
    ];

    /// The urine TSF run's ModelType 2 row.
    fn model_type_2() -> MzCalibration {
        MzCalibration {
            id: 1,
            model_type: 2,
            digitizer_timebase: 0.2,
            digitizer_delay: 11713.6,
            t1: 26.033650228332323,
            t2: 31.759732732508898,
            dc1: 20.0,
            dc2: 0.0,
            c0: 321.6281669619091,
            c1: 154106.10635395756,
            c2: 0.0010977838105375988,
            c3: 321.6281669619091,
            c4: 0.0010977838105375988,
            c5_to_c14: [
                Some(111.985626),
                Some(929.834709),
                Some(7.0),
                Some(-0.008000452158366601),
                Some(0.00011161355141355055),
                Some(-5.29643113538779e-07),
                Some(1.2037715403038465e-09),
                Some(-1.4397727161577292e-12),
                Some(8.502506375101492e-16),
                Some(-1.8370479745732004e-19),
            ],
        }
    }

    #[test]
    fn model_type_2_matches_sdk_centroids() {
        // Frame 1 of timsTOF_autoMSMS_Urine_50s_neg.d: line index, SDK m/z
        // (ProteoWizard Reader_Bruker_Test.data mzML), below, inside and above [C5, C6].
        let model = MzModel::new(&model_type_2(), 26.048285014622895, 31.906942058709145).unwrap();
        for (index, sdk) in SDK_POINTS {
            let mz = model.mz(index).unwrap();
            assert!(((mz - sdk) / sdk).abs() < 1e-9, "{index}: {mz} vs {sdk}");
            assert!((model.tof_index(mz).unwrap() - index).abs() < 1e-6);
        }
    }

    #[test]
    fn model_type_2_rejects_unverified_rows() {
        let mut c = model_type_2();
        c.c3 = 0.0;
        assert_eq!(
            MzModel::new(&c, 26.0, 31.0).unwrap_err().kind(),
            crate::tdf::ErrorKind::Unsupported
        );
        let mut c = model_type_2();
        c.c5_to_c14[2] = Some(8.0);
        assert!(MzModel::new(&c, 26.0, 31.0).is_err());
        let mut c = model_type_2();
        c.c5_to_c14[9] = None;
        assert!(MzModel::new(&c, 26.0, 31.0).is_err());
    }

    /// Column of the `FrameMzCalibration` row of frame 1602 of MassIVE MSV000096291
    /// `MIND_P7F6_spiked_JB1_1to1_inj3_P1-A-3_1_744.d` (`calibration.sqlite`, state 1).
    fn state_row(name: &str) -> Option<f64> {
        Some(match name {
            "C0" | "C3" => 313.2074834233835,
            "C1" => 154165.97378696525,
            "C2" => -0.0015613931381274764,
            "C4" => -0.0015613927707931114,
            "C5" => 89.976644,
            "C6" => 1247.762845,
            "C7" => 7.0,
            "C8" => 0.0025791662266985457,
            "C9" => -2.8074829258251286e-05,
            "C10" => 1.0337675445489378e-07,
            "C11" => -1.9372135440385434e-10,
            "C12" => 1.3446442802349336e-13,
            "C13" => 4.231521060890393e-17,
            "C14" => -5.722448400707543e-20,
            _ => return None,
        })
    }

    #[test]
    fn calibration_state_rows_match_the_sdk() {
        // TOF index, m/z of ProteoWizard 3.0.26121: inside [C5, C6], just above C6 where one step
        // is enough, then two where the SDK iterates, then one step again.
        let model = MzModel::of_frame(2, 0.2, 11703.0, |name| Ok(state_row(name))).unwrap();
        for (index, sdk) in [
            (163710.0, 300.2629799455139),
            (392870.0, 1247.803745813636),
            (392954.0, 1248.2676183584151),
            (392986.0, 1248.4437545662154),
            (393314.0, 1250.258473377679),
        ] {
            let mz = model.mz(index).unwrap();
            assert!((mz - sdk).abs() < 1e-9, "{index}: {mz} vs {sdk}");
            assert!((model.tof_index(mz).unwrap() - index).abs() < 1e-6);
        }
    }

    #[test]
    fn calibration_state_rows_fail_closed() {
        let with = |column: &'static str, value: Option<f64>, model: i64| {
            MzModel::of_frame(model, 0.2, 11703.0, |name| {
                Ok(if name == column {
                    value
                } else {
                    state_row(name)
                })
            })
            .map_err(|e| e.kind())
        };
        use crate::tdf::ErrorKind::{CorruptData, Unsupported};
        assert_eq!(with("", None, 4).unwrap_err(), Unsupported);
        assert_eq!(with("C3", Some(0.0), 2).unwrap_err(), Unsupported);
        assert_eq!(with("C4", Some(0.001), 2).unwrap_err(), Unsupported);
        assert_eq!(with("C8", Some(1.0), 2).unwrap_err(), Unsupported);
        assert_eq!(with("C1", None, 2).unwrap_err(), CorruptData);
        assert_eq!(with("C1", Some(-1.0), 2).unwrap_err(), CorruptData);
        assert_eq!(with("C2", Some(f64::NAN), 1).unwrap_err(), CorruptData);
        assert_eq!(with("C7", Some(12.0), 2).unwrap_err(), CorruptData);
        assert_eq!(with("C7", Some(8.0), 2).unwrap_err(), CorruptData);
    }

    #[test]
    fn inverse_round_trips_with_all_terms() {
        let model = MzModel::new(&calibration(), 25.6, 27.6).unwrap();
        for tof in [0.0, 1.0, 1234.5, 100_000.0, 400_000.0] {
            let mz = model.mz(tof).unwrap();
            assert!((model.tof_index(mz).unwrap() - tof).abs() < 1e-6);
        }
    }

    #[test]
    fn rejects_unknown_models_and_domains() {
        let mut c = calibration();
        c.model_type = 3;
        assert_eq!(
            MzModel::new(&c, 25.0, 25.0).unwrap_err().kind(),
            crate::tdf::ErrorKind::Unsupported
        );
        let model = MzModel::new(&calibration(), 25.6, 27.6).unwrap();
        assert!(model.mz(-1e9).is_err());
        assert!(model.mz(f64::NAN).is_err());
        assert!(model.tof_index(-1.0).is_err());
        let mut c = calibration();
        c.c1 = -1.0;
        assert!(MzModel::new(&c, 25.0, 25.0).is_err());
        assert!(MzModel::new(&calibration(), f64::NAN, 25.0).is_err());
    }

    #[test]
    fn linear_scale_round_trips() {
        let scale = LinearMzScale::new(95.0, 1705.0, 397_888).unwrap();
        assert!((scale.mz(0.0) - 95.0).abs() < 1e-9);
        assert!((scale.mz(397_888.0) - 1705.0).abs() < 1e-9);
        assert!((scale.tof_index(scale.mz(200_000.0)) - 200_000.0).abs() < 1e-6);
    }
}
