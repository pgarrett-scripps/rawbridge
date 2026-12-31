//! The spectrum a search engine reads: peaks plus the metadata it needs, nothing else.

use serde::{Deserialize, Serialize};

/// Scan polarity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// Positive ion mode.
    Positive,
    /// Negative ion mode.
    Negative,
    /// The file does not say.
    #[default]
    Unknown,
}

/// The unit of an ion mobility value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum IonMobilityUnit {
    /// Inverse reduced ion mobility 1/K0, in V·s/cm² (Bruker timsTOF).
    InverseK0VsPerCm2,
    /// Drift time in milliseconds (Waters, Agilent drift-tube IMS).
    DriftTimeMs,
}

/// One ion mobility value with its unit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IonMobility {
    /// The value, in `unit`.
    pub value: f64,
    /// Its unit.
    pub unit: IonMobilityUnit,
}

/// A per-peak ion mobility array, parallel to [`Spectrum::mz`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IonMobilityArray {
    /// One value per peak, in `unit`.
    pub values: Vec<f64>,
    /// Their unit.
    pub unit: IonMobilityUnit,
}

/// The m/z range a scanning quadrupole passed when each peak was recorded, parallel to
/// [`Spectrum::mz`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct QuadrupoleRangeArray {
    /// Lower end of the range, in m/z, one per peak.
    pub lower: Vec<f64>,
    /// Upper end of the range, in m/z, one per peak.
    pub upper: Vec<f64>,
}

/// A dissociation method applied to a precursor.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Dissociation {
    /// Collision-induced dissociation (resonance, ion trap).
    Cid,
    /// Beam-type CID, HCD.
    Hcd,
    /// Electron transfer dissociation.
    Etd,
    /// Electron capture dissociation.
    Ecd,
    /// Electron activated dissociation.
    Ead,
    /// Ultraviolet photodissociation.
    Uvpd,
    /// Infrared multiphoton dissociation.
    Irmpd,
    /// Supplemental CID (ETciD).
    SupplementalCid,
    /// Supplemental beam-type CID (EThcD).
    SupplementalHcd,
    /// Another method, by its PSI-MS name.
    Other(String),
}

/// The mass analyzer that recorded a spectrum: the last analyzer of the spectrum's instrument
/// configuration (the one msconvert writes as the scan's `instrumentConfigurationRef`), so a
/// Q-TOF scan is [`Tof`](Self::Tof), an Orbitrap Fusion ITMS scan an ion trap and its FTMS scan
/// [`Orbitrap`](Self::Orbitrap). Each value is a PSI-MS mass analyzer type term
/// ([`accession`](Self::accession), [`name`](Self::name)).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MassAnalyzer {
    /// MS:1000484 orbitrap.
    Orbitrap,
    /// MS:1000079 fourier transform ion cyclotron resonance (FT-ICR).
    Fticr,
    /// MS:1000084 time-of-flight.
    Tof,
    /// MS:1003379 asymmetric track lossless time-of-flight analyzer (Thermo Astral).
    Astral,
    /// MS:1000081 quadrupole.
    Quadrupole,
    /// MS:1000082 quadrupole ion trap (3D ion trap).
    QuadrupoleIonTrap,
    /// MS:1000083 radial ejection linear ion trap (Thermo LTQ, ITMS scans).
    RadialEjectionLinearIonTrap,
    /// MS:1000078 axial ejection linear ion trap (SCIEX QTRAP).
    AxialEjectionLinearIonTrap,
    /// MS:1000291 linear ion trap.
    LinearIonTrap,
    /// MS:1000264 ion trap.
    IonTrap,
    /// MS:1000080 magnetic sector.
    MagneticSector,
    /// Another PSI-MS mass analyzer type term.
    Other {
        /// Its accession, e.g. `MS:1000288`.
        accession: String,
        /// Its name, e.g. `cyclotron`.
        name: String,
    },
}

impl MassAnalyzer {
    /// Every variant but `Other`.
    const KNOWN: [MassAnalyzer; 11] = [
        MassAnalyzer::Orbitrap,
        MassAnalyzer::Fticr,
        MassAnalyzer::Tof,
        MassAnalyzer::Astral,
        MassAnalyzer::Quadrupole,
        MassAnalyzer::QuadrupoleIonTrap,
        MassAnalyzer::RadialEjectionLinearIonTrap,
        MassAnalyzer::AxialEjectionLinearIonTrap,
        MassAnalyzer::LinearIonTrap,
        MassAnalyzer::IonTrap,
        MassAnalyzer::MagneticSector,
    ];

    /// The analyzer for a PSI-MS accession (`name` is kept for an accession without a variant).
    pub fn from_accession(accession: &str, name: &str) -> MassAnalyzer {
        Self::KNOWN
            .into_iter()
            .find(|m| m.accession() == accession)
            .unwrap_or_else(|| MassAnalyzer::Other {
                accession: accession.to_string(),
                name: name.to_string(),
            })
    }

    /// PSI-MS accession, e.g. `MS:1000484`.
    pub fn accession(&self) -> &str {
        match self {
            MassAnalyzer::Orbitrap => "MS:1000484",
            MassAnalyzer::Fticr => "MS:1000079",
            MassAnalyzer::Tof => "MS:1000084",
            MassAnalyzer::Astral => "MS:1003379",
            MassAnalyzer::Quadrupole => "MS:1000081",
            MassAnalyzer::QuadrupoleIonTrap => "MS:1000082",
            MassAnalyzer::RadialEjectionLinearIonTrap => "MS:1000083",
            MassAnalyzer::AxialEjectionLinearIonTrap => "MS:1000078",
            MassAnalyzer::LinearIonTrap => "MS:1000291",
            MassAnalyzer::IonTrap => "MS:1000264",
            MassAnalyzer::MagneticSector => "MS:1000080",
            MassAnalyzer::Other { accession, .. } => accession,
        }
    }

    /// PSI-MS term name, e.g. `orbitrap`.
    pub fn name(&self) -> &str {
        match self {
            MassAnalyzer::Orbitrap => "orbitrap",
            MassAnalyzer::Fticr => "fourier transform ion cyclotron resonance",
            MassAnalyzer::Tof => "time-of-flight",
            MassAnalyzer::Astral => "asymmetric track lossless time-of-flight analyzer",
            MassAnalyzer::Quadrupole => "quadrupole",
            MassAnalyzer::QuadrupoleIonTrap => "quadrupole ion trap",
            MassAnalyzer::RadialEjectionLinearIonTrap => "radial ejection linear ion trap",
            MassAnalyzer::AxialEjectionLinearIonTrap => "axial ejection linear ion trap",
            MassAnalyzer::LinearIonTrap => "linear ion trap",
            MassAnalyzer::IonTrap => "ion trap",
            MassAnalyzer::MagneticSector => "magnetic sector",
            MassAnalyzer::Other { name, .. } => name,
        }
    }

    /// True for the ion traps (3D, linear and the generic term); not the Orbitrap or FT-ICR.
    pub fn is_ion_trap(&self) -> bool {
        matches!(
            self,
            MassAnalyzer::QuadrupoleIonTrap
                | MassAnalyzer::RadialEjectionLinearIonTrap
                | MassAnalyzer::AxialEjectionLinearIonTrap
                | MassAnalyzer::LinearIonTrap
                | MassAnalyzer::IonTrap
        )
    }
}

/// The kind of scan a spectrum comes from: a PSI-MS spectrum type term (MS:1000559).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SpectrumType {
    /// MS:1000579 MS1 spectrum.
    Ms1,
    /// MS:1000580 MSn spectrum.
    Msn,
    /// MS:1000582 SIM spectrum: selected ion monitoring, a narrow m/z range around chosen ions. Its MS
    /// level is 1, but it is no survey scan.
    Sim,
    /// MS:1000583 SRM spectrum: selected reaction monitoring.
    Srm,
    /// MS:1000581 CRM spectrum: consecutive reaction monitoring.
    Crm,
    /// MS:1000341 precursor ion spectrum.
    PrecursorIon,
    /// MS:1000326 constant neutral loss spectrum.
    ConstantNeutralLoss,
    /// MS:1000325 constant neutral gain spectrum.
    ConstantNeutralGain,
    /// MS:1000928 calibration spectrum.
    Calibration,
    /// MS:1000804 electromagnetic radiation spectrum, of a diode array detector.
    ElectromagneticRadiation,
    /// MS:1000806 absorption spectrum.
    Absorption,
    /// MS:1000805 emission spectrum.
    Emission,
    /// Another spectrum type, by its PSI-MS name.
    Other(String),
}

/// One precursor of an MSn spectrum.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Precursor {
    /// Selected ion m/z (the monoisotopic m/z when the instrument refined it).
    ///
    /// `None` when no ion was selected: all-ion fragmentation (Waters MSe, HDMSe and SONAR, Agilent
    /// All Ions, Mobilion, Bruker bbCID, Thermo AIF), where the isolation window covers the whole scan
    /// window or, on Thermo, the whole range of the survey scan;
    /// UIMF, which records no isolation; and precursor ion and constant neutral loss scans, which have
    /// no isolation target either. msconvert's mzML, and `rawbridge convert`'s, has a placeholder
    /// there: the middle of that range, the product ion or the loss.
    ///
    /// For a data-independent scan of a narrower window (SCIEX SWATH) it is the centre of the
    /// isolation window, not the m/z of an ion.
    pub selected_mz: Option<f64>,
    /// Isolation window target m/z.
    pub isolation_target_mz: Option<f64>,
    /// Isolation window lower offset from the target, in m/z (positive number).
    pub isolation_lower_offset: Option<f64>,
    /// Isolation window upper offset from the target, in m/z (positive number).
    pub isolation_upper_offset: Option<f64>,
    /// Charge state, when known.
    pub charge: Option<i32>,
    /// Precursor intensity, when the file records it. `None` for Agilent and Thermo files, which do
    /// not: msconvert writes the total ion current of the MS/MS scan for Agilent, and takes it from
    /// the peaks of the survey scan for Thermo. `thermo.precursors = "msconvert"` gives the latter.
    pub intensity: Option<f64>,
    /// Precursor ion mobility, when the file has one. On timsTOF, 1/K0: for ddaPASEF that of the
    /// precursor's apex; for prmPASEF the value the method states for the target, not a measured one.
    /// `None` for diaPASEF, whose windows have no precursor, and for mzML written by msconvert from
    /// ddaPASEF or prmPASEF data, which has only the CCS. The mobility range the precursor was
    /// isolated over is [`Spectrum::ion_mobility_range`].
    pub ion_mobility: Option<IonMobility>,
    /// Dissociation methods, in file order.
    pub activation: Vec<Dissociation>,
    /// Collision energy, in the file's unit (eV, or normalized collision energy on Thermo when
    /// `collision_energy_is_normalized`).
    pub collision_energy: Option<f64>,
    /// Whether `collision_energy` is a normalized collision energy (Thermo NCE). `false` also when a
    /// Thermo file does not say: the CID energy of an ion trap (35) and the HCD energy of older
    /// instruments have no label.
    pub collision_energy_is_normalized: bool,
    /// Native id of the precursor (survey) spectrum, when known.
    pub spectrum_ref: Option<String>,
}

impl Precursor {
    /// The precursor's m/z: the selected ion's, else the isolation window's target. `None` when the
    /// file has neither (a value that is not a positive number counts as absent).
    ///
    /// For all-ion fragmentation this is the target of a window over the whole m/z range; see
    /// [`selected_mz`](Self::selected_mz), which is `None` there.
    pub fn mz(&self) -> Option<f64> {
        [self.selected_mz, self.isolation_target_mz]
            .into_iter()
            .flatten()
            .find(|mz| mz.is_finite() && *mz > 0.0)
    }

    /// The isolation window as an m/z range (lower, upper): the target with its two offsets.
    ///
    /// `None` when the file does not give all three, or gives a window without width. The selected
    /// ion's m/z does not stand in for a missing target: the window need not be centred on it.
    pub fn isolation_window(&self) -> Option<(f64, f64)> {
        let target = self.isolation_target_mz.filter(|mz| *mz > 0.0)?;
        let low = target - self.isolation_lower_offset?;
        let high = target + self.isolation_upper_offset?;
        (low.is_finite() && high.is_finite() && low < high).then_some((low, high))
    }

    /// Whether the isolation window covers the m/z range (`low`, `high`), so that no ion was
    /// selected from it.
    pub(crate) fn isolates_all_of(&self, (low, high): (f64, f64)) -> bool {
        let (Some(target), Some(lower), Some(upper)) = (
            self.isolation_target_mz,
            self.isolation_lower_offset,
            self.isolation_upper_offset,
        ) else {
            return false;
        };
        // the windows are the same numbers, up to the rounding of the offsets in single precision
        let rounding = high.abs() * 1e-6;
        target - lower <= low + rounding && target + upper >= high - rounding
    }
}

/// One spectrum.
///
/// Times are in **seconds**; m/z in Th; intensities as the instrument reports them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Spectrum {
    /// Position in the run, `0..Run::len()`.
    pub index: usize,
    /// Native id, as msconvert writes it (e.g. `controllerType=0 controllerNumber=1 scan=17`).
    pub native_id: String,
    /// MS level (1 = survey). 0 only for what is not a mass spectrum: a spectrum of a diode array
    /// detector, whose `mz` holds wavelengths. A mass spectrum whose file states no level, or 0
    /// (msconvert does for Shimadzu single quadrupole scans), has 1.
    ///
    /// A SIM scan has MS level 1 too: [`spectrum_type`](Self::spectrum_type) tells it from a survey
    /// scan.
    pub ms_level: u8,
    /// The spectrum type; `None` when the file does not say.
    #[serde(default)]
    pub spectrum_type: Option<SpectrumType>,
    /// Retention time (scan start time) in **seconds**.
    pub rt: f64,
    /// Polarity.
    pub polarity: Polarity,
    /// True when the peaks are centroids, false for profile data. In a read without peaks it says
    /// how the file stores the spectrum, not what peak picking would return.
    pub centroided: bool,
    /// m/z values, ascending. A few files store peaks out of order (Orbitrap Astral MS2, by up to
    /// 0.06 m/z) and msconvert writes them so; here they are sorted, with `intensity`.
    ///
    /// The exception is a spectrum with `ion_mobility`, a frame combined over its mobility scans:
    /// its peaks keep msconvert's order, in general not by m/z (by mobility for Agilent, Waters and
    /// Mobilion). [`sort_by_mz`](Self::sort_by_mz) puts them in m/z order. Once such a frame is centroided by
    /// [`Settings::peak_picking`](crate::Settings::peak_picking) it is in m/z order too, peaks of
    /// equal m/z in the order of their scans.
    ///
    /// For a spectrum of a diode array detector (`ms_level` 0) these are wavelengths in nm.
    pub mz: Vec<f64>,
    /// Intensities, parallel to `mz`.
    pub intensity: Vec<f32>,
    /// Per-peak ion mobility, when the spectrum carries one.
    ///
    /// In a combined frame centroided by [`Settings::peak_picking`](crate::Settings::peak_picking)
    /// (which msconvert writes without ion mobility) a peak has that of its highest point; a
    /// zero that the picker inserted has that of the point next to it. The `cwt` picker adds up all
    /// scans before it picks, so its peaks have none: `None`, with a warning once per run, also in
    /// [`ReadReport::notes`](crate::ReadReport::notes).
    pub ion_mobility: Option<IonMobilityArray>,
    /// The m/z range the quadrupole passed for each peak, when it scanned while the frame was
    /// recorded: combined Waters SONAR and Bruker Synchro-PASEF frames. The isolation window of
    /// [`precursors`](Self::precursors) is then the whole range scanned. Centroiding treats it as
    /// `ion_mobility`.
    #[serde(default)]
    pub quadrupole_range: Option<QuadrupoleRangeArray>,
    /// Ion mobility of the whole scan, when the spectrum is a single mobility scan. `None` for a
    /// combined frame, whose peaks have their own ([`ion_mobility`](Self::ion_mobility)).
    pub scan_ion_mobility: Option<IonMobility>,
    /// The ion mobility range (lower, upper) the spectrum was combined over, in the unit of
    /// `ion_mobility` (1/K0 in V·s/cm²). For PASEF MS2 this is the range the precursor or window was
    /// isolated over; for a timsTOF MS1 frame, all its scans. Combined timsTOF spectra have it, and
    /// msconvert's mzML of them; other vendors state none.
    pub ion_mobility_range: Option<(f64, f64)>,
    /// FAIMS compensation voltage, in volts.
    pub faims_cv: Option<f64>,
    /// Ion injection (fill) time in milliseconds.
    pub injection_time_ms: Option<f64>,
    /// Total ion current, from before [`Settings::denoise`](crate::Settings::denoise): the peaks can add
    /// up to less.
    ///
    /// `None`, like the base peak, for a timsTOF spectrum that is a part of its frame (a PASEF
    /// isolation window, or a single mobility scan): the file has the values of whole frames only.
    /// msconvert's mzML, and `rawbridge convert`'s, states those of the frame for each part.
    /// `None` too for a single drift or SONAR bin of a Waters scan, for the same reason.
    ///
    /// For Agilent Q-TOF files, like the base peak intensity, on the scale of the peaks: msconvert
    /// multiplies both by a factor of the scan, also in the TIC chromatogram.
    pub tic: Option<f64>,
    /// Base peak m/z, as msconvert writes it. Where that is far from the scan window and from every
    /// peak (some SCIEX TOF spectra), the m/z of the most intense peak, or `None` when the peaks were not
    /// read or all have intensity 0. From before denoising, like `tic`.
    ///
    /// Waters lock mass functions: MassLynx leaves the lock mass peak out of the base peak it stores,
    /// so a more intense peak can be among the peaks.
    pub base_peak_mz: Option<f64>,
    /// Base peak intensity. From before denoising, like `tic`.
    pub base_peak_intensity: Option<f64>,
    /// Scan window (lower, upper) m/z; of a scan with several, the range from the lowest to the
    /// highest limit. `None` when the file gives none or an impossible one, as msconvert writes for
    /// Shimadzu triple-quadrupole SIM scans.
    pub scan_window: Option<(f64, f64)>,
    /// Thermo filter string, as msconvert writes it (or another vendor's scan description), when the
    /// file has one.
    pub filter_string: Option<String>,
    /// The mass analyzer that recorded the spectrum; `None` when the file does not say (no instrument
    /// configuration, or one without an analyzer). It differs from msconvert's for Shimadzu single and
    /// triple quadrupoles, where msconvert writes time-of-flight.
    pub mass_analyzer: Option<MassAnalyzer>,
    /// Precursors, empty for MS1. A Thermo MS3 or higher scan has one, the ion isolated for its last
    /// stage; `filter_string` names the earlier stages, and `thermo.precursors = "msconvert"` lists them.
    pub precursors: Vec<Precursor>,
    /// True when the peaks were deliberately not decoded (see the vendor settings); the
    /// metadata is still filled in.
    pub metadata_only: bool,
}

impl Spectrum {
    /// Number of peaks.
    pub fn len(&self) -> usize {
        self.mz.len()
    }

    /// True when the spectrum has no peaks.
    pub fn is_empty(&self) -> bool {
        self.mz.is_empty()
    }

    /// Drop the peaks and every per-peak array.
    pub(crate) fn clear_peaks(&mut self) {
        self.mz.clear();
        self.intensity.clear();
        self.ion_mobility = None;
        self.quadrupole_range = None;
    }

    /// The per-peak arrays beside m/z and intensity.
    fn per_peak(&mut self) -> impl Iterator<Item = &mut Vec<f64>> {
        let mobility = self.ion_mobility.iter_mut().map(|a| &mut a.values);
        let quadrupole = self.quadrupole_range.iter_mut();
        mobility.chain(quadrupole.flat_map(|q| [&mut q.lower, &mut q.upper]))
    }

    /// Whether every per-peak array has one value per peak.
    pub(crate) fn is_parallel(&mut self) -> bool {
        let points = self.mz.len();
        self.intensity.len() == points && self.per_peak().all(|array| array.len() == points)
    }

    /// Make the peaks at `positions` the peaks of the spectrum, in that order. The arrays must be
    /// [parallel](Self::is_parallel).
    pub(crate) fn select(&mut self, positions: &[usize]) {
        fn pick<T: Copy>(values: &mut Vec<T>, positions: &[usize]) {
            *values = positions.iter().map(|&i| values[i]).collect();
        }
        pick(&mut self.mz, positions);
        pick(&mut self.intensity, positions);
        for array in self.per_peak() {
            pick(array, positions);
        }
    }

    /// Remove the points of zero intensity, with their m/z, ion mobility and quadrupole range. Profile data
    /// and spectra centroided by msconvert's peak picking can hold many of them; Bruker BAF files
    /// more than 99% of the points.
    ///
    /// Everything else stays: the order of the points, those with a negative or undefined
    /// intensity, and the metadata (`tic`, base peak). In profile data the zeros mark where the
    /// signal ends, so remove them after centroiding, not before.
    pub fn drop_zero_intensity(&mut self) {
        if !self.is_parallel() {
            return; // not parallel, so there is no telling which values belong together
        }
        if !self.intensity.contains(&0.0) {
            return;
        }
        fn keep<T>(values: &mut Vec<T>, intensity: &[f32]) {
            let mut of_point = intensity.iter();
            values.retain(|_| of_point.next().is_some_and(|i| *i != 0.0));
            values.shrink_to_fit();
        }
        let mut intensity = std::mem::take(&mut self.intensity);
        keep(&mut self.mz, &intensity);
        for array in self.per_peak() {
            keep(array, &intensity);
        }
        intensity.retain(|i| *i != 0.0);
        intensity.shrink_to_fit();
        self.intensity = intensity;
    }

    /// Put the peaks in m/z order, with their intensity, ion mobility and quadrupole range. Peaks of
    /// equal m/z keep their order.
    ///
    /// Only spectra with [`ion_mobility`](Self::ion_mobility) need it, before a binary search for
    /// example; the others are in m/z order already.
    pub fn sort_by_mz(&mut self) {
        let sorted = self.mz.windows(2).all(|pair| pair[0] <= pair[1]);
        if sorted || !self.is_parallel() {
            return;
        }
        let mut order: Vec<usize> = (0..self.mz.len()).collect();
        order.sort_by(|&a, &b| self.mz[a].total_cmp(&self.mz[b])); // stable
        self.select(&order);
    }

    /// Retention time in minutes.
    pub fn rt_minutes(&self) -> f64 {
        self.rt / 60.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spectrum(ion_mobility: Option<Vec<f64>>) -> Spectrum {
        Spectrum {
            mz: vec![100.0, 300.0, 200.0, 200.0],
            intensity: vec![1.0, 3.0, 2.0, 4.0],
            ion_mobility: ion_mobility.map(|values| IonMobilityArray {
                values,
                unit: IonMobilityUnit::DriftTimeMs,
            }),
            ..Spectrum::default()
        }
    }

    #[test]
    fn zero_intensity_points_are_dropped_with_their_mobility() {
        let mut s = spectrum(Some(vec![1.0, 2.0, 3.0, 4.0]));
        s.intensity = vec![0.0, 3.0, -0.0, -4.0];
        s.tic = Some(9.0);
        s.drop_zero_intensity();
        assert_eq!(s.mz, [300.0, 200.0]);
        assert_eq!(s.intensity, [3.0, -4.0]);
        assert_eq!(s.ion_mobility.as_ref().unwrap().values, [2.0, 4.0]);
        assert_eq!(s.tic, Some(9.0));

        let mut s = spectrum(None);
        s.intensity = vec![0.0, f32::NAN, 0.0, 0.0];
        s.drop_zero_intensity();
        assert_eq!((s.mz.len(), s.intensity.len()), (1, 1));
        assert!(s.intensity[0].is_nan());
    }

    #[test]
    fn spectra_without_zeros_or_with_unequal_arrays_are_unchanged() {
        let mut unequal = spectrum(Some(vec![1.0]));
        unequal.intensity[0] = 0.0;
        let mut short = spectrum(None);
        short.intensity = vec![0.0];
        for before in [spectrum(None), unequal, short, Spectrum::default()] {
            let mut s = before.clone();
            s.drop_zero_intensity();
            assert_eq!(s, before);
        }
    }

    #[test]
    fn precursor_mz_is_the_selected_ion_or_the_target() {
        let p = |selected_mz, isolation_target_mz| Precursor {
            selected_mz,
            isolation_target_mz,
            ..Precursor::default()
        };
        assert_eq!(p(Some(500.3), Some(500.8)).mz(), Some(500.3));
        assert_eq!(p(None, Some(500.8)).mz(), Some(500.8));
        assert_eq!(p(Some(0.0), Some(500.8)).mz(), Some(500.8));
        assert_eq!(p(Some(f64::NAN), None).mz(), None);
        assert_eq!(p(None, None).mz(), None);
    }

    #[test]
    fn isolation_window_is_a_range_or_unknown() {
        let window = |target, lower, upper| {
            Precursor {
                selected_mz: Some(499.5),
                isolation_target_mz: target,
                isolation_lower_offset: lower,
                isolation_upper_offset: upper,
                ..Precursor::default()
            }
            .isolation_window()
        };
        assert_eq!(
            window(Some(500.0), Some(0.5), Some(1.5)),
            Some((499.5, 501.5))
        );
        assert_eq!(window(None, Some(0.5), Some(1.5)), None);
        assert_eq!(window(Some(0.0), Some(0.5), Some(1.5)), None);
        assert_eq!(window(Some(500.0), None, Some(1.5)), None);
        assert_eq!(window(Some(500.0), Some(0.5), None), None);
        assert_eq!(window(Some(500.0), Some(0.0), Some(0.0)), None);
        assert_eq!(window(Some(500.0), Some(f64::NAN), Some(1.0)), None);
    }

    #[test]
    fn peaks_are_sorted_together() {
        let mut s = spectrum(None);
        s.sort_by_mz();
        assert_eq!(s.mz, [100.0, 200.0, 200.0, 300.0]);
        // equal m/z values keep their order
        assert_eq!(s.intensity, [1.0, 2.0, 4.0, 3.0]);
    }

    #[test]
    fn mobility_and_quadrupole_range_are_sorted_with_their_peaks() {
        let mut s = spectrum(Some(vec![1.0, 2.0, 3.0, 4.0]));
        s.quadrupole_range = Some(QuadrupoleRangeArray {
            lower: vec![10.0, 20.0, 30.0, 40.0],
            upper: vec![11.0, 21.0, 31.0, 41.0],
        });
        s.sort_by_mz();
        assert_eq!(s.mz, [100.0, 200.0, 200.0, 300.0]);
        assert_eq!(s.intensity, [1.0, 2.0, 4.0, 3.0]);
        assert_eq!(s.ion_mobility.unwrap().values, [1.0, 3.0, 4.0, 2.0]);
        let range = s.quadrupole_range.unwrap();
        assert_eq!(range.lower, [10.0, 30.0, 40.0, 20.0]);
        assert_eq!(range.upper, [11.0, 31.0, 41.0, 21.0]);

        let mut unequal = spectrum(Some(vec![1.0]));
        let before = unequal.clone();
        unequal.sort_by_mz();
        assert_eq!(unequal, before);
    }
}
