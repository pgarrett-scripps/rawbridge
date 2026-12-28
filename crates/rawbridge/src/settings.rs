//! Reader settings: one serde struct per vendor.
//!
//! Every field has a default, and `#[serde(default)]` lets a config file name only what it
//! changes. Thermo and Bruker defaults reproduce sage-plus's behaviour as of sage-plus-raw /
//! sage-plus-tdf 0.3.0; the others reproduce msconvert's defaults (pwiz `Reader::Config`).

use serde::{Deserialize, Serialize};

/// All reader settings. Only the section of the detected vendor is used;
/// [`crate::Run::settings_used`] returns the whole struct as it was applied.
///
/// Fields may be added in 0.1.x releases, here and in the sections. Build it with
/// `..Default::default()` or by assigning fields to `Settings::default()`, never by naming every
/// field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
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
    /// Shimadzu `.lcd`.
    pub shimadzu: ShimadzuSettings,
    /// Mobilion `.mbi`.
    pub mobilion: MobilionSettings,
    /// Centroiding of profile spectra with msconvert's `peakPicking` filter. For Thermo it covers
    /// the scans the file stores no centroids for; the others have
    /// [`ThermoSettings::centroid`]. Off by default.
    pub peak_picking: PeakPickingSettings,
}

/// Centroiding of profile spectra with msconvert's `peakPicking` filter (pwiz
/// `SpectrumList_PeakPicker`, ported in msconvert-rs's filters crate), applied on top of the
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
pub struct ThermoSettings {
    /// Return the instrument's centroid peak list for profile scans (the centroids the
    /// instrument stores beside the profile). Default `true`: sage-plus reads with
    /// `include_profile = false`; this is also what pwiz msconvert's `peakPicking vendor` gives
    /// for FT scans, and rawbridge's. A scan stored without centroids comes back without peaks,
    /// with a warning and counted in [`crate::ReadReport::empty_profile_only`], unless
    /// [`PeakPickingSettings::enabled`] picks it. `false` returns profile scans as msconvert writes them without
    /// peak picking:
    /// the stored bins plus the zero-intensity bins RawFileReader adds around each chunk.
    pub centroid: bool,
    /// Decode the peaks of MS1 scans. Default `true`. sage-plus sets this from
    /// `requires_ms1`: a search that reads only MS2 skips MS1 peak decoding but keeps the MS1
    /// scans (metadata only, [`crate::Spectrum::metadata_only`]) so the run is still dated.
    pub decode_ms1: bool,
    /// Keep SIM scans as spectra. Default `true`: sage-plus-raw returns every scan. `false`
    /// leaves them out as msconvert does (it reports SIM scans as chromatograms); the read report
    /// counts them under `excluded`.
    pub include_sim: bool,
    /// Where precursors come from. Default `reader`: the reader's one precursor per scan, as
    /// sage-plus-raw returns it. `msconvert` (cargo feature `thermo-msconvert`) takes them from
    /// msconvert-rs's Thermo adapter, which applies pwiz's rules: one precursor per MSX/SPS
    /// window, a monoisotopic m/z outside the isolation window reset to the isolation m/z,
    /// precursor intensity from the survey scan, and the precursor scan found by search.
    pub precursors: ThermoPrecursors,
}

/// Source of Thermo precursors; see [`ThermoSettings::precursors`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThermoPrecursors {
    /// rawbridge-thermo's precursor (sage-plus-raw's).
    #[default]
    Reader,
    /// msconvert-rs's Thermo adapter (pwiz's precursor rules).
    Msconvert,
}

impl Default for ThermoSettings {
    fn default() -> Self {
        ThermoSettings {
            centroid: true,
            decode_ms1: true,
            include_sim: true,
            precursors: ThermoPrecursors::Reader,
        }
    }
}

/// Bruker `.d`. The frame-level timsTOF API ([`crate::Run::tdf`], [`crate::bruker`]) returns
/// frames as stored and is not affected by these settings; sage-plus keeps its own
/// `BrukerProcessingConfig` (MS2 merging per precursor, diaPASEF window splitting, MS1
/// centroiding, 1/K0 scale, dnoise) on top of the frames. These settings shape only the
/// spectra view, which comes from msconvert-rs's Bruker adapters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrukerSettings {
    /// One spectrum per frame (MS1) or per PASEF precursor (MS2) with a per-peak 1/K0 array,
    /// instead of one spectrum per TIMS scan. Default `true` (msconvert's
    /// `--combineIonMobilitySpectra`); per-scan output is tens of millions of spectra on a real
    /// run.
    pub combine_ion_mobility_spectra: bool,
    /// diaPASEF: pass each whole frame instead of one spectrum per isolation window. Default
    /// `false` (msconvert's default).
    pub pass_entire_dia_pasef_frame: bool,
    /// The MS2 spectra of a ddaPASEF run: one per frame and precursor (default), or one per
    /// precursor. No effect on other acquisitions, which the read report notes.
    pub ddapasef_ms2: DdaPasefMs2,
}

/// See [`BrukerSettings::ddapasef_ms2`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// [`BrukerSettings::combine_ion_mobility_spectra`]; opening is an error without.
    ///
    /// `Run::tdf()?.precursor_spectra(..)` gives the same spectra in TOF indices and stored counts.
    PerPrecursor(PrecursorMergingSettings),
}

/// How the points of a precursor's frames become peaks. Windows are in TOF indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrecursorMergingSettings {
    /// Add to every point the intensities of the points up to this many TOF indices away. 0 does
    /// not smooth. Default 1.
    pub smoothing_window: u32,
    /// Of two points up to this many TOF indices apart keep the more intense one. 0 keeps every
    /// point; the spectra are then not marked as centroided. Default 1.
    pub centroiding_window: u32,
}

impl Default for PrecursorMergingSettings {
    fn default() -> Self {
        PrecursorMergingSettings {
            smoothing_window: 1,
            centroiding_window: 1,
        }
    }
}

impl Default for BrukerSettings {
    fn default() -> Self {
        BrukerSettings {
            combine_ion_mobility_spectra: true,
            pass_entire_dia_pasef_frame: false,
            ddapasef_ms2: DdaPasefMs2::PerFrame,
        }
    }
}

/// Waters `.raw`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WatersSettings {
    /// One spectrum per scan with a per-peak drift time array, instead of one per drift bin.
    /// Default `false` (msconvert's default).
    pub combine_ion_mobility_spectra: bool,
    /// Leave out the lock-mass (calibration) function; the read report counts its scans under
    /// `excluded`. Default `false`: its scans are spectra of the run, MS1 when it is a TOF MS
    /// function, and nothing in a [`crate::Spectrum`] but the function number of its native id
    /// tells them from the sample's. They hold the reference compound, not the sample, so
    /// MS1 quantification (extracted ion chromatograms, TIC) should leave them out.
    pub ignore_calibration_scans: bool,
}

/// SCIEX `.wiff`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SciexSettings {
    /// Report SIM scans as spectra instead of chromatograms. Default `false`.
    pub sim_as_spectra: bool,
    /// Report SRM/MRM transitions as spectra instead of chromatograms. Default `false`.
    pub srm_as_spectra: bool,
    /// Drop zero-intensity points. Default `false`.
    pub ignore_zero_intensity_points: bool,
    /// The sample to read, 0-based, from a WIFF holding several (msconvert's run index; its
    /// `sample=N` native ids are 1-based). Default `0`. A run reads one sample; the read report
    /// lists the others under `excluded` and `notes`.
    pub sample: usize,
}

/// Agilent `.d`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgilentSettings {
    /// Report SIM scans as spectra. Default `false`.
    pub sim_as_spectra: bool,
    /// Report SRM/MRM transitions as spectra. Default `false`.
    pub srm_as_spectra: bool,
    /// Drift-tube IMS: one spectrum per frame with a per-peak drift time array. Default `false`.
    pub combine_ion_mobility_spectra: bool,
}

/// Shimadzu `.lcd`. Defaults are msconvert's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShimadzuSettings {
    /// Report SRM/MRM transitions as spectra. Default `false`.
    pub srm_as_spectra: bool,
}

/// Mobilion `.mbi`. Defaults are msconvert's.
///
/// A file with `residual_terms` and no `mz_residual_terms` (older files): the residual m/z
/// correction it stores is not applied, as in msconvert, and m/z can be more than 100 ppm off
/// (up to 137 ppm in the one public file with it). Opening it prints a warning.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MobilionSettings {
    /// One spectrum per frame with a per-peak drift time array, instead of one per drift scan.
    /// Default `false` (msconvert's default); per-scan output is over a million spectra on a real
    /// run.
    pub combine_ion_mobility_spectra: bool,
}

#[cfg(feature = "msc")]
impl Settings {
    /// The msconvert `ReaderConfig` these settings mean for `format`.
    #[doc(hidden)]
    pub fn reader_config(&self, format: crate::Format) -> rawbridge_msdata::io::ReaderConfig {
        use crate::Format;
        let mut c = rawbridge_msdata::io::ReaderConfig::default();
        match format {
            Format::BrukerTdf | Format::BrukerTsf | Format::BrukerBaf => {
                c.combine_ion_mobility_spectra = self.bruker.combine_ion_mobility_spectra;
                c.pass_entire_dia_pasef_frame = self.bruker.pass_entire_dia_pasef_frame;
                c.selected_ion_mobility = true;
            }
            Format::Waters => {
                c.combine_ion_mobility_spectra = self.waters.combine_ion_mobility_spectra;
                c.ignore_calibration_scans = self.waters.ignore_calibration_scans;
            }
            Format::SciexWiff | Format::SciexWiff2 => {
                c.sim_as_spectra = self.sciex.sim_as_spectra;
                c.srm_as_spectra = self.sciex.srm_as_spectra;
                c.ignore_zero_intensity_points = self.sciex.ignore_zero_intensity_points;
            }
            Format::Agilent => {
                c.sim_as_spectra = self.agilent.sim_as_spectra;
                c.srm_as_spectra = self.agilent.srm_as_spectra;
                c.combine_ion_mobility_spectra = self.agilent.combine_ion_mobility_spectra;
            }
            Format::Shimadzu => c.srm_as_spectra = self.shimadzu.srm_as_spectra,
            Format::Thermo
            | Format::Uimf
            | Format::MzML
            | Format::MzMLb
            | Format::Mz5
            | Format::Mgf => {}
            Format::Mobilion => {
                c.combine_ion_mobility_spectra = self.mobilion.combine_ion_mobility_spectra;
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let s: Settings = serde_json::from_str(r#"{"thermo": {"decode_ms1": false}}"#).unwrap();
        assert!(s.thermo.centroid);
        assert!(!s.thermo.decode_ms1);
        assert!(s.bruker.combine_ion_mobility_spectra);
        assert!(serde_json::from_str::<Settings>(r#"{"thermo": {"nope": 1}}"#).is_err());
        assert!(!s.peak_picking.enabled);
        assert_eq!(s.peak_picking.msconvert_filter(), None);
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
