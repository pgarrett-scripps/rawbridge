//! Reader settings: one serde struct per vendor.
//!
//! Every field has a default, and `#[serde(default)]` lets a config file name only what it
//! changes. The defaults are msconvert's (pwiz `Reader::Config`) except where a field says
//! otherwise.

use serde::{Deserialize, Serialize};

/// All reader settings. Only the section of the detected vendor is used;
/// [`crate::Run::settings_used`] returns the whole struct as it was applied.
///
/// Fields may be added in any release, here and in the sections. Assign to the fields of
/// `Settings::default()`, or deserialize it from a config file that names what it changes:
///
/// ```
/// let mut settings = rawbridge::Settings::default();
/// settings.peak_picking.enabled = true;
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Settings {
    /// One spectrum per scan or frame, with the ion mobility of every peak
    /// ([`crate::Spectrum::ion_mobility`]); on timsTOF one per precursor or isolation window of a
    /// PASEF frame. Default `true`, for every vendor: Bruker timsTOF, Waters, Agilent,
    /// Mobilion and UIMF. `false` gives one spectrum per mobility scan, as msconvert does without
    /// `--combineIonMobilitySpectra`: millions of spectra on a real run.
    ///
    /// It has no effect on the frames of [`Run::tdf`](crate::Run::tdf).
    pub combine_ion_mobility_spectra: bool,
    /// Decode the peaks of MS1 spectra. Default `true`. `false` returns MS1 spectra as
    /// [`Run::get_metadata`](crate::Run::get_metadata) does
    /// ([`Spectrum::metadata_only`](crate::Spectrum::metadata_only)), and all others with their
    /// peaks: for a search of MS2 spectra that still needs the retention times of the MS1 scans. It
    /// has no effect on the frames of [`Run::tdf`](crate::Run::tdf).
    pub decode_ms1: bool,
    /// Thermo `.raw`.
    pub thermo: ThermoSettings,
    /// Bruker `.d` (TDF, TSF, BAF).
    pub bruker: BrukerSettings,
    /// Waters `.raw`.
    pub waters: WatersSettings,
    /// SCIEX `.wiff`.
    pub sciex: SciexSettings,
    /// Agilent `.d`.
    pub agilent: AgilentSettings,
    /// Centroiding of profile spectra with msconvert's `peakPicking` filter. For Thermo it covers
    /// the scans the file stores no centroids for; the others have
    /// [`ThermoSettings::centroid`]. Off by default.
    pub peak_picking: PeakPickingSettings,
    /// Basic denoising: every spectrum goes through the rules of its MS level, in order, after
    /// centroiding. Empty, and so off, by default.
    ///
    /// It is for spectra with [`Spectrum::centroided`](crate::Spectrum::centroided). That includes every
    /// timsTOF frame, combined or not: the instrument stores its peaks as centroids in time of flight,
    /// one per mobility scan. Profile spectra are left alone, with one warning. `tic` and the base peak stay as the file
    /// has them. [`ReadReport::denoised_peaks`](crate::ReadReport::denoised_peaks) counts what was
    /// removed.
    ///
    /// ```
    /// let mut ms2 = rawbridge::DenoiseRule::default();
    /// ms2.ms_levels = "2-".into();
    /// ms2.min_relative_intensity = Some(0.01);
    /// ms2.top_n = Some(150);
    /// let mut settings = rawbridge::Settings::default();
    /// settings.denoise = vec![ms2];
    /// ```
    pub denoise: Vec<crate::DenoiseRule>,
    /// A section without a setting now.
    #[serde(rename = "mobilion", skip_serializing)]
    former_mobilion: Moved,
}

/// The former place of [`Settings::decode_ms1`], as [`Moved`].
#[derive(Clone, Debug, Default, PartialEq)]
struct MovedDecodeMs1;

impl<'de> Deserialize<'de> for MovedDecodeMs1 {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom(
            "decode_ms1 is no longer a Thermo setting: set it beside the vendor sections, for every format",
        ))
    }
}

/// The former place of [`Settings::combine_ion_mobility_spectra`]. Reading it from a config file is an
/// error that names the new one.
#[derive(Clone, Debug, Default, PartialEq)]
struct Moved;

impl<'de> Deserialize<'de> for Moved {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom(
            "combine_ion_mobility_spectra is no longer a setting of one vendor: set it beside the vendor sections, for every format",
        ))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            combine_ion_mobility_spectra: true,
            decode_ms1: true,
            thermo: ThermoSettings::default(),
            bruker: BrukerSettings::default(),
            waters: WatersSettings::default(),
            sciex: SciexSettings::default(),
            agilent: AgilentSettings::default(),
            peak_picking: PeakPickingSettings::default(),
            denoise: Vec::new(),
            former_mobilion: Moved,
        }
    }
}

/// Centroiding of profile spectra with msconvert's `peakPicking` filter (pwiz
/// `SpectrumList_PeakPicker`, ported in rawbridge-filters), applied on top of the
/// reader exactly as `msconvert --filter` applies it. Spectra already centroided pass through
/// unchanged, as do spectra whose MS level is not in [`PeakPickingSettings::ms_levels`].
///
/// One difference: in combined ion mobility spectra the picked peaks keep their
/// [`crate::Spectrum::ion_mobility`] (not with `cwt`), which msconvert drops.
///
/// This is pwiz's own (open) peak picking on every file. It never returns the centroids a file
/// stores; `rawbridge convert --filter "peakPicking vendor"` does.
///
/// Applies to Waters, Agilent, SCIEX, Shimadzu, Mobilion, the Bruker spectra view, mzML, mzMLb/mz5 and MGF.
///
/// Thermo `.raw`: with [`ThermoSettings::centroid`] (the default) a scan with stored centroids
/// returns those, picking on or off, and a scan stored as a profile only (ion-trap zoom scans and
/// some full scans) is picked. With `centroid = false` profiles are returned and nothing is picked.
/// A build with the `thermo` feature alone has no picker and refuses `enabled`; any other format's
/// feature, or `thermo-msconvert`, brings it in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PeakPickingSettings {
    /// Centroid profile spectra. Default `false`: spectra are returned as the reader gives them
    /// (profile spectra stay profile, [`crate::Spectrum::centroided`] `false`).
    pub enabled: bool,
    /// The peak picker. Default `local_maximum`.
    pub algorithm: PeakPickingAlgorithm,
    /// MS levels to centroid, as a pwiz int_set (`"1-"` all levels, `"2-"` MS2 and up, `"1"`,
    /// `"1-2"`). Default `"1-"`, msconvert's default.
    pub ms_levels: String,
}

/// The peak picker of [`PeakPickingSettings`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PeakPickingAlgorithm {
    /// pwiz's local maximum picker (window 3): `--filter "peakPicking false <ms_levels>"`
    /// (the same picker as rawbridge's `peakPicking true`; the pwiz-equal spelling), the default.
    #[default]
    LocalMaximum,
    /// pwiz's CantWaiT wavelet picker with its defaults (snr 1.0, peak spacing 0.1):
    /// `--filter "peakPicking cwt msLevel=<ms_levels>"`.
    Cwt,
    /// rawbridge's own Gaussian fit picker with its defaults (fitted m/z, no noise
    /// floor): `--filter "peakPicking gaussian msLevel=<ms_levels>"`. Not in pwiz.
    Gaussian,
}

impl Default for PeakPickingSettings {
    fn default() -> Self {
        PeakPickingSettings {
            enabled: false,
            algorithm: PeakPickingAlgorithm::LocalMaximum,
            ms_levels: "1-".into(),
        }
    }
}

impl PeakPickingSettings {
    /// The msconvert `--filter` these settings apply, or `None` when off. A rawbridge run with
    /// peak picking on equals msconvert's conversion with this filter (`gaussian`: `rawbridge
    /// convert`'s, pwiz has no such picker).
    pub fn msconvert_filter(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let levels = self.ms_levels.trim();
        Some(match self.algorithm {
            PeakPickingAlgorithm::LocalMaximum => format!("peakPicking false {levels}"),
            PeakPickingAlgorithm::Cwt => format!("peakPicking cwt msLevel={levels}"),
            PeakPickingAlgorithm::Gaussian => format!("peakPicking gaussian msLevel={levels}"),
        })
    }
}

/// Thermo `.raw`, read directly through rawbridge-thermo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ThermoSettings {
    /// Return the instrument's centroid peak list for profile scans (the centroids the
    /// instrument stores beside the profile). Default `true`, which is also what
    /// pwiz msconvert's `peakPicking vendor` gives
    /// for FT scans, and rawbridge's. A scan stored without centroids comes back without peaks,
    /// with a warning and counted in [`crate::ReadReport::empty_profile_only`], unless
    /// [`PeakPickingSettings::enabled`] picks it. `false` returns profile scans as msconvert writes them without
    /// peak picking (but see [`Self::profile_calibration`]):
    /// the stored bins plus the zero-intensity bins RawFileReader adds around each chunk.
    pub centroid: bool,
    /// Keep SIM scans as spectra. Default `true`. `false`
    /// leaves them out as msconvert does (it reports SIM scans as chromatograms); the read report
    /// counts them under `excluded`.
    pub include_sim: bool,
    /// Where precursors come from. Default `reader`: the reader's one precursor per scan.
    /// `msconvert` (cargo feature `thermo-msconvert`) takes them from the Thermo adapter, which applies pwiz's rules: one precursor per MSX/SPS
    /// window, a monoisotopic m/z outside the isolation window reset to the isolation m/z,
    /// precursor intensity from the survey scan, and the precursor scan found by search.
    pub precursors: ThermoPrecursors,
    /// Which calibration gives profile points their m/z. Default `scan`: the scan's own.
    /// `msconvert` gives msconvert's m/z, bit for bit: it uses an earlier scan's calibration when the
    /// two are nearly equal, which moves m/z by up to about 2e-4 ppm
    /// (LTQ FT: 2e-3). Centroids are stored with
    /// their m/z and do not depend on it.
    pub profile_calibration: ThermoCalibration,
    /// The former place of [`Settings::decode_ms1`].
    #[serde(rename = "decode_ms1", skip_serializing)]
    former_decode_ms1: MovedDecodeMs1,
}

/// Source of Thermo precursors; see [`ThermoSettings::precursors`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThermoPrecursors {
    /// rawbridge-thermo's precursor.
    #[default]
    Reader,
    /// The Thermo adapter's (pwiz's precursor rules).
    Msconvert,
}

/// Calibration of Thermo profiles; see [`ThermoSettings::profile_calibration`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThermoCalibration {
    /// The scan's own.
    #[default]
    Scan,
    /// The one msconvert uses, often an earlier scan's.
    Msconvert,
}

impl Default for ThermoSettings {
    fn default() -> Self {
        ThermoSettings {
            centroid: true,
            include_sim: true,
            precursors: ThermoPrecursors::Reader,
            profile_calibration: ThermoCalibration::Scan,
            former_decode_ms1: MovedDecodeMs1,
        }
    }
}

/// Bruker `.d`. The frame-level timsTOF API ([`crate::Run::tdf`], [`crate::bruker`]) returns
/// frames as stored and is not affected by these settings. They shape only the
/// spectra view, which comes from the Bruker adapters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct BrukerSettings {
    /// diaPASEF: pass each whole frame instead of one spectrum per isolation window. Default
    /// `false` (msconvert's default).
    pub pass_entire_dia_pasef_frame: bool,
    /// The MS2 spectra of a ddaPASEF run: one per frame and precursor (default), or one per
    /// precursor. No effect on other acquisitions, which the read report notes.
    pub ddapasef_ms2: DdaPasefMs2,
    /// The former place of [`Settings::combine_ion_mobility_spectra`].
    #[serde(rename = "combine_ion_mobility_spectra", skip_serializing)]
    former_combine: Moved,
}

/// See [`BrukerSettings::ddapasef_ms2`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DdaPasefMs2 {
    /// One spectrum for each frame a precursor was isolated in, as msconvert writes them.
    #[default]
    PerFrame,
    /// One spectrum per precursor, the sum over all frames it was isolated in, with native id
    /// `precursor=N` (`Precursors.Id`). It follows its survey frame, and
    /// [`rt`](crate::Spectrum::rt) is that of the **survey frame**, not of the MS2 frames.
    ///
    /// The peaks are centroids with calibrated m/z, in m/z order. Intensities are normalized to an
    /// accumulation time of 100 ms like those of the other timsTOF spectra, frame by frame.
    /// [`ion_mobility`](crate::Spectrum::ion_mobility) is the intensity-weighted mean 1/K0 of the
    /// points in a peak. [`tic`](crate::Spectrum::tic) is the sum of the points before smoothing.
    ///
    /// [`crate::PeakPickingSettings`] does not apply to these spectra. MS/MS frames without a
    /// precursor stay as they are, and so do MS1 frames. It needs
    /// [`Settings::combine_ion_mobility_spectra`]; opening is an error without.
    ///
    /// `Run::tdf()?.precursor_spectra(..)` merges the same frames in TOF indices and stored counts,
    /// not normalized. The peaks can differ: normalizing can change the more intense of two points.
    ///
    /// In a config file `"per_precursor"` is the default merging, and `{"per_precursor": {..}}` one
    /// with other settings.
    ///
    /// With a `centroiding_window` of 0 the spectra are not marked as centroided. Only in builds
    /// with the `bruker` feature.
    #[cfg(feature = "bruker")]
    PerPrecursor(rawbridge_bruker::tdf::PrecursorMerging),
}

/// By hand, because the derived one refuses `"per_precursor"` without its settings.
impl<'de> Deserialize<'de> for DdaPasefMs2 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(DdaPasefMs2Visitor)
    }
}

struct DdaPasefMs2Visitor;

impl<'de> serde::de::Visitor<'de> for DdaPasefMs2Visitor {
    type Value = DdaPasefMs2;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if cfg!(feature = "bruker") {
            r#""per_frame", "per_precursor" or {"per_precursor": {..}}"#
        } else {
            r#""per_frame""#
        })
    }

    fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<DdaPasefMs2, E> {
        match name {
            "per_frame" => Ok(DdaPasefMs2::PerFrame),
            #[cfg(feature = "bruker")]
            "per_precursor" => Ok(DdaPasefMs2::PerPrecursor(Default::default())),
            _ => Err(E::unknown_variant(name, DDAPASEF_MS2)),
        }
    }

    #[cfg(feature = "bruker")]
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<DdaPasefMs2, A::Error> {
        use serde::de::Error;
        let name = map.next_key::<String>()?;
        let read = match name.as_deref() {
            Some("per_precursor") => DdaPasefMs2::PerPrecursor(map.next_value()?),
            Some(name) => return Err(A::Error::unknown_variant(name, &DDAPASEF_MS2[1..])),
            None => return Err(A::Error::invalid_length(0, &self)),
        };
        match map.next_key::<String>()? {
            None => Ok(read),
            Some(_) => Err(A::Error::invalid_length(2, &self)),
        }
    }
}

const DDAPASEF_MS2: &[&str] = &[
    "per_frame",
    #[cfg(feature = "bruker")]
    "per_precursor",
];

/// Waters `.raw`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct WatersSettings {
    /// Leave out the lock-mass (calibration) function; the read report counts its scans under
    /// `excluded`. Default `false`: its scans are spectra of the run, MS1 when it is a TOF MS
    /// function, and nothing in a [`crate::Spectrum`] but the function number of its native id
    /// tells them from the sample's. They hold the reference compound, not the sample, so
    /// MS1 quantification (extracted ion chromatograms, TIC) should leave them out.
    pub ignore_calibration_scans: bool,
    /// Its former place.
    #[serde(rename = "combine_ion_mobility_spectra", skip_serializing)]
    former_combine: Moved,
}

/// SCIEX `.wiff`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SciexSettings {
    /// Report SRM/MRM transitions as spectra instead of chromatograms. Default `false`.
    pub srm_as_spectra: bool,
    /// The sample to read, 0-based, from a WIFF holding several (msconvert's run index; its
    /// `sample=N` native ids are 1-based). Default `0`. A run reads one sample; the read report
    /// lists the others under `excluded` and `notes`.
    pub sample: usize,
}

/// Agilent `.d`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct AgilentSettings {
    /// Report SIM scans as spectra. Default `false`.
    pub sim_as_spectra: bool,
    /// Report SRM/MRM transitions as spectra. Default `false`.
    pub srm_as_spectra: bool,
    /// Its former place.
    #[serde(rename = "combine_ion_mobility_spectra", skip_serializing)]
    former_combine: Moved,
}

#[cfg(feature = "msc")]
impl Settings {
    /// The msconvert `ReaderConfig` these settings mean for `format`.
    #[doc(hidden)]
    pub fn reader_config(&self, format: crate::Format) -> rawbridge_msdata::io::ReaderConfig {
        use crate::Format;
        let mut c = rawbridge_msdata::io::ReaderConfig {
            combine_ion_mobility_spectra: self.combine_ion_mobility_spectra,
            ..Default::default()
        };
        match format {
            Format::BrukerTdf | Format::BrukerTsf | Format::BrukerBaf => {
                c.pass_entire_dia_pasef_frame = self.bruker.pass_entire_dia_pasef_frame;
                c.selected_ion_mobility = true;
                c.skip_source_file_sha1 = true;
            }
            Format::Waters => {
                c.ignore_calibration_scans = self.waters.ignore_calibration_scans;
            }
            Format::SciexWiff | Format::SciexWiff2 => {
                c.srm_as_spectra = self.sciex.srm_as_spectra;
                c.beyond_pwiz = true;
            }
            Format::MzML | Format::MzMLb => c.beyond_pwiz = true,
            Format::Agilent => {
                c.sim_as_spectra = self.agilent.sim_as_spectra;
                c.srm_as_spectra = self.agilent.srm_as_spectra;
            }
            Format::Thermo
            | Format::Shimadzu
            | Format::Uimf
            | Format::Mz5
            | Format::Mgf
            | Format::Mobilion => {}
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let s: Settings = serde_json::from_str(r#"{"decode_ms1": false}"#).unwrap();
        assert!(s.thermo.centroid);
        assert!(!s.decode_ms1);
        let former = serde_json::from_str::<Settings>(r#"{"thermo": {"decode_ms1": false}}"#);
        let message = former.unwrap_err().to_string();
        assert!(message.contains("beside the vendor sections"), "{message}");
        assert!(s.combine_ion_mobility_spectra);
        assert!(serde_json::from_str::<Settings>(r#"{"thermo": {"nope": 1}}"#).is_err());
        assert!(!s.peak_picking.enabled);
        assert_eq!(s.peak_picking.msconvert_filter(), None);
    }

    /// Settings no SCIEX file can use are refused by name, not accepted without effect.
    #[test]
    fn sciex_has_only_settings_that_work() {
        for name in ["sim_as_spectra", "ignore_zero_intensity_points"] {
            let json = format!(r#"{{"sciex": {{"{name}": true}}}}"#);
            let e = serde_json::from_str::<Settings>(&json).unwrap_err();
            assert!(e.to_string().contains(name), "{e}");
        }
    }

    #[test]
    fn peak_picking_filter() {
        let s: Settings =
            serde_json::from_str(r#"{"peak_picking": {"enabled": true, "ms_levels": "2-"}}"#)
                .unwrap();
        assert_eq!(
            s.peak_picking.msconvert_filter().as_deref(),
            Some("peakPicking false 2-")
        );
        let s: Settings =
            serde_json::from_str(r#"{"peak_picking": {"enabled": true, "algorithm": "cwt"}}"#)
                .unwrap();
        assert_eq!(
            s.peak_picking.msconvert_filter().as_deref(),
            Some("peakPicking cwt msLevel=1-")
        );
        let s: Settings =
            serde_json::from_str(r#"{"peak_picking": {"enabled": true, "algorithm": "gaussian"}}"#)
                .unwrap();
        assert_eq!(
            s.peak_picking.msconvert_filter().as_deref(),
            Some("peakPicking gaussian msLevel=1-")
        );
    }
}
