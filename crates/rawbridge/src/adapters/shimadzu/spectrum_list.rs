// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/SpectrumList_Shimadzu.cpp and
// SpectrumList_Shimadzu.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The vendor API calls of the original are mapped to `crate::adapters::shimadzu::lcd` (clean-room decoder).

//! Lazy spectrum list over a Shimadzu .lcd file.

use crate::adapters::shimadzu::RawFile;
use crate::adapters::shimadzu::lcd::Polarity;
use rawbridge_filters::IntegerSet;
use rawbridge_filters::spectrum::peak_picking::{StoredCentroidCoverage, StoredCentroids};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `SpectrumList_Shimadzu::IndexEntry`.
#[derive(Clone, Debug)]
struct IndexEntry {
    identity: SpectrumIdentity,
    scan_number: usize,
}

/// pwiz `SpectrumList_Shimadzu`.
pub struct SpectrumListShimadzu {
    base: SpectrumListBase,
    rawfile: Arc<RawFile>,
    default_instrument_configuration: Option<InstrumentConfigurationPtr>,
    index: Vec<IndexEntry>,
    id_to_index: HashMap<String, usize>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

impl SpectrumListShimadzu {
    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        self.rawfile.info()
    }

    /// See [`super::analyzers_and_detectors`].
    pub(crate) fn analyzers_and_detectors(&self) -> impl Iterator<Item = CVID> + use<> {
        super::analyzers_and_detectors(&self.rawfile)
            .iter()
            .copied()
    }

    /// pwiz constructor plus `createIndex`.
    pub(crate) fn new(rawfile: Arc<RawFile>, _config: &ReaderConfig) -> Self {
        let mut list = SpectrumListShimadzu {
            base: SpectrumListBase::default(),
            rawfile,
            default_instrument_configuration: None,
            index: Vec::new(),
            id_to_index: HashMap::new(),
        };
        list.create_index();
        list
    }

    /// What the file says of a spectrum where msconvert writes something else: "MSn spectrum" or
    /// "MS1 spectrum" for every kind of scan, and a time-of-flight analyzer for every instrument.
    pub(crate) fn known(&self, index: usize) -> crate::msc::Known {
        use crate::{MassAnalyzer, SpectrumType};
        use rawbridge_shimadzu::ScanMode;
        let scan = self.index.get(index).map_or(0, |e| e.scan_number);
        let spectrum_type = match &*self.rawfile {
            RawFile::Quad(_) => Some(SpectrumType::Ms1),
            RawFile::Scans(f) => f.scan_mode(scan).and_then(|mode| match mode {
                ScanMode::Full => Some(SpectrumType::Ms1),
                ScanMode::Sim => Some(SpectrumType::Sim),
                ScanMode::ProductIon => Some(SpectrumType::Msn),
                ScanMode::PrecursorIon => Some(SpectrumType::PrecursorIon),
                ScanMode::NeutralLoss => Some(SpectrumType::ConstantNeutralLoss),
                _ => None,
            }),
            _ => return crate::msc::Known::default(),
        };
        crate::msc::Known {
            spectrum_type,
            mass_analyzer: Some(MassAnalyzer::Quadrupole),
        }
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    /// pwiz reads `msd_.run.defaultInstrumentConfigurationPtr` at spectrum time; it is fixed
    /// before any spectrum is read.
    pub(crate) fn set_default_instrument_configuration(
        &mut self,
        ic: Option<InstrumentConfigurationPtr>,
    ) {
        self.default_instrument_configuration = ic;
    }

    /// Whether the centroids of a scan (1-based) are in the file.
    fn has_stored_centroids(&self, scan: usize) -> bool {
        match &*self.rawfile {
            RawFile::Scans(f) => !f.is_profile(scan),
            _ => true,
        }
    }

    /// pwiz `createIndex`.
    fn create_index(&mut self) {
        for i in 1..=self.rawfile.len() {
            let index = self.index.len();
            let id = format!("scan={i}");
            self.id_to_index.insert(id.clone(), index);
            self.index.push(IndexEntry {
                identity: SpectrumIdentity {
                    index,
                    id,
                    ..Default::default()
                },
                scan_number: i,
            });
        }
    }

    /// pwiz `spectrum(index, detailLevel, msLevelsToCentroid)`: the vendor-centroiding entry
    /// point `SpectrumList_PeakPicker` uses for `peakPicking vendor`. Spectra at MS levels
    /// accepted by `ms_levels_to_centroid` get the stored centroid list and keep a
    /// "profile spectrum" term next to "centroid spectrum", which tells the peak picker the
    /// vendor did the centroiding.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        if index >= self.index.len() {
            return Err(runtime(format!(
                "[SpectrumList_Shimadzu::spectrum()] Bad index: {index}"
            )));
        }
        let ie = &self.index[index];
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = ie.identity.id.clone();

        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_instrument_configuration.clone(),
            ..Default::default()
        };

        let ms_level = self.rawfile.ms_level(ie.scan_number);
        result.set_value(MS_ms_level, ms_level);

        // decide whether to use Points or Peaks to populate data arrays
        let do_centroid =
            ms_levels_to_centroid(ms_level) && self.has_stored_centroids(ie.scan_number);

        let spectrum = self
            .rawfile
            .spectrum(ie.scan_number)
            .map_err(|e| runtime(e.to_string()))?;

        let scan_time = spectrum.scan_time_ms;
        if scan_time > 0.0 || ie.scan_number == 1 {
            // Shimadzu stores time in milliseconds
            scan.set(MS_scan_start_time, scan_time / 1000.0, UO_second);
        }

        if ms_level == 1 {
            result.set_cv(MS_MS1_spectrum);
            // (SRM spectra: srmAsSpectra is refused in read_lcd)
        } else {
            result.set_cv(MS_MSn_spectrum);
        }

        match self.rawfile.polarity(ie.scan_number) {
            Polarity::Positive => result.set_cv(MS_positive_scan),
            Polarity::Negative => result.set_cv(MS_negative_scan),
        }

        if spectrum.min_x > 0.0 {
            scan.scan_windows
                .push(ScanWindow::new(spectrum.min_x, spectrum.max_x, MS_m_z));
        }
        result.scan_list.scans.push(scan);

        // msconvert writes a precursor for triple-quadrupole MS1 scans too: the start of the range
        let precursor_mz = spectrum.precursor_mz.or(spectrum.msconvert_precursor_mz);
        if ms_level > 1 || precursor_mz.is_some() {
            // pwiz writes the SDK's precursor m/z as both the isolation window target and the
            // selected ion, with beam-type CID; the decoder takes it from `QTFL RawData/DDA`.
            let precursor_mz = precursor_mz.ok_or_else(|| {
                runtime(format!(
                    "[SpectrumList_Shimadzu::spectrum()] MS{ms_level} scan {} has no precursor",
                    ie.scan_number
                ))
            })?;
            let mut precursor = Precursor::default();
            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, precursor_mz, MS_m_z);
            let mut ion = SelectedIon::default();
            ion.set(MS_selected_ion_m_z, precursor_mz, MS_m_z);
            if let Some(charge) = spectrum.precursor_charge {
                ion.set(MS_charge_state, charge, CVID_Unknown);
            }
            precursor.selected_ions.push(ion);
            precursor
                .activation
                .set_cv(MS_beam_type_collision_induced_dissociation);
            result.precursors.push(precursor);
        }

        let has_profile = !spectrum.profile.0.is_empty();
        let must_centroid = !do_centroid && !has_profile;

        if !do_centroid && !must_centroid {
            result.set_cv(MS_profile_spectrum);
        } else {
            result.set_cv(MS_centroid_spectrum);
        }

        // 0 when only centroids are stored (must_centroid), until the peaks are read. msconvert's
        // `defaultArrayLength` filter drops such spectra for it, so it stays as pwiz has it
        result.default_array_length = if do_centroid {
            spectrum.centroid.0.len()
        } else {
            spectrum.profile.0.len()
        };

        if detail_level < DetailLevel::FullMetadata {
            return Ok(Arc::new(result));
        }

        // Revert to previous behavior for getting binary data or not.
        let get_binary_data = detail_level == DetailLevel::FullData;

        result.set(
            MS_base_peak_intensity,
            spectrum.base_peak_y,
            MS_number_of_detector_counts,
        );
        result.set(MS_base_peak_m_z, spectrum.base_peak_x, MS_m_z);
        result.set(
            MS_total_ion_current,
            spectrum.sum_y,
            MS_number_of_detector_counts,
        );

        if get_binary_data {
            let (mut mz, mut intensity) = if do_centroid || must_centroid {
                spectrum.centroid
            } else {
                spectrum.profile
            };
            result.swap_mz_intensity_arrays(
                &mut mz,
                &mut intensity,
                MS_number_of_detector_counts,
                MS_m_z,
            )?;
            if do_centroid && !must_centroid {
                // let SpectrumList_PeakPicker know this was a profile spectrum
                result.set_cv(MS_profile_spectrum);
            }
        }

        Ok(Arc::new(result))
    }
}

impl StoredCentroids for SpectrumListShimadzu {
    fn processing_method_name(&self) -> &'static str {
        "Shimadzu peak picking"
    }

    /// The decoder reads the stored centroid list of every scan, profile or not, and fails
    /// without one. Only triple-quadrupole scans have none: the SDK picks peaks when it reads them.
    fn coverage(&self, ms_levels: &IntegerSet) -> StoredCentroidCoverage {
        StoredCentroidCoverage::of(
            (1..=self.index.len())
                .filter(|&scan| {
                    !self.has_stored_centroids(scan)
                        && ms_levels.contains(self.rawfile.ms_level(scan))
                })
                .map(|_| false),
        )
    }

    fn spectrum_with_stored_centroids(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels: &IntegerSet,
    ) -> Result<SpectrumPtr> {
        self.spectrum_centroided(index, detail_level, &|level| ms_levels.contains(level))
    }
}

impl SpectrumList for SpectrumListShimadzu {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            runtime(format!(
                "[SpectrumList_Shimadzu::spectrumIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        match self.id_to_index.get(id) {
            Some(&i) => i,
            None => self.base.check_native_id_find_result(self, self.size(), id),
        }
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.spectrum_centroided(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
            &|_| false,
        )
    }

    /// 1 where pwiz writes 0: the full scans of a single quadrupole.
    fn known_ms_level(&self, index: usize) -> Option<i32> {
        let entry = self.index.get(index)?;
        Some(self.rawfile.ms_level(entry.scan_number).max(1))
    }

    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.spectrum_centroided(index, detail_level, &|_| false)
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}
