//! Formats read through the `SpectrumList` adapters that `rawbridge convert` uses.
//!
//! The adapter builds each spectrum on request (`SpectrumList::spectrum(i, true)` takes `&self`
//! and the list is `Send + Sync`), and this module turns its PSI-MS terms into a
//! [`Spectrum`]. Nothing is converted twice: the values are exactly those msconvert writes.

use crate::chromatogram::{Chromatogram, ChromatogramKind, ChromatogramUnit, Source};
use crate::spectrum::{
    Dissociation, IonMobility, IonMobilityArray, IonMobilityUnit, MassAnalyzer, Polarity,
    Precursor, QuadrupoleRangeArray, Spectrum, SpectrumType,
};
use crate::{Backend, Error, Format, Result};
use rawbridge_msdata::model::{
    BinaryDataArray, CVID, CVID_Unknown, CVParam, ChromatogramListPtr, DataProcessingPtr,
    DetailLevel, IntegerDataArrayPtr, MS_CRM_spectrum, MS_EMR_spectrum,
    MS_FAIMS_compensation_voltage, MS_MS1_spectrum, MS_MSn_spectrum, MS_SIM_spectrum,
    MS_SRM_spectrum, MS_Vs_cm_2, MS_absorption_chromatogram, MS_absorption_spectrum,
    MS_acquisition_software, MS_base_peak_intensity, MS_base_peak_m_z, MS_basepeak_chromatogram,
    MS_beam_type_collision_induced_dissociation, MS_calibration_spectrum, MS_centroid_spectrum,
    MS_charge_state, MS_chromatogram_type, MS_collision_energy, MS_collision_induced_dissociation,
    MS_constant_neutral_gain_spectrum, MS_constant_neutral_loss_spectrum,
    MS_deconvoluted_inverse_reduced_ion_mobility_array,
    MS_deconvoluted_ion_mobility_drift_time_array, MS_dissociation_method,
    MS_electron_transfer_dissociation, MS_emission_chromatogram, MS_emission_spectrum,
    MS_filter_string, MS_flow_rate_chromatogram, MS_instrument_model, MS_instrument_serial_number,
    MS_intensity_array, MS_inverse_reduced_ion_mobility, MS_ion_injection_time,
    MS_ion_mobility_array, MS_ion_mobility_drift_time, MS_isolation_window_lower_offset,
    MS_isolation_window_target_m_z, MS_isolation_window_upper_offset, MS_m_z_array,
    MS_mass_analyzer_type, MS_mass_spectrum, MS_mean_inverse_reduced_ion_mobility_array,
    MS_mean_ion_mobility_drift_time_array, MS_ms_level, MS_negative_scan,
    MS_normalized_collision_energy, MS_number_of_detector_counts, MS_peak_intensity,
    MS_positive_scan, MS_precursor_ion_spectrum, MS_pressure_chromatogram,
    MS_raw_inverse_reduced_ion_mobility_array, MS_raw_ion_mobility_drift_time_array,
    MS_scan_start_time, MS_scan_window_lower_limit, MS_scan_window_upper_limit,
    MS_scanning_quadrupole_position_lower_bound_m_z_array,
    MS_scanning_quadrupole_position_upper_bound_m_z_array, MS_selected_ion_m_z,
    MS_selected_ion_monitoring_chromatogram, MS_selected_reaction_monitoring_chromatogram,
    MS_spectrum_type, MS_supplemental_beam_type_collision_induced_dissociation,
    MS_supplemental_collision_induced_dissociation, MS_temperature_chromatogram, MS_time_array,
    MS_total_ion_current, MS_total_ion_current_chromatogram, MS_volt_second_per_square_centimeter,
    MS_wavelength_array, ParamContainer, Result as ModelResult, ScanWindow, SpectrumIdentity,
    SpectrumList, SpectrumListIonMobility, SpectrumListPtr, SpectrumPtr, UO_absorbance_unit,
    UO_bar, UO_degree_Celsius, UO_microliters_per_minute, UO_millisecond, UO_pascal, UO_percent,
    UO_pounds_per_square_inch, UO_second, cv_term_info, time_in_seconds_helper,
};
use std::path::{Path, PathBuf};

pub(crate) struct MscBackend {
    pub(crate) path: PathBuf,
    list: SpectrumListPtr,
    /// The reader's own list, without the peak picking filter: it gives the MS level of a spectrum
    /// without reading the rest.
    pub(crate) unfiltered: SpectrumListPtr,
    chromatograms: MscChromatograms,
    /// [`crate::Settings::decode_ms1`].
    decode_ms1: bool,
    format: Format,
    /// The instrument, software and start time msconvert writes.
    metadata: rawbridge_msdata::model::MSData,
    /// What the file holds that is not a spectrum of this run, and why (for the read report).
    excluded: Vec<(String, usize)>,
    pub(crate) notes: Vec<String>,
    /// The data processing the peak picking filter gives the spectra it centroids.
    picked_processing: Option<rawbridge_msdata::model::DataProcessingPtr>,
    /// What a cut file lacks. Looked at when a spectrum fails.
    truncated: std::sync::OnceLock<Option<String>>,
}

/// The msconvert reader for `format`, when its feature is compiled in.
fn reader(format: Format) -> Option<Box<dyn rawbridge_msdata::io::Reader>> {
    #[allow(unreachable_patterns)]
    match format {
        #[cfg(feature = "bruker")]
        Format::BrukerTdf | Format::BrukerTsf => {
            Some(Box::new(crate::adapters::bruker::ReaderBruker))
        }
        #[cfg(feature = "bruker")]
        Format::BrukerBaf => Some(Box::new(crate::adapters::bruker_baf::ReaderBrukerBaf)),
        #[cfg(feature = "waters")]
        Format::Waters => Some(Box::new(crate::adapters::waters::ReaderWaters)),
        #[cfg(feature = "sciex")]
        Format::SciexWiff => Some(Box::new(crate::adapters::sciex::ReaderABI)),
        #[cfg(feature = "sciex")]
        Format::SciexWiff2 => Some(Box::new(crate::adapters::sciex::ReaderABIWiff2)),
        #[cfg(feature = "agilent")]
        Format::Agilent => Some(Box::new(crate::adapters::agilent::ReaderAgilent)),
        #[cfg(feature = "shimadzu")]
        Format::Shimadzu => Some(Box::new(crate::adapters::shimadzu::ReaderShimadzu)),
        #[cfg(feature = "uimf")]
        Format::Uimf => Some(Box::new(crate::adapters::uimf::ReaderUimf)),
        #[cfg(feature = "mobilion")]
        Format::Mobilion => Some(Box::new(crate::adapters::mobilion::ReaderMobilion)),
        #[cfg(feature = "mzml")]
        Format::MzML => Some(Box::new(rawbridge_formats::mzml::read::ReaderMzML)),
        #[cfg(feature = "mgf")]
        Format::Mgf => Some(Box::new(rawbridge_formats::mgf::MgfReader)),
        #[cfg(feature = "mzmlb")]
        Format::MzMLb => Some(Box::new(rawbridge_formats::hdf5fmt::ReaderMzMLb)),
        #[cfg(feature = "mzmlb")]
        Format::Mz5 => Some(Box::new(rawbridge_formats::hdf5fmt::ReaderMz5)),
        _ => None,
    }
}

/// Whether this build reads `format` through an msconvert adapter.
pub(crate) fn supports(format: Format) -> bool {
    reader(format).is_some()
}

impl MscBackend {
    pub(crate) fn open(path: &Path, format: Format, settings: &crate::Settings) -> Result<Self> {
        let reader = reader(format).ok_or(Error::FeatureDisabled {
            path: path.to_path_buf(),
            format,
            feature: format.feature(),
        })?;
        let filter = peak_picking_filter(&settings.peak_picking)?;
        let mut run = Self::open_with_reader(
            path,
            format,
            reader.as_ref(),
            &settings.reader_config(format),
            run_index(format, settings),
            filter.as_deref(),
        )
        .map_err(|e| match e {
            Error::Reader { .. } | Error::Io { .. } => {
                crate::truncated::check(path, format, None).unwrap_or(e)
            }
            e => e,
        })?;
        run.decode_ms1 = settings.decode_ms1;
        Ok(run)
    }

    /// Open run `run` of `path` with a given msconvert reader and config, wrapping the spectrum
    /// list in the msconvert `--filter` `filter` when one is given (peak picking).
    pub(crate) fn open_with_reader(
        path: &Path,
        format: Format,
        reader: &dyn rawbridge_msdata::io::Reader,
        config: &rawbridge_msdata::io::ReaderConfig,
        run: usize,
        filter: Option<&str>,
    ) -> Result<Self> {
        let reader_error = |e: rawbridge_msdata::io::Error| match e {
            rawbridge_msdata::io::Error::Unsupported(reason) => Error::Unsupported {
                path: path.to_path_buf(),
                format: Some(format),
                reason,
            },
            rawbridge_msdata::io::Error::Io(source) => Error::Io {
                path: path.to_path_buf(),
                source,
            },
            other => Error::Reader {
                path: path.to_path_buf(),
                format,
                message: other.to_string(),
            },
        };
        let text = path.to_str().ok_or_else(|| Error::Unsupported {
            path: path.to_path_buf(),
            format: Some(format),
            reason: "the path is not valid UTF-8".into(),
        })?;
        let head = rawbridge_msdata::io::read_head(text, 512).map_err(reader_error)?;
        let mut msd = reader
            .read(text, &head, run, config)
            .map_err(reader_error)?;
        let no_list = || Error::Reader {
            path: path.to_path_buf(),
            format,
            message: "the reader produced no spectrum list".into(),
        };
        #[cfg(feature = "uimf")]
        if config.combine_ion_mobility_spectra && format == Format::Uimf {
            // msconvert has no such form of UIMF, so its reader ignores the setting
            let scans = msd.run.spectrum_list_ptr.clone().ok_or_else(no_list)?;
            if let Some(frames) = crate::adapters::uimf::combined::FramesUimf::new(scans) {
                msd.run.spectrum_list_ptr = Some(std::sync::Arc::new(frames));
            }
        }
        if matches!(format, Format::MzML | Format::MzMLb | Format::Mz5) {
            // the file decides how its arrays are stored
            let stored = msd.run.spectrum_list_ptr.clone().ok_or_else(no_list)?;
            msd.run.spectrum_list_ptr = Some(std::sync::Arc::new(FloatArrays(stored)));
        }
        let unfiltered = msd.run.spectrum_list_ptr.clone().ok_or_else(no_list)?;
        if let Some(filter) = filter {
            apply_filter(path, format, &mut msd, filter)?;
        }
        let list = msd.run.spectrum_list_ptr.clone().ok_or_else(no_list)?;
        let mut excluded = Vec::new();
        let mut notes = Vec::new();
        if format == Format::SciexWiff {
            let names = reader.read_ids(text, &head).map_err(reader_error)?;
            other_samples(&names, run, &mut excluded, &mut notes);
        }
        #[cfg(feature = "waters")]
        if let Some(waters) = unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::waters::SpectrumListWaters>()
        {
            excluded.extend(waters.left_out().iter().filter(|(_, n)| *n > 0).cloned());
        }
        #[cfg(feature = "sciex")]
        if let Some(sciex) = unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::sciex::SpectrumListABI>()
            && sciex.cut_cycle_scans() > 0
        {
            excluded.push((
                "SCIEX scans of an incomplete last cycle (msconvert leaves them out)".into(),
                sciex.cut_cycle_scans(),
            ));
        }
        #[cfg(feature = "bruker")]
        if let Some(bruker) = unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::bruker::SpectrumListBruker>()
        {
            excluded.extend(bruker.left_out().map(|(why, n)| (why.to_string(), n)));
        }
        // The vendors whose SRM and SIM data are chromatograms.
        let srm_vendor = matches!(
            format,
            Format::SciexWiff | Format::Agilent | Format::Shimadzu
        );
        if let (true, Some(vendor), Some(chromatograms)) = (
            srm_vendor,
            format.vendor(),
            msd.run.chromatogram_list_ptr.as_ref(),
        ) {
            transitions_as_chromatograms(vendor, config, chromatograms.as_ref(), &mut excluded);
        }
        Ok(MscBackend {
            path: path.to_path_buf(),
            picked_processing: filter.and_then(|_| list.data_processing_ptr()),
            truncated: std::sync::OnceLock::new(),
            list,
            unfiltered,
            decode_ms1: true,
            format,
            chromatograms: MscChromatograms {
                path: path.to_path_buf(),
                list: msd.run.chromatogram_list_ptr.clone(),
                // msconvert labels the seconds of the Mobilion TIC as minutes
                time_unit: (format == Format::Mobilion).then_some(UO_second),
            },
            excluded,
            notes,
            metadata: msd,
        })
    }

    /// What the vendor's reader says about the run; `None` for the formats without one.
    fn native_info(&self) -> Option<crate::RunInfo> {
        #[allow(unused_variables)]
        let list = self.unfiltered.as_any();
        #[cfg(feature = "waters")]
        if let Some(l) = list.downcast_ref::<crate::adapters::waters::SpectrumListWaters>() {
            return Some(l.run_info());
        }
        #[cfg(feature = "agilent")]
        if let Some(l) = list.downcast_ref::<crate::adapters::agilent::SpectrumListAgilent>() {
            return Some(l.run_info());
        }
        #[cfg(feature = "bruker")]
        if let Some(l) = list.downcast_ref::<crate::adapters::bruker::SpectrumListBruker>() {
            return Some(l.run_info());
        }
        #[cfg(feature = "bruker")]
        if let Some(l) = list.downcast_ref::<crate::adapters::bruker_baf::SpectrumListBrukerBaf>() {
            return Some(l.run_info());
        }
        #[cfg(feature = "shimadzu")]
        if let Some(l) = list.downcast_ref::<crate::adapters::shimadzu::SpectrumListShimadzu>() {
            return Some(l.run_info());
        }
        #[cfg(feature = "sciex")]
        if let Some(l) = list.downcast_ref::<crate::adapters::sciex::SpectrumListABI>() {
            return Some(l.run_info(&self.path));
        }
        None
    }

    /// The run information in msconvert's terms (mzML, Mobilion, UIMF), without the general terms it
    /// writes when it does not know the instrument.
    fn metadata_info(&self) -> crate::RunInfo {
        let stated = |s: &str| {
            let s = s.trim();
            (!s.is_empty() && s != "N/A" && s != "unknown").then(|| s.to_string())
        };
        let mut info = crate::RunInfo::default();
        let run = &self.metadata.run;
        let first = || self.metadata.instrument_configuration_ptrs.first();
        let default = run.default_instrument_configuration_ptr.as_ref();
        if let Some(ic) = default.or_else(first) {
            let named = ic.params.user_param("instrument model").value;
            info.instrument_model = stated(&named).or_else(|| {
                let term = cv_term_info(ic.params.cv_param_child_ref(MS_instrument_model)?.cvid);
                // The term itself and a manufacturer's ("Waters instrument model") name no model.
                (!term.name.ends_with("instrument model")).then(|| term.name.to_string())
            });
            let serial = ic.params.cv_param_ref(MS_instrument_serial_number);
            info.serial_number = serial.and_then(|p| stated(&p.value));
        }
        // these two files state no time zone that is read; msconvert adds a Z
        let zone = match self.format {
            Format::Mobilion | Format::Uimf => "Z",
            _ => "",
        };
        let time = &run.start_time_stamp;
        info.start_time = stated(time.strip_suffix(zone).unwrap_or(time));
        for software in &self.metadata.software_ptrs {
            if let Some(term) = software.params.cv_param_child_ref(MS_acquisition_software) {
                let name = if term.cvid == MS_acquisition_software {
                    software.id.clone()
                } else {
                    cv_term_info(term.cvid).name.to_string()
                };
                let version = stated(&software.version);
                info.software.push(crate::Software::new(name, version));
            }
        }
        info
    }

    pub(crate) fn spectrum_error(&self, index: usize, message: String) -> Error {
        let truncated = self
            .truncated
            .get_or_init(|| crate::truncated::missing(&self.path, self.format));
        match truncated {
            Some(missing) => {
                // the spectrum can have failed for another reason
                // the error names the path already
                let path = self.path.display();
                let said = message
                    .replace(&format!("{path}{}", std::path::MAIN_SEPARATOR), "")
                    .replace(&format!("{path}: "), "");
                let detail = format!("{said}; {missing}");
                crate::truncated::error(&self.path, self.format, Some(index), detail)
            }
            None => Error::Spectrum {
                path: self.path.clone(),
                index,
                message,
            },
        }
    }

    /// Whether the peak picking filter centroided `s`: it then gives it its own data processing.
    fn is_picked(&self, s: &rawbridge_msdata::model::Spectrum) -> bool {
        let filter = self.picked_processing.as_ref();
        filter
            .zip(s.data_processing_ptr.as_ref())
            .is_some_and(|(filter, own)| std::sync::Arc::ptr_eq(filter, own))
    }

    /// The msconvert spectrum list.
    #[cfg(feature = "thermo-msconvert")]
    pub(crate) fn into_list(self) -> SpectrumListPtr {
        self.list
    }
}

/// The msconvert `--filter` of `settings.peak_picking`, checked, or `None` when it is off.
fn peak_picking_filter(settings: &crate::PeakPickingSettings) -> Result<Option<String>> {
    if !settings.enabled {
        return Ok(None);
    }
    levels(settings)?;
    Ok(settings.msconvert_filter())
}

/// The MS levels of `settings`.
fn levels(settings: &crate::PeakPickingSettings) -> Result<rawbridge_filters::IntegerSet> {
    let text = settings.ms_levels.trim();
    // One filter argument: whitespace inside it would split it into further arguments.
    let one = !text.is_empty() && !text.contains(char::is_whitespace);
    let levels = one.then(|| rawbridge_filters::IntegerSet::parsed(text).ok());
    levels.flatten().ok_or_else(|| Error::Settings {
        setting: "peak_picking.ms_levels".into(),
        reason: format!(
            "{:?} must be a level or a range of levels, e.g. \"2\", \"1-2\" or \"2-\"",
            settings.ms_levels
        ),
    })
}

/// The picker and MS levels of `settings` for spectra read without a msconvert spectrum list
/// (Thermo), or `None` when picking is off. The detectors are those `--filter`
/// [`crate::PeakPickingSettings::msconvert_filter`] builds.
#[cfg(feature = "thermo")]
pub(crate) fn peak_picker(settings: &crate::PeakPickingSettings) -> Result<Option<PeakPicker>> {
    use rawbridge_filters::spectrum::peak_picking::{
        CwtPeakDetector, GaussianFitPeakDetector, LocalMaximumPeakDetector,
    };
    if !settings.enabled {
        return Ok(None);
    }
    Ok(Some(PeakPicker {
        detector: match settings.algorithm {
            crate::PeakPickingAlgorithm::LocalMaximum => Box::new(LocalMaximumPeakDetector::new(3)),
            crate::PeakPickingAlgorithm::Cwt => Box::new(CwtPeakDetector::new(1.0, 0, 0.1, false)),
            crate::PeakPickingAlgorithm::Gaussian => Box::new(GaussianFitPeakDetector::default()),
        },
        ms_levels: settings.ms_levels.trim().to_string(),
        levels: levels(settings)?,
    }))
}

/// See [`peak_picker`].
#[cfg(feature = "thermo")]
pub(crate) struct PeakPicker {
    detector: Box<dyn rawbridge_filters::spectrum::peak_picking::PeakDetector>,
    levels: rawbridge_filters::IntegerSet,
    /// The setting `levels` was parsed from.
    pub(crate) ms_levels: String,
}

#[cfg(feature = "thermo")]
impl PeakPicker {
    /// The peaks of a profile, or `None` for an MS level that is not picked.
    #[allow(clippy::type_complexity)]
    pub(crate) fn pick(
        &self,
        ms_level: u8,
        mz: &[f64],
        intensity: &[f64],
    ) -> Option<std::result::Result<(Vec<f64>, Vec<f64>), String>> {
        if !self.levels.contains(i32::from(ms_level)) {
            return None;
        }
        let (mut x, mut y) = (Vec::new(), Vec::new());
        Some(
            self.detector
                .detect(mz, intensity, &mut x, &mut y)
                .map(|()| (x, y)),
        )
    }
}

/// Wrap the spectrum list in the msconvert `--filter` `filter`, as msconvert does, but keep the ion
/// mobility of picked peaks.
fn apply_filter(
    path: &Path,
    format: Format,
    msd: &mut rawbridge_msdata::model::MSData,
    filter: &str,
) -> Result<()> {
    let Some(list) = msd.run.spectrum_list_ptr.clone() else {
        return Ok(());
    };
    let context = rawbridge_filters::FilterContext {
        keep_ion_mobility: true,
        unstated_ms_level_is_1: true,
        ..rawbridge_filters::FilterContext::new(msd)
    };
    let filtered =
        rawbridge_filters::wrap_list(list, filter, &context).map_err(|e| Error::Unsupported {
            path: path.to_path_buf(),
            format: Some(format),
            reason: format!("--filter \"{filter}\": {e}"),
        })?;
    msd.filter_applied();
    msd.run.spectrum_list_ptr = Some(filtered);
    Ok(())
}

/// The run of a multi-run file to read: the SCIEX sample, else the first (only) run.
fn run_index(format: Format, settings: &crate::Settings) -> usize {
    match format {
        Format::SciexWiff => settings.sciex.sample,
        _ => 0,
    }
}

/// A WIFF holding several samples: one run reads one; the others are listed, not dropped
/// silently.
fn other_samples(
    names: &[String],
    run: usize,
    excluded: &mut Vec<(String, usize)>,
    notes: &mut Vec<String>,
) {
    if names.len() < 2 {
        return;
    }
    excluded.push((
        format!(
            "SCIEX samples other than sample {} of {} (sciex.sample = {run}; open with another sciex.sample to read them)",
            run + 1,
            names.len()
        ),
        names.len() - 1,
    ));
    let others: Vec<String> = names
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != run)
        .map(|(i, name)| format!("{i}: {name}"))
        .collect();
    notes.push(format!(
        "SCIEX samples not read in this run (sciex.sample: name): {}",
        others.join(", ")
    ));
}

/// SRM/MRM and SIM data a vendor reader reports as chromatograms instead of spectra under the
/// current settings (msconvert's defaults), counted from the chromatogram ids pwiz gives them
/// (`SRM SIC ...`, `SIM SIC ...`): one per transition or SIM ion.
fn transitions_as_chromatograms(
    vendor: &str,
    config: &rawbridge_msdata::io::ReaderConfig,
    chromatograms: &dyn rawbridge_msdata::model::ChromatogramList,
    excluded: &mut Vec<(String, usize)>,
) {
    let (mut srm, mut sim) = (0, 0);
    for i in 0..chromatograms.size() {
        let Ok(identity) = chromatograms.chromatogram_identity(i) else {
            continue;
        };
        let id = identity.id.trim_start_matches("- ");
        if id.starts_with("SRM SIC") {
            srm += 1;
        } else if id.starts_with("SIM SIC") {
            sim += 1;
        }
    }
    if srm > 0 && !config.srm_as_spectra {
        // Shimadzu SRM data as spectra are not supported, so there is no setting to name
        let why = if vendor == "shimadzu" {
            "SRM/MRM transitions read as chromatograms, not spectra".to_string()
        } else {
            format!(
                "SRM/MRM transitions read as chromatograms, not spectra ({vendor}.srm_as_spectra = false, msconvert's default)"
            )
        };
        excluded.push((why, srm));
    }
    if sim > 0 && !config.sim_as_spectra {
        excluded.push((
            format!(
                "SIM ions read as chromatograms, not spectra ({vendor}.sim_as_spectra = false, msconvert's default)"
            ),
            sim,
        ));
    }
}

impl Backend for MscBackend {
    fn len(&self) -> usize {
        self.list.size()
    }

    fn describe(&self, report: &mut crate::ReadReport) {
        for (why, n) in &self.excluded {
            *report.excluded.entry(why.clone()).or_default() += n;
        }
        report.notes.extend(self.notes.iter().cloned());
        let chromatograms = self.chromatograms.len();
        if self.list.size() == 0 && chromatograms > 0 {
            report.notes.push(format!(
                "The run has no spectra. Its data are {chromatograms} chromatograms: read them with chromatograms()."
            ));
        }
    }

    fn info(&self) -> Result<crate::RunInfo> {
        let mut info = self.native_info().unwrap_or_else(|| self.metadata_info());
        let (msd, list) = (&self.metadata, self.unfiltered.as_ref());
        crate::instrument::fill(&mut info, self.format, msd, list);
        Ok(info)
    }

    fn chromatograms(&self) -> Result<Box<dyn Source>> {
        Ok(Box::new(self.chromatograms.clone()))
    }

    fn get(&self, index: usize, peaks: bool) -> Result<(Spectrum, crate::Remarks)> {
        if peaks && !self.decode_ms1 {
            let metadata = match self.ms_level(index) {
                Some(1) => true,
                Some(_) => false,
                None => self.read(index, false)?.0.ms_level == 1,
            };
            return self.read(index, !metadata);
        }
        self.read(index, peaks)
    }

    fn ms_level(&self, index: usize) -> Option<u8> {
        if let Some(level) = self.unfiltered.known_ms_level(index) {
            return u8::try_from(level).ok();
        }
        let s = self
            .unfiltered
            .spectrum_with_detail(index, DetailLevel::InstantMetadata)
            .ok()?;
        stated_ms_level(&s)
    }

    fn native_id(&self, index: usize) -> Option<std::borrow::Cow<'_, str>> {
        let identity = self.list.make_spectrum_identity(index).ok()?;
        Some(identity.id.into())
    }
}

impl MscBackend {
    #[cfg(feature = "agilent")]
    fn agilent(&self) -> Option<&crate::adapters::agilent::SpectrumListAgilent> {
        self.unfiltered.as_any().downcast_ref()
    }

    /// Whether msconvert's reader leaves out, in a read without peaks, metadata that it computes
    /// from the peaks it decodes anyway: the base peak of Agilent ion mobility spectra.
    fn computes_metadata_from_peaks(&self) -> bool {
        #[cfg(feature = "agilent")]
        if let Some(list) = self.agilent() {
            return list.has_ion_mobility();
        }
        false
    }

    /// Take out what msconvert writes of a spectrum in place of a value the file does not have.
    #[allow(unused_variables)]
    fn correct(&self, index: usize, s: &mut Spectrum) {
        #[cfg(feature = "agilent")]
        if let Some(list) = self.agilent() {
            let energy_unknown = list.energy_unknown(index);
            for precursor in &mut s.precursors {
                // the total ion current of the MS/MS scan itself
                precursor.intensity = None;
                if energy_unknown {
                    precursor.collision_energy = None;
                }
            }
            // msconvert writes them times a factor of the scan
            if let Some((tic, base_peak)) = list.unscaled_totals(index) {
                (s.tic, s.base_peak_intensity) = (Some(tic), Some(base_peak));
            }
        }
        #[cfg(feature = "bruker")]
        if self
            .unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::bruker::SpectrumListBruker>()
            .is_some_and(|bruker| bruker.is_part_of_frame(index))
        {
            // msconvert writes those of the whole frame
            (s.tic, s.base_peak_mz, s.base_peak_intensity) = (None, None, None);
        }
        #[cfg(feature = "waters")]
        if let Some(waters) = self
            .unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::waters::SpectrumListWaters>()
        {
            waters.correct(index, s);
        }
    }

    #[allow(unused_variables)]
    fn known(&self, index: usize) -> Known {
        #[cfg(feature = "shimadzu")]
        if let Some(l) = self
            .unfiltered
            .as_any()
            .downcast_ref::<crate::adapters::shimadzu::SpectrumListShimadzu>()
        {
            return l.known(index);
        }
        Known::default()
    }

    /// The spectrum at `index`, with peaks when asked for, whatever its MS level.
    fn read(&self, index: usize, peaks: bool) -> Result<(Spectrum, crate::Remarks)> {
        // The peak picking filter decodes and picks even at this detail level, as pwiz's does.
        let list = if peaks { &self.list } else { &self.unfiltered };
        let s = list
            .spectrum(index, peaks || self.computes_metadata_from_peaks())
            .map_err(|e| self.spectrum_error(index, e.to_string()))?;
        let mut out = convert_known(&s, self.known(index));
        self.correct(index, &mut out);
        if !peaks {
            out.clear_peaks();
        }
        out.metadata_only = !peaks;
        let remarks = crate::Remarks {
            picked: peaks && self.is_picked(&s),
            ..crate::Remarks::default()
        };
        Ok((out, remarks))
    }
}

/// The spectra of a file format, with the arrays [`convert`] and the peak picking filter read as
/// floating-point numbers: the mzML and mzMLb readers keep arrays the file stores as integers apart.
struct FloatArrays(SpectrumListPtr);

impl FloatArrays {
    fn with_floats(mut s: SpectrumPtr) -> SpectrumPtr {
        let is_read = |a: &IntegerDataArrayPtr| {
            let exact = [
                MS_m_z_array,
                MS_wavelength_array,
                MS_intensity_array,
                MS_scanning_quadrupole_position_lower_bound_m_z_array,
                MS_scanning_quadrupole_position_upper_bound_m_z_array,
            ];
            exact.into_iter().any(|term| a.params.has_cv_param(term))
                || a.params.has_cv_param_child(MS_ion_mobility_array)
        };
        if s.integer_data_array_ptrs.iter().any(is_read) {
            let s = std::sync::Arc::make_mut(&mut s);
            let arrays = std::mem::take(&mut s.integer_data_array_ptrs);
            for a in arrays {
                if is_read(&a) {
                    s.binary_data_array_ptrs
                        .push(std::sync::Arc::new(BinaryDataArray {
                            data_processing_ptr: a.data_processing_ptr.clone(),
                            data: a.data.iter().map(|&v| v as f64).collect(),
                            params: a.params.clone(),
                        }));
                } else {
                    s.integer_data_array_ptrs.push(a);
                }
            }
        }
        s
    }
}

impl SpectrumList for FloatArrays {
    fn size(&self) -> usize {
        self.0.size()
    }
    fn spectrum_identity(&self, index: usize) -> ModelResult<&SpectrumIdentity> {
        self.0.spectrum_identity(index)
    }
    fn make_spectrum_identity(&self, index: usize) -> ModelResult<SpectrumIdentity> {
        self.0.make_spectrum_identity(index)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> ModelResult<SpectrumPtr> {
        self.0
            .spectrum(index, get_binary_data)
            .map(Self::with_floats)
    }
    fn spectrum_with_detail(&self, index: usize, level: DetailLevel) -> ModelResult<SpectrumPtr> {
        self.0
            .spectrum_with_detail(index, level)
            .map(Self::with_floats)
    }
    fn known_ms_level(&self, index: usize) -> Option<i32> {
        self.0.known_ms_level(index)
    }
    fn find(&self, id: &str) -> usize {
        self.0.find(id)
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.0.data_processing_ptr()
    }
    fn warn_once(&self, msg: &str) {
        self.0.warn_once(msg);
    }
    fn calibration_spectra_are_omitted(&self) -> bool {
        self.0.calibration_spectra_are_omitted()
    }
    fn peak_picking_note(&self) -> Option<String> {
        self.0.peak_picking_note()
    }
    fn benefits_from_worker_threads(&self) -> bool {
        self.0.benefits_from_worker_threads()
    }
    fn read_ahead_batch(&self) -> usize {
        self.0.read_ahead_batch()
    }
    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        self.0.as_ion_mobility()
    }
}

/// The chromatograms of a msconvert list.
#[derive(Clone)]
struct MscChromatograms {
    path: PathBuf,
    list: Option<ChromatogramListPtr>,
    /// The unit of the times, where msconvert states a wrong one.
    time_unit: Option<CVID>,
}

impl Source for MscChromatograms {
    fn len(&self) -> usize {
        self.list.as_ref().map_or(0, |list| list.size())
    }

    fn get(&self, index: usize) -> Result<Chromatogram> {
        let error = |message: String| Error::Chromatogram {
            path: self.path.clone(),
            index,
            message,
        };
        let Some(list) = &self.list else {
            return Err(Error::IndexOutOfRange { index, len: 0 });
        };
        let c = list
            .chromatogram(index, true)
            .map_err(|e| error(e.to_string()))?;
        #[allow(unused_mut)] // changed below for some vendors only
        let mut c = convert_chromatogram(index, &c, self.time_unit).map_err(error)?;
        #[cfg(feature = "sciex")]
        if let Some(stated) = list
            .as_any()
            .downcast_ref::<crate::adapters::sciex::ChromatogramListABI>()
            .and_then(|l| l.stated_unit(index))
        {
            c.unit = unit_named(stated);
        }
        #[cfg(feature = "agilent")]
        if let Some(agilent) = list
            .as_any()
            .downcast_ref::<crate::adapters::agilent::ChromatogramListAgilent>()
        {
            if let Some((values, unit)) = agilent.recorded(index) {
                c.values = values;
                c.unit = unit_named(&unit);
            }
            if agilent.energy_unknown(index) {
                c.collision_energy = None;
            }
        }
        Ok(c)
    }
}

/// The unit a vendor's file states as text; `None` when it states none.
#[cfg(any(feature = "agilent", feature = "sciex"))]
fn unit_named(stated: &str) -> Option<ChromatogramUnit> {
    use ChromatogramUnit as U;
    let stated = stated.trim();
    // the micro sign and the Greek letter mu
    let plain = stated.to_lowercase().replace(['\u{b5}', '\u{3bc}'], "u");
    Some(match plain.as_str() {
        "" => return None,
        "psi" => U::Psi,
        "bar" => U::Bar,
        "pa" => U::Pascal,
        "ul/min" => U::MicrolitersPerMinute,
        "abs" => U::AbsorbanceUnit,
        "mau" => U::Other("milliabsorbance units".into()),
        "nl/min" => U::Other("nanoliters per minute".into()),
        "ml/min" => U::Other("milliliters per minute".into()),
        _ => U::Other(stated.to_string()),
    })
}

/// A msconvert chromatogram as a rawbridge [`Chromatogram`].
fn convert_chromatogram(
    index: usize,
    c: &rawbridge_msdata::model::Chromatogram,
    time_unit: Option<CVID>,
) -> std::result::Result<Chromatogram, String> {
    let name = |cvid: CVID| cv_term_info(cvid).name.to_string();
    let kind = match c.params.cv_param_child_ref(MS_chromatogram_type) {
        None => ChromatogramKind::Other("chromatogram".into()),
        Some(term) => match term.cvid {
            x if x == MS_total_ion_current_chromatogram => ChromatogramKind::Tic,
            x if x == MS_basepeak_chromatogram => ChromatogramKind::BasePeak,
            x if x == MS_selected_reaction_monitoring_chromatogram => ChromatogramKind::Srm,
            x if x == MS_selected_ion_monitoring_chromatogram => ChromatogramKind::Sim,
            x if x == MS_absorption_chromatogram => ChromatogramKind::Absorption,
            x if x == MS_emission_chromatogram => ChromatogramKind::Emission,
            x if x == MS_pressure_chromatogram => ChromatogramKind::Pressure,
            x if x == MS_flow_rate_chromatogram => ChromatogramKind::FlowRate,
            x if x == MS_temperature_chromatogram => ChromatogramKind::Temperature,
            other => ChromatogramKind::Other(name(other)),
        },
    };
    let (mut time, mut values, mut unit) = (Vec::new(), Vec::new(), None);
    // the parameters and values of an array, which the file may store as integers
    let array = |term: CVID| {
        let mut floats = c.binary_data_array_ptrs.iter();
        let mut integers = c.integer_data_array_ptrs.iter();
        let float = floats.find(|a| a.has_cv_param(term));
        float.map(|a| (&a.params, a.data.clone())).or_else(|| {
            let a = integers.find(|a| a.params.has_cv_param(term))?;
            Some((&a.params, a.data.iter().map(|&v| v as f64).collect()))
        })
    };
    if let (Some((time_params, times)), Some((params, intensities))) =
        (array(MS_time_array), array(MS_intensity_array))
    {
        let term = time_params.cv_param_ref(MS_time_array);
        let mut factor = CVParam::with_value(MS_time_array, 1.0);
        factor.units = time_unit.or(term.map(|t| t.units)).unwrap_or(CVID_Unknown);
        let seconds = if times.is_empty() {
            1.0
        } else {
            factor
                .time_in_seconds()
                .ok()
                .filter(|s| *s > 0.0)
                .ok_or("the times have no unit of time")?
        };
        if times.len() != intensities.len() {
            return Err(format!(
                "{} times for {} values",
                times.len(),
                intensities.len()
            ));
        }
        time = times.iter().map(|t| t * seconds).collect();
        values = intensities;
        let term = params.cv_param_ref(MS_intensity_array);
        unit = term.and_then(|t| match t.units {
            x if x == CVID_Unknown => None,
            x if x == MS_number_of_detector_counts => Some(ChromatogramUnit::Counts),
            x if x == UO_absorbance_unit => Some(ChromatogramUnit::AbsorbanceUnit),
            x if x == UO_pascal => Some(ChromatogramUnit::Pascal),
            x if x == UO_bar => Some(ChromatogramUnit::Bar),
            x if x == UO_pounds_per_square_inch => Some(ChromatogramUnit::Psi),
            x if x == UO_microliters_per_minute => Some(ChromatogramUnit::MicrolitersPerMinute),
            x if x == UO_degree_Celsius => Some(ChromatogramUnit::DegreeCelsius),
            x if x == UO_percent => Some(ChromatogramUnit::Percent),
            other => Some(ChromatogramUnit::Other(name(other))),
        });
    }
    // Waters: the unit of a trace msconvert has no term for, which it writes as counts
    if let Some(stated) = c.params.user_params.iter().find(|p| p.name == "units") {
        let stated = stated.value.trim();
        unit = (!stated.is_empty()).then(|| ChromatogramUnit::Other(stated.to_string()));
    }
    let target = |w: &ParamContainer| f64_of(w, MS_isolation_window_target_m_z);
    Ok(Chromatogram {
        index,
        native_id: c.id().to_string(),
        kind,
        time,
        values,
        unit,
        polarity: polarity(&c.params),
        precursor_mz: target(&c.precursor.isolation_window.params),
        product_mz: target(&c.product.isolation_window.params),
        collision_energy: f64_of(&c.precursor.activation.params, MS_collision_energy),
    })
}

fn polarity(c: &ParamContainer) -> Polarity {
    if c.has_cv_param(MS_positive_scan) {
        Polarity::Positive
    } else if c.has_cv_param(MS_negative_scan) {
        Polarity::Negative
    } else {
        Polarity::Unknown
    }
}

fn value<T: rawbridge_msdata::model::LexicalCast>(p: Option<&CVParam>) -> Option<T> {
    p.and_then(|p| p.value_as::<T>().ok())
}

fn f64_of(c: &ParamContainer, cvid: CVID) -> Option<f64> {
    value(c.cv_param_ref(cvid))
}

/// The intensity of an MGF `PEPMASS` with a tab before it: msconvert splits the line at a space
/// only, and leaves both numbers in the selected ion m/z.
fn after_tab(ion: &ParamContainer) -> Option<f64> {
    let (_, rest) = ion
        .cv_param_ref(MS_selected_ion_m_z)?
        .value
        .split_once('\t')?;
    rest.split_ascii_whitespace().next()?.parse().ok()
}

/// Whether `s` is a spectrum of light, from a diode array detector: its m/z array holds
/// wavelengths. The CV's terms for the three kinds have no common parent.
fn has_wavelengths(s: &rawbridge_msdata::model::Spectrum) -> bool {
    let kinds = [
        MS_EMR_spectrum,
        MS_absorption_spectrum,
        MS_emission_spectrum,
    ];
    kinds.into_iter().any(|kind| s.params.has_cv_param(kind))
}

/// The MS level the terms of `s` give: 0 for a spectrum of light whatever it states, 1 for a mass
/// spectrum that states 0, `None` when it states nothing.
fn stated_ms_level(s: &rawbridge_msdata::model::Spectrum) -> Option<u8> {
    if has_wavelengths(s) {
        return Some(0);
    }
    let level = value::<i32>(s.params.cv_param_ref(MS_ms_level))?;
    u8::try_from(level).ok().map(|level| level.max(1))
}

/// The spectrum type term of `s`. "mass spectrum" alone says no more than that it is one.
fn spectrum_type(s: &rawbridge_msdata::model::Spectrum) -> Option<SpectrumType> {
    use SpectrumType as T;
    // the special types first: a file may name MS1 or MSn beside them
    let known = [
        (MS_SIM_spectrum, T::Sim),
        (MS_SRM_spectrum, T::Srm),
        (MS_CRM_spectrum, T::Crm),
        (MS_precursor_ion_spectrum, T::PrecursorIon),
        (MS_constant_neutral_loss_spectrum, T::ConstantNeutralLoss),
        (MS_constant_neutral_gain_spectrum, T::ConstantNeutralGain),
        (MS_calibration_spectrum, T::Calibration),
        (MS_absorption_spectrum, T::Absorption),
        (MS_emission_spectrum, T::Emission),
        (MS_EMR_spectrum, T::ElectromagneticRadiation),
        (MS_MS1_spectrum, T::Ms1),
        (MS_MSn_spectrum, T::Msn),
    ];
    let named = known
        .into_iter()
        .find(|(term, _)| s.params.has_cv_param(*term));
    if let Some((_, kind)) = named {
        return Some(kind);
    }
    let term = s.params.cv_param_child_ref(MS_spectrum_type)?.cvid;
    (term != MS_mass_spectrum && term != MS_spectrum_type)
        .then(|| T::Other(cv_term_info(term).name.to_string()))
}

/// Whether a native id is that of a combined frame. The mobility msconvert states for its scan is the
/// middle of the range, not a measured value.
fn is_combined(native_id: &str) -> bool {
    native_id.starts_with("merged=")
}

fn mobility(c: &ParamContainer) -> Option<IonMobility> {
    if let Some(v) = f64_of(c, MS_inverse_reduced_ion_mobility) {
        return Some(IonMobility {
            value: v,
            unit: IonMobilityUnit::InverseK0VsPerCm2,
        });
    }
    milliseconds(c.cv_param_ref(MS_ion_mobility_drift_time)).map(|v| IonMobility {
        value: v,
        unit: IonMobilityUnit::DriftTimeMs,
    })
}

/// How many milliseconds one of `units` is; `None` when it is not a unit of time. A term without
/// a unit is in milliseconds, as every vendor reader writes drift and injection times.
fn milliseconds_per(units: CVID) -> Option<f64> {
    if units == CVID_Unknown || units == UO_millisecond {
        return Some(1.0);
    }
    let seconds = time_in_seconds_helper(units, 1.0);
    (seconds > 0.0).then_some(seconds * 1e3)
}

/// A drift or injection time in milliseconds, whatever unit of time it is stated in.
fn milliseconds(p: Option<&CVParam>) -> Option<f64> {
    Some(value::<f64>(p)? * milliseconds_per(p?.units)?)
}

/// The 1/K0 range of a combined timsTOF spectrum, which msconvert writes as two user params.
fn mobility_range(c: &ParamContainer) -> Option<(f64, f64)> {
    let limit = |name: &str| {
        let p = c.user_params.iter().find(|p| p.name == name)?;
        let value: f64 = p.value.trim().parse().ok()?;
        (p.units == MS_Vs_cm_2 && value.is_finite()).then_some(value)
    };
    Some((
        limit("ion mobility lower limit")?,
        limit("ion mobility upper limit")?,
    ))
}

/// Whether a scan of this type scans its precursors: msconvert's selected ion m/z and isolation
/// target are then the loss, the gain or the fixed product ion.
fn selects_no_ion(kind: Option<&SpectrumType>) -> bool {
    matches!(
        kind,
        Some(
            SpectrumType::PrecursorIon
                | SpectrumType::ConstantNeutralLoss
                | SpectrumType::ConstantNeutralGain
        )
    )
}

/// Whether msconvert's selected ion m/z (of an ion without a charge) stands for no selected ion:
///
/// - all-ion fragmentation (Waters MSe, HDMSe and SONAR, Agilent All Ions, Mobilion, Bruker bbCID):
///   the target of an isolation window that covers the whole scan window;
/// - UIMF, which records no isolation: the middle of the scan window, without an isolation window.
///
/// Scans without a selected ion by their type are [`selects_no_ion`]'s.
fn is_placeholder(
    s: &rawbridge_msdata::model::Spectrum,
    p: &Precursor,
    scan_window: Option<(f64, f64)>,
    mz: f64,
) -> bool {
    let Some(target) = p.isolation_target_mz else {
        // only UIMF's native ids have a frame type
        return s.id().starts_with("frame=") && s.id().contains(" frameType=");
    };
    mz == target && scan_window.is_some_and(|window| p.isolates_all_of(window))
}

/// The base peak m/z msconvert writes, unless it cannot be one: further than 1 m/z outside every scan
/// window and from every returned peak. Then the m/z of the most intense returned peak, or `None`
/// without peaks, or when all have intensity 0. msconvert writes the m/z of time bin 0 (7e-8) for a SCIEX TOF spectrum whose
/// largest count is that of its first record.
fn base_peak_mz(stated: f64, windows: &[ScanWindow], mz: &[f64], intensity: &[f32]) -> Option<f64> {
    const MARGIN: f64 = 1.0;
    let outside = |w: &ScanWindow| {
        let limit = |cvid| f64_of(&w.params, cvid);
        match (
            limit(MS_scan_window_lower_limit),
            limit(MS_scan_window_upper_limit),
        ) {
            (Some(low), Some(high)) if low <= high => {
                stated < low - MARGIN || stated > high + MARGIN
            }
            // an impossible window says nothing, but no ion has m/z 0
            (Some(_), Some(_)) => stated <= 0.0,
            _ => false,
        }
    };
    let elsewhere = !windows.is_empty() && windows.iter().all(outside);
    if !elsewhere || mz.iter().any(|m| (m - stated).abs() <= MARGIN) {
        return Some(stated);
    }
    let mut highest: Option<(f64, f32)> = None;
    for (&m, &i) in mz.iter().zip(intensity).filter(|(_, i)| **i > 0.0) {
        if highest.is_none_or(|(_, h)| i > h) {
            highest = Some((m, i));
        }
    }
    highest.map(|(m, _)| m)
}

/// What a reader knows of a spectrum that msconvert's terms state wrongly.
#[derive(Default)]
pub(crate) struct Known {
    pub(crate) spectrum_type: Option<SpectrumType>,
    pub(crate) mass_analyzer: Option<MassAnalyzer>,
}

/// A msconvert spectrum as a rawbridge [`Spectrum`].
pub(crate) fn convert(s: &rawbridge_msdata::model::Spectrum) -> Spectrum {
    convert_known(s, Known::default())
}

/// [`convert`], with `known` in place of what the terms state.
fn convert_known(s: &rawbridge_msdata::model::Spectrum, known: Known) -> Spectrum {
    let p = &s.params;
    let scan = s.scan_list.scans.first();
    let scan_params = scan.map(|sc| &sc.params);
    let from_scan_or_spectrum = |cvid: CVID| {
        scan_params
            .and_then(|sp| f64_of(sp, cvid))
            .or_else(|| f64_of(p, cvid))
    };
    let rt = scan_params
        .and_then(|sp| sp.cv_param_ref(MS_scan_start_time))
        .and_then(|c| c.time_in_seconds().ok())
        .unwrap_or(0.0);
    let mz = s.get_mz_array().map(|a| a.data.clone()).unwrap_or_default();
    let intensity: Vec<f32> = s
        .get_array_by_cvid(MS_intensity_array, false)
        .map(|a| a.data.iter().map(|&v| v as f32).collect())
        .unwrap_or_default();
    let ion_mobility = s.binary_data_array_ptrs.iter().find_map(|a| {
        let term = a.params.cv_param_child_ref(MS_ion_mobility_array)?;
        let (unit, factor) = array_mobility_unit(term)?;
        Some(IonMobilityArray {
            values: a.data.iter().map(|v| v * factor).collect(),
            unit,
        })
    });
    let array = |term| s.get_array_by_cvid(term, false).map(|a| a.data.clone());
    let quadrupole_range = array(MS_scanning_quadrupole_position_lower_bound_m_z_array)
        .zip(array(MS_scanning_quadrupole_position_upper_bound_m_z_array))
        .map(|(lower, upper)| QuadrupoleRangeArray { lower, upper });
    // the range of all windows, as the Thermo reader gives it
    let windows = scan.map_or(&[][..], |sc| &sc.scan_windows);
    let limits = windows.iter().filter_map(|w| {
        Some((
            f64_of(&w.params, MS_scan_window_lower_limit)?,
            f64_of(&w.params, MS_scan_window_upper_limit)?,
        ))
    });
    // msconvert writes the first ion to 0 for Shimadzu triple-quadrupole SIM scans
    let possible = limits.filter(|(low, high)| low <= high);
    let scan_window = possible.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let filter_string = scan_params
        .and_then(|sp| sp.cv_param_ref(MS_filter_string))
        .or_else(|| p.cv_param_ref(MS_filter_string))
        .map(|c| c.value.clone());
    let ms_level = stated_ms_level(s);
    let stated_type = spectrum_type(s);
    let mut precursors = Vec::new();
    // msconvert writes a precursor for Shimadzu triple-quadrupole MS1 scans, "MS1 spectrum" for SIM
    // too: the start of the range or the first ion
    let ms1 = ms_level == Some(1) && stated_type == Some(SpectrumType::Ms1);
    let spectrum_type = known.spectrum_type.or(stated_type);
    let no_ion = selects_no_ion(spectrum_type.as_ref());
    for pre in s.precursors.iter().filter(|_| !ms1) {
        let w = &pre.isolation_window.params;
        let activation = dissociation(&pre.activation.params);
        let volts = f64_of(&pre.activation.params, MS_collision_energy);
        let normalized = f64_of(&pre.activation.params, MS_normalized_collision_energy);
        let spectrum_ref = (!pre.spectrum_id.is_empty()).then(|| pre.spectrum_id.clone());
        let isolation = |term| f64_of(w, term).filter(|_| !no_ion);
        let base = Precursor {
            selected_mz: None,
            isolation_target_mz: isolation(MS_isolation_window_target_m_z),
            isolation_lower_offset: isolation(MS_isolation_window_lower_offset),
            isolation_upper_offset: isolation(MS_isolation_window_upper_offset),
            charge: None,
            intensity: None,
            ion_mobility: None,
            activation,
            collision_energy: volts.or(normalized),
            collision_energy_is_normalized: volts.is_none() && normalized.is_some(),
            spectrum_ref,
        };
        if pre.selected_ions.is_empty() {
            precursors.push(base);
            continue;
        }
        for ion in &pre.selected_ions {
            let ip = &ion.params;
            let selected_mz = f64_of(ip, MS_selected_ion_m_z).filter(|&mz| {
                !no_ion
                    && (ip.has_cv_param(MS_charge_state)
                        || !is_placeholder(s, &base, scan_window, mz))
            });
            precursors.push(Precursor {
                selected_mz,
                charge: value(ip.cv_param_ref(MS_charge_state)),
                intensity: after_tab(ip).or_else(|| f64_of(ip, MS_peak_intensity)),
                ion_mobility: mobility(ip),
                ..base.clone()
            });
        }
    }
    let base_peak_mz = f64_of(p, MS_base_peak_m_z)
        .and_then(|stated| base_peak_mz(stated, windows, &mz, &intensity));
    Spectrum {
        index: s.index(),
        native_id: s.id().to_string(),
        ms_level: ms_level.unwrap_or(1),
        spectrum_type,
        rt,
        polarity: polarity(p),
        centroided: p.has_cv_param(MS_centroid_spectrum),
        mz,
        intensity,
        scan_ion_mobility: if ion_mobility.is_some() || is_combined(s.id()) {
            None
        } else {
            scan_params.and_then(mobility)
        },
        ion_mobility,
        quadrupole_range,
        ion_mobility_range: mobility_range(p),
        faims_cv: from_scan_or_spectrum(MS_FAIMS_compensation_voltage),
        injection_time_ms: scan_params
            .and_then(|sp| milliseconds(sp.cv_param_ref(MS_ion_injection_time)))
            .or_else(|| milliseconds(p.cv_param_ref(MS_ion_injection_time))),
        tic: f64_of(p, MS_total_ion_current),
        base_peak_mz,
        base_peak_intensity: f64_of(p, MS_base_peak_intensity),
        scan_window,
        filter_string,
        // a diode-array (EMR) spectrum shares the MS run's configuration in pwiz but no mass
        // analyzer recorded it
        mass_analyzer: if has_wavelengths(s) {
            None
        } else {
            known.mass_analyzer.or_else(|| scan.and_then(mass_analyzer))
        },
        precursors,
        metadata_only: false,
    }
}

/// The last analyzer of the scan's instrument configuration (the analyzer that recorded the
/// spectrum: TOF on a Q-TOF), as a PSI-MS mass analyzer type.
fn mass_analyzer(scan: &rawbridge_msdata::model::Scan) -> Option<MassAnalyzer> {
    let ic = scan.instrument_configuration_ptr.as_ref()?;
    let analyzer = ic
        .component_list
        .iter()
        .filter(|c| c.type_ == rawbridge_msdata::model::ComponentType::Analyzer)
        .max_by_key(|c| c.order)?;
    let term = analyzer.params.cv_param_child_ref(MS_mass_analyzer_type)?;
    let info = cv_term_info(term.cvid);
    Some(MassAnalyzer::from_accession(info.id, info.name))
}

/// The unit of an ion mobility array term: from the term itself (1/K0 or drift time arrays), or
/// from its unit (the generic arrays Waters and Agilent write with milliseconds); and the factor
/// that gives the values that unit.
fn array_mobility_unit(term: &CVParam) -> Option<(IonMobilityUnit, f64)> {
    let k0 = [
        MS_mean_inverse_reduced_ion_mobility_array,
        MS_raw_inverse_reduced_ion_mobility_array,
        MS_deconvoluted_inverse_reduced_ion_mobility_array,
    ];
    let drift = [
        MS_mean_ion_mobility_drift_time_array,
        MS_raw_ion_mobility_drift_time_array,
        MS_deconvoluted_ion_mobility_drift_time_array,
    ];
    if k0.contains(&term.cvid) || term.units == MS_volt_second_per_square_centimeter {
        Some((IonMobilityUnit::InverseK0VsPerCm2, 1.0))
    } else if drift.contains(&term.cvid) || term.units != CVID_Unknown {
        milliseconds_per(term.units).map(|factor| (IonMobilityUnit::DriftTimeMs, factor))
    } else {
        None
    }
}

fn dissociation(c: &ParamContainer) -> Vec<Dissociation> {
    c.cv_param_children(MS_dissociation_method)
        .iter()
        .map(|cp| match cp.cvid {
            x if x == MS_collision_induced_dissociation => Dissociation::Cid,
            x if x == MS_beam_type_collision_induced_dissociation => Dissociation::Hcd,
            x if x == MS_electron_transfer_dissociation => Dissociation::Etd,
            x if x == MS_supplemental_collision_induced_dissociation => {
                Dissociation::SupplementalCid
            }
            x if x == MS_supplemental_beam_type_collision_induced_dissociation => {
                Dissociation::SupplementalHcd
            }
            other => {
                let name = cv_term_info(other).name.to_string();
                match name.as_str() {
                    "electron capture dissociation" => Dissociation::Ecd,
                    "electron activated dissociation" => Dissociation::Ead,
                    "ultraviolet photodissociation" => Dissociation::Uvpd,
                    "infrared multiphoton dissociation" => Dissociation::Irmpd,
                    _ => Dissociation::Other(name),
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_msdata::model;

    #[test]
    fn a_base_peak_far_from_window_and_peaks_is_not_passed_on() {
        let windows = [
            ScanWindow::new(100.0, 200.0, model::MS_m_z),
            ScanWindow::new(500.0, 600.0, model::MS_m_z),
        ];
        let (mz, intensity) = ([150.0, 550.0, 560.0], [1.0, 7.0, 7.0]);
        let at = |stated, w: &[ScanWindow]| base_peak_mz(stated, w, &mz, &intensity);
        assert_eq!(at(7e-8, &windows), Some(550.0));
        assert_eq!(base_peak_mz(7e-8, &windows, &[], &[]), None);
        // a scan that recorded nothing has no base peak, whether its peaks are read or not
        assert_eq!(base_peak_mz(0.0, &windows, &mz, &[0.0; 3]), None);
        let impossible = [ScanWindow::new(1044.2, 0.0, model::MS_m_z)];
        assert_eq!(base_peak_mz(0.0, &impossible, &[], &[]), None);
        // in any window, near one, beside a peak, or without a window to compare with
        for (stated, w) in [
            (510.0, &windows[..]),
            (200.5, &windows),
            (550.2, &windows[..1]),
            (7e-8, &[]),
        ] {
            assert_eq!(at(stated, w), Some(stated));
        }
    }

    /// The library's selected m/z of an MS2 spectrum scanned over m/z 100 to 900.
    fn selected(id: &str, window: Option<(f64, f64)>, ion: model::SelectedIon) -> Option<f64> {
        let mut s = model::Spectrum::default();
        s.identity.id = id.into();
        let mut scan = model::Scan::default();
        scan.scan_windows
            .push(model::ScanWindow::new(100.0, 900.0, model::MS_m_z));
        s.scan_list.scans.push(scan);
        let mut p = model::Precursor::default();
        if let Some((target, offset)) = window {
            let w = &mut p.isolation_window;
            w.set(MS_isolation_window_target_m_z, target, model::MS_m_z);
            w.set(MS_isolation_window_lower_offset, offset, model::MS_m_z);
            w.set(MS_isolation_window_upper_offset, offset, model::MS_m_z);
        }
        p.selected_ions.push(ion);
        s.precursors.push(p);
        convert(&s).precursors[0].selected_mz
    }

    #[test]
    fn only_an_ms1_spectrum_loses_its_precursors() {
        let precursors = |kind: Option<CVID>, level: Option<i32>| {
            let mut s = model::Spectrum::default();
            if let Some(kind) = kind {
                s.params.set_cv(kind);
            }
            if let Some(level) = level {
                s.params.set_value(MS_ms_level, level);
            }
            let mut p = model::Precursor::default();
            let w = &mut p.isolation_window;
            w.set(MS_isolation_window_target_m_z, 100.0, model::MS_m_z);
            s.precursors.push(p);
            convert(&s).precursors.len()
        };
        assert_eq!(precursors(Some(MS_MS1_spectrum), Some(1)), 0);
        assert_eq!(precursors(Some(MS_MSn_spectrum), Some(2)), 1);
        assert_eq!(precursors(Some(MS_SIM_spectrum), Some(1)), 1);
        assert_eq!(precursors(None, None), 1);
    }

    /// As msconvert writes Shimadzu's precursor ion scans: "MSn spectrum" and the product as selected
    /// ion and isolation target.
    #[test]
    fn scans_of_precursors_have_no_selected_ion() {
        let mut s = model::Spectrum::default();
        s.params.set_value(MS_ms_level, 2);
        s.params.set_cv(MS_MSn_spectrum);
        let mut p = model::Precursor::default();
        let w = &mut p.isolation_window;
        w.set(MS_isolation_window_target_m_z, 184.0, model::MS_m_z);
        p.selected_ions.push(model::SelectedIon::new(184.0));
        s.precursors.push(p);
        let mz = |s: &model::Spectrum, spectrum_type| {
            let known = Known {
                spectrum_type,
                ..Known::default()
            };
            let p = convert_known(s, known).precursors.remove(0);
            assert_eq!(p.selected_mz, p.isolation_target_mz);
            p.mz()
        };
        assert_eq!(mz(&s, None), Some(184.0));
        assert_eq!(mz(&s, Some(SpectrumType::Msn)), Some(184.0));
        for (kind, term) in [
            (SpectrumType::PrecursorIon, MS_precursor_ion_spectrum),
            (
                SpectrumType::ConstantNeutralLoss,
                MS_constant_neutral_loss_spectrum,
            ),
            (
                SpectrumType::ConstantNeutralGain,
                MS_constant_neutral_gain_spectrum,
            ),
        ] {
            assert_eq!(mz(&s, Some(kind)), None);
            // or by the file's own term
            let mut named = s.clone();
            named.params.set_cv(term);
            assert_eq!(mz(&named, None), None);
        }
    }

    /// As msconvert writes Shimadzu's SIM scans: "MS1 spectrum", the first ion as precursor and the
    /// window from it to 0.
    #[test]
    fn an_impossible_scan_window_is_none() {
        let mut s = model::Spectrum::default();
        s.params.set_value(MS_ms_level, 1);
        s.params.set_cv(MS_MS1_spectrum);
        s.params.set(MS_base_peak_m_z, 1058.2, model::MS_m_z);
        s.precursors.push(model::Precursor::default());
        let mut scan = model::Scan::default();
        scan.scan_windows
            .push(ScanWindow::new(1044.2, 0.0, model::MS_m_z));
        s.scan_list.scans.push(scan);
        let known = Known {
            spectrum_type: Some(SpectrumType::Sim),
            mass_analyzer: Some(MassAnalyzer::Quadrupole),
        };
        let sim = convert_known(&s, known);
        assert_eq!(sim.spectrum_type, Some(SpectrumType::Sim));
        assert_eq!(sim.mass_analyzer, Some(MassAnalyzer::Quadrupole));
        assert_eq!(sim.scan_window, None);
        assert_eq!(sim.base_peak_mz, Some(1058.2));
        assert_eq!(sim.precursors, []);
    }

    #[test]
    fn mobility_range_needs_both_limits_as_one_over_k0() {
        let range = |limits: &[(&str, &str, CVID)]| {
            let mut s = model::Spectrum::default();
            for &(name, value, unit) in limits {
                let p = model::UserParam::new(name, value, "xsd:double", unit);
                s.params.user_params.push(p);
            }
            convert(&s).ion_mobility_range
        };
        let lower = ("ion mobility lower limit", "0.85", MS_Vs_cm_2);
        let upper = ("ion mobility upper limit", "0.91", MS_Vs_cm_2);
        assert_eq!(range(&[upper, lower]), Some((0.85, 0.91)));
        assert_eq!(range(&[lower]), None);
        assert_eq!(range(&[lower, (upper.0, "", MS_Vs_cm_2)]), None);
        assert_eq!(range(&[lower, (upper.0, "0.91", model::MS_m_z)]), None);
    }

    #[test]
    fn spectrum_type_is_the_most_special_term() {
        let of = |terms: &[CVID]| {
            let mut s = model::Spectrum::default();
            for &term in terms {
                s.params.set_cv(term);
            }
            convert(&s).spectrum_type
        };
        assert_eq!(of(&[MS_MS1_spectrum]), Some(SpectrumType::Ms1));
        assert_eq!(
            of(&[MS_MS1_spectrum, MS_SIM_spectrum]),
            Some(SpectrumType::Sim)
        );
        assert_eq!(
            of(&[model::MS_enhanced_multiply_charged_spectrum]),
            Some(SpectrumType::Other(
                "enhanced multiply charged spectrum".into()
            ))
        );
        assert_eq!(of(&[MS_mass_spectrum]), None);
        assert_eq!(of(&[MS_centroid_spectrum]), None);
    }

    #[test]
    fn only_placeholders_are_dropped() {
        let ion = model::SelectedIon::new;
        let id = "function=2 process=0 scan=1";
        assert_eq!(selected(id, Some((500.0, 400.0)), ion(500.0)), None);
        // an isolated ion in the middle of the scan window, with and without an isolation window
        assert_eq!(selected(id, Some((500.0, 1.5)), ion(500.0)), Some(500.0));
        assert_eq!(selected(id, None, ion(500.0)), Some(500.0));
        // a wide isolation window inside the scan window
        assert_eq!(selected(id, Some((500.0, 399.0)), ion(500.0)), Some(500.0));
        // an ion of its own in a window over everything
        assert_eq!(
            selected(id, Some((500.0, 400.0)), ion(445.12)),
            Some(445.12)
        );
        let charged = model::SelectedIon::with_charge(500.0, 2);
        assert_eq!(selected(id, Some((500.0, 400.0)), charged), Some(500.0));
        assert_eq!(
            selected("frame=2 scan=7 frameType=2", None, ion(500.0)),
            None
        );
        assert_eq!(selected("frame=2 scan=7", None, ion(500.0)), Some(500.0));
    }
}
