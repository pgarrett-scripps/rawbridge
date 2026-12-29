// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/SpectrumList_Thermo.cpp and
// SpectrumList_Thermo.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The RawFileReader calls of the original are mapped to `crate::adapters::thermo::raw` (rawbridge-thermo based).

//! Lazy spectrum list over a Thermo RAW file.

use crate::adapters::identities::LazyIdentities;
use crate::adapters::thermo::detail::{
    ScanType, set_activation_type, translate_analyzer, translate_polarity,
};
use crate::adapters::thermo::raw::{RawFile, ScanInfo};
use rawbridge_filters::IntegerSet;
use rawbridge_filters::spectrum::peak_picking::{StoredCentroidCoverage, StoredCentroids};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::lexical_cast_string;
use rawbridge_msdata::model::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

/// pwiz `SpectrumList_Thermo::IndexEntry`, without the ID ([`SpectrumListThermo::native_id`]).
#[derive(Clone, Debug)]
struct IndexEntry {
    scan: u32,
    scan_type: ScanType,
    ms_order: i32,
    isolation_mz: f64,
    /// PDA spectra: the detector's position in [`RawFile::pda_controllers`].
    pda: Option<u32>,
    /// Cached [`SpectrumListThermo::stores_centroids`].
    stores_centroids: OnceLock<Option<bool>>,
}

/// pwiz `MAX_SRM_SCAN_RANGE`: an SRM Q3 range wider than this gives no chromatogram.
pub(crate) const MAX_SRM_SCAN_RANGE: f64 = 1.0;

/// m/z and intensity arrays of a cached precursor spectrum.
type PeakArrays = Arc<(Vec<f64>, Vec<f64>)>;

/// pwiz `MemoryMRUCache` of precursor spectra (index -> m/z and intensity arrays), capacity 10.
#[derive(Default)]
struct PrecursorCache {
    entries: VecDeque<(usize, PeakArrays)>,
}

impl PrecursorCache {
    const CAPACITY: usize = 10;

    fn find(&mut self, index: usize) -> Option<PeakArrays> {
        let pos = self.entries.iter().position(|(i, _)| *i == index)?;
        let e = self.entries.remove(pos)?;
        let data = e.1.clone();
        self.entries.push_front(e);
        Some(data)
    }

    fn insert(&mut self, index: usize, data: PeakArrays) {
        if let Some(pos) = self.entries.iter().position(|(i, _)| *i == index) {
            self.entries.remove(pos);
        }
        self.entries.push_front((index, data));
        self.entries.truncate(Self::CAPACITY);
    }
}

/// Number of pwiz `ScanType` values (counted per type).
const SCAN_TYPE_COUNT: usize = 8;

fn scan_type_slot(t: ScanType) -> usize {
    match t {
        ScanType::Unknown => 0,
        ScanType::Full => 1,
        ScanType::Zoom => 2,
        ScanType::Sim => 3,
        ScanType::Srm => 4,
        ScanType::Crm => 5,
        ScanType::Q1 => 6,
        ScanType::Q3 => 7,
    }
}

/// pwiz `SpectrumList_Thermo`.
pub struct SpectrumListThermo {
    base: SpectrumListBase,
    raw: Arc<RawFile>,
    config: ReaderConfig,
    instrument_configurations: Vec<InstrumentConfigurationPtr>,
    index: Vec<IndexEntry>,
    identities: LazyIdentities,
    spectra_by_scan_type: [usize; SCAN_TYPE_COUNT],
    spectra_by_ms_order: [usize; 12],
    max_ms_level: i32,
    /// Number of PDA spectra (pwiz `spectraByController[Controller_PDA]`).
    pda_spectra: usize,
    precursor_cache: Mutex<PrecursorCache>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

fn io_to_model(e: rawbridge_msdata::io::Error) -> Error {
    runtime(e.to_string())
}

impl SpectrumListThermo {
    /// pwiz constructor (`createIndex`). `instrument_configurations` are the MSData's
    /// configurations (pwiz reads them through `msd_` at spectrum time; they are fixed before
    /// any spectrum is read).
    pub(crate) fn new(
        raw: Arc<RawFile>,
        config: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut list = SpectrumListThermo {
            base: SpectrumListBase::default(),
            raw,
            config: config.clone(),
            instrument_configurations: Vec::new(),
            index: Vec::new(),
            identities: LazyIdentities::new(0),
            spectra_by_scan_type: [0; SCAN_TYPE_COUNT],
            spectra_by_ms_order: [0; 12],
            max_ms_level: 0,
            pda_spectra: 0,
            precursor_cache: Mutex::new(PrecursorCache::default()),
        };
        list.create_index()?;
        list.identities = LazyIdentities::new(list.index.len());
        Ok(list)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    pub(crate) fn set_instrument_configurations(&mut self, ics: Vec<InstrumentConfigurationPtr>) {
        self.instrument_configurations = ics;
    }

    /// pwiz `numSpectraOfScanType`.
    pub fn num_spectra_of_scan_type(&self, t: ScanType) -> usize {
        self.spectra_by_scan_type[scan_type_slot(t)]
    }

    /// pwiz `numSpectraOfMSOrder` (MS orders 1 to 8).
    pub fn num_spectra_of_ms_order(&self, ms_order: i32) -> usize {
        usize::try_from(ms_order + 3)
            .ok()
            .and_then(|i| self.spectra_by_ms_order.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// pwiz `createIndex`: the MS controller's scans, then the PDA controllers' (below).
    fn create_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        let raw = self.raw.clone();
        for scan in raw.first_scan()..=raw.last_scan() {
            // Validates every scan up front so unsupported acquisition modes fail before any
            // output is written.
            let info = raw.scan_info(scan)?;
            info.filter()?;
            info.source_offset_voltage()?;
            let ms_order = info.ms_order;
            if self.config.prefer_only_ms_level > 0 && self.config.prefer_only_ms_level != ms_order
            {
                continue;
            }
            let scan_type = info.scan_type;
            if matches!(scan_type, ScanType::Crm | ScanType::Q1 | ScanType::Q3) {
                return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                    "[SpectrumList_Thermo::createIndex] scan {scan}: {scan_type:?} scans are not supported"
                )));
            }
            // SIM scans become SIM chromatograms, or SIM spectra with simAsSpectra (both
            // verified on LTQ Velos multi-range SIM scans).
            self.spectra_by_ms_order[(ms_order + 3) as usize] += 1;
            self.spectra_by_scan_type[scan_type_slot(scan_type)] += 1;
            self.max_ms_level = self.max_ms_level.max(ms_order + 3);

            if scan_type == ScanType::Sim && !self.config.sim_as_spectra {
                continue;
            }
            // SRM scans become SRM chromatograms, unless srmAsSpectra or a scan range is too
            // wide for a chromatogram (pwiz MAX_SRM_SCAN_RANGE)
            if scan_type == ScanType::Srm && info.scan_ranges().is_empty() {
                // no oracle shows what pwiz does with an SRM scan without Q3 ranges
                return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                    "[SpectrumList_Thermo] scan {scan}: SRM scan without Q3 ranges"
                )));
            }
            if scan_type == ScanType::Srm
                && !self.config.srm_as_spectra
                && info
                    .scan_ranges()
                    .iter()
                    .all(|(lo, hi)| hi - lo <= MAX_SRM_SCAN_RANGE)
            {
                continue;
            }

            let isolation_mz = if ms_order > 1 {
                info.precursors
                    .get(ms_order as usize - 2)
                    .or(info.precursors.last())
                    .map(|p| self.raw.isolation_center_mz(scan, p.isolation_mz))
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            self.index.push(IndexEntry {
                scan,
                scan_type,
                ms_order,
                isolation_mz,
                pda: None,
                stores_centroids: OnceLock::new(),
            });
        }
        self.create_pda_index();
        Ok(())
    }

    /// pwiz `createIndex` for the PDA controllers: one spectrum per scan, after the MS
    /// spectra, with the id "controllerType=4 controllerNumber=<n> scan=<scan>".
    fn create_pda_index(&mut self) {
        if self.config.prefer_only_ms_level > 0 {
            return;
        }
        let raw = self.raw.clone();
        for (k, pda) in raw.pda_controllers().iter().enumerate() {
            for scan in 1..=pda.scans.len() as u32 {
                self.index.push(IndexEntry {
                    scan,
                    scan_type: ScanType::Unknown,
                    ms_order: 0,
                    isolation_mz: 0.0,
                    pda: Some(k as u32),
                    stores_centroids: OnceLock::new(),
                });
                self.pda_spectra += 1;
            }
        }
    }

    /// Native ID of spectrum `index`, which must be less than `size`.
    fn native_id(&self, index: usize) -> String {
        let ie = &self.index[index];
        let (type_, number) = match ie.pda {
            Some(k) => (4, self.raw.pda_controllers()[k as usize].number),
            None => (0, 1),
        };
        let scan = ie.scan;
        format!("controllerType={type_} controllerNumber={number} scan={scan}")
    }

    /// The spectrum with this native ID. The MS spectra are in scan order, and so are those of each
    /// PDA detector after them.
    fn index_of(&self, id: &str) -> Option<usize> {
        let scan: u32 = id.rsplit_once("scan=")?.1.parse().ok()?;
        let ms = self.index.len() - self.pda_spectra;
        let find = |range: std::ops::Range<usize>| {
            let at = self.index[range.clone()].binary_search_by_key(&scan, |ie| ie.scan);
            Some(range.start + at.ok()?).filter(|&i| self.native_id(i) == id)
        };
        find(0..ms).or_else(|| {
            let mut start = ms;
            self.index[ms..]
                .chunk_by(|a, b| a.pda == b.pda)
                .find_map(|spectra| {
                    let range = start..start + spectra.len();
                    start = range.end;
                    find(range)
                })
        })
    }

    /// pwiz `numSpectraOfController(Controller_PDA)`.
    pub fn num_pda_spectra(&self) -> usize {
        self.pda_spectra
    }

    /// A PDA spectrum (pwiz `spectrum()` for non-MS controllers).
    fn build_pda_spectrum(
        &self,
        index: usize,
        controller: usize,
        info: &rawbridge_thermo::controller_data::PdaScanInfo,
        detail_level: DetailLevel,
    ) -> Result<Spectrum> {
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = self.native_id(index);
        result.set_cv(MS_EMR_spectrum);
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan::default();
        scan.set(MS_scan_start_time, info.time, UO_minute);
        if detail_level == DetailLevel::InstantMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }
        scan.instrument_configuration_ptr = self.instrument_configurations.last().cloned();
        // no base peak: RawFileReader reports none for PDA scans (MSV000096510)
        result.set_value(MS_total_ion_current, info.total_absorbance);
        // RawFileReader's low and high mass of a PDA scan are 0 (MSV000096510), not the
        // wavelength range in the scan index
        scan.scan_windows
            .push(ScanWindow::new(0.0, 0.0, UO_nanometer));
        let raw = &*self.raw;
        let mut spectrum = raw
            .with_source(|src| {
                raw.raw.pda_spectrum(src, controller, info).map_err(|e| {
                    rawbridge_msdata::io::Error::Unsupported(format!(
                        "[SpectrumList_Thermo] PDA scan {}: {e}",
                        self.index[index].scan
                    ))
                })
            })
            .map_err(io_to_model)?;
        result.default_array_length = spectrum.wavelengths.len();
        if let (Some(&lo), Some(&hi)) = (spectrum.wavelengths.first(), spectrum.wavelengths.last())
        {
            result.set(MS_lowest_observed_wavelength, lo, UO_nanometer);
            result.set(MS_highest_observed_wavelength, hi, UO_nanometer);
        }
        if detail_level == DetailLevel::FullData {
            result.swap_mz_intensity_arrays(
                &mut spectrum.wavelengths,
                &mut spectrum.intensities,
                MS_number_of_detector_counts,
                UO_nanometer,
            )?;
        }
        result.scan_list.scans.push(scan);
        Ok(result)
    }

    /// pwiz `findInstrumentConfiguration`.
    fn find_instrument_configuration(
        &self,
        mass_analyzer_type: CVID,
    ) -> Result<Option<InstrumentConfigurationPtr>> {
        if self.instrument_configurations.is_empty() {
            return Ok(None);
        }
        for ic in &self.instrument_configurations {
            let analyzers: Vec<&Component> = ic
                .component_list
                .iter()
                .filter(|c| c.type_ == ComponentType::Analyzer)
                .collect();
            if let Some(last) = analyzers.last()
                && last.has_cv_param(mass_analyzer_type)
            {
                return Ok(Some(ic.clone()));
            }
        }
        let msg = format!(
            "no matching instrument configuration for analyzer type {}",
            cv_term_info(mass_analyzer_type).short_name()
        );
        if self.config.unknown_instrument_is_error {
            return Err(runtime(msg));
        }
        self.base.warn_once(&msg);
        Ok(None)
    }

    /// pwiz `spectrum(index, detailLevel, msLevelsToCentroid)`: the vendor-centroiding entry
    /// point `SpectrumList_PeakPicker` uses for `peakPicking vendor`. Profile spectra at MS
    /// levels accepted by `ms_levels_to_centroid` get the stored centroid list and keep a
    /// "profile spectrum" term next to "centroid spectrum", which tells the peak picker the
    /// vendor did the centroiding.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        self.spectrum_selected(index, detail_level, &|ie| {
            ms_levels_to_centroid(ie.ms_order)
        })
    }

    /// Whether the file stores a centroid list for profile spectrum `ie`; `None` if it is not a
    /// profile scan. A scan that cannot be read counts as stored, so that reading the spectrum
    /// reports the error.
    fn stores_centroids(&self, ie: &IndexEntry) -> Option<bool> {
        if ie.pda.is_some() {
            return Some(false);
        }
        *ie.stores_centroids
            .get_or_init(|| self.raw.stores_centroids(ie.scan).unwrap_or(Some(true)))
    }

    /// [`Self::spectrum_centroided`] with the scans to centroid chosen one by one: a scan's
    /// precursor scan may store centroids when the scan itself does not.
    fn spectrum_selected(
        &self,
        index: usize,
        detail_level: DetailLevel,
        centroid: &dyn Fn(&IndexEntry) -> bool,
    ) -> Result<SpectrumPtr> {
        if index >= self.index.len() {
            return Err(runtime(format!(
                "[SpectrumList_Thermo::spectrum()] Bad index: {index}"
            )));
        }
        let id = &self.native_id(index);
        self.build_spectrum(index, detail_level, centroid)
            .map(Arc::new)
            .map_err(|e| {
                runtime(format!(
                    "[SpectrumList_Thermo::spectrum()] Error retrieving spectrum \"{id}\": {e}"
                ))
            })
    }

    fn build_spectrum(
        &self,
        index: usize,
        detail_level: DetailLevel,
        centroid: &dyn Fn(&IndexEntry) -> bool,
    ) -> Result<Spectrum> {
        let ie = &self.index[index];
        if let Some(k) = ie.pda {
            let pda = &self.raw.pda_controllers()[k as usize];
            let info = &pda.scans[ie.scan as usize - 1];
            return self.build_pda_spectrum(index, pda.controller, info, detail_level);
        }
        let raw = &*self.raw;
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = self.native_id(index);

        let scan_type = ie.scan_type;
        let ms_level = ie.ms_order;
        match scan_type {
            ScanType::Sim => result.set_cv(MS_SIM_spectrum),
            ScanType::Srm => result.set_cv(MS_SRM_spectrum),
            _ => {
                if ie.ms_order == 1 {
                    result.set_cv(MS_MS1_spectrum)
                } else {
                    result.set_cv(MS_MSn_spectrum)
                }
            }
        }
        result.set_value(MS_ms_level, ms_level);

        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan::default();
        scan.set(
            MS_scan_start_time,
            raw.rt(ie.scan).map_err(io_to_model)?,
            UO_minute,
        );

        // Parsing scanInfo is not instant.
        if detail_level == DetailLevel::InstantMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }

        // Revert to previous behavior for getting binary data or not.
        let get_binary_data = detail_level == DetailLevel::FullData;

        let scan_info = raw.scan_info(ie.scan).map_err(io_to_model)?;

        // MS scan metadata beyond this point
        if scan_info.ionization_type() == crate::adapters::thermo::detail::IonizationType::MALDI {
            result.identity.spot_id = format!(
                "{},{},{}x{}",
                scan_info
                    .trailer_string("Sample Position:")
                    .map_err(io_to_model)?,
                scan_info
                    .trailer_string("Fine Position:")
                    .map_err(io_to_model)?,
                scan_info
                    .trailer_string("Absolute X Position:")
                    .map_err(io_to_model)?,
                scan_info
                    .trailer_string("Absolute Y Position:")
                    .map_err(io_to_model)?
            );
        }

        let mut resolving_power = scan_info.trailer_long("Orbitrap Resolution:");
        if resolving_power <= 0 {
            resolving_power = scan_info.trailer_long("FT Resolution:");
        }
        if resolving_power > 0 {
            scan.set_value(MS_mass_resolving_power, resolving_power);
        }

        let analyzer_type = scan_info.mass_analyzer_type();
        scan.instrument_configuration_ptr =
            self.find_instrument_configuration(translate_analyzer(analyzer_type))?;

        let filter_string = scan_info.filter().map_err(io_to_model)?;
        scan.set_value(MS_filter_string, filter_string.as_str());

        let scan_description = scan_info
            .trailer_string("Scan Description:")
            .map_err(io_to_model)?;
        let scan_description = scan_description.trim();
        if !scan_description.is_empty() {
            result.user_params.push(UserParam::new(
                "scan description",
                scan_description,
                "xsd:string",
                CVID_Unknown,
            ));
        }

        let mut scan_segment = 1i32;
        let mut scan_event = 1i32;
        let scan_segment_str = scan_info
            .trailer_string("Scan Segment:")
            .map_err(io_to_model)?;
        if !scan_segment_str.is_empty() {
            scan_segment = i32::lexical_cast(&scan_segment_str)?;
        }
        let scan_event_str = scan_info
            .trailer_string("Scan Event:")
            .map_err(io_to_model)?;
        if !scan_event_str.is_empty() {
            scan.set_value(MS_preset_scan_configuration, scan_event_str.as_str());
            scan_event = i32::lexical_cast(&scan_event_str)?;
        }

        if scan_type == ScanType::Zoom || scan_info.enhanced() {
            result.set_cv(MS_enhanced_resolution_scan);
        }

        let polarity = translate_polarity(scan_info.polarity_type());
        if polarity != CVID_Unknown {
            result.set_cv(polarity);
        }

        let mut do_centroid = centroid(ie);
        if scan_info.is_profile_scan() && !do_centroid {
            result.set_cv(MS_profile_spectrum);
        } else {
            result.set_cv(MS_centroid_spectrum);
            do_centroid = scan_info.is_profile_scan();
        }

        result.set(MS_base_peak_m_z, scan_info.base_peak_mass(), MS_m_z);
        result.set(
            MS_base_peak_intensity,
            scan_info.base_peak_intensity(),
            MS_number_of_detector_counts,
        );
        result.set_value(MS_total_ion_current, scan_info.total_ion_current());

        if scan_info.faims_on()
            && let Some(cv) = scan_info.compensation_voltage()
        {
            result.set_value(MS_FAIMS_compensation_voltage, cv);
        }

        let source_offset_voltage = scan_info.source_offset_voltage().map_err(io_to_model)?;
        if source_offset_voltage > 0.0 {
            scan.set(MS_offset_voltage, source_offset_voltage, UO_volt);
        }

        let ranges = scan_info.scan_ranges();
        if matches!(scan_type, ScanType::Sim | ScanType::Srm) && ranges.len() > 1 {
            for (lo, hi) in &ranges {
                scan.scan_windows.push(ScanWindow::new(*lo, *hi, MS_m_z));
            }
        } else {
            scan.scan_windows.push(ScanWindow::new(
                scan_info.low_mass(),
                scan_info.high_mass(),
                MS_m_z,
            ));
        }

        if ms_level > 1 {
            let mz_monoisotopic = scan_info.trailer_double_or_zero("Monoisotopic M/Z:");
            scan.user_params.push(UserParam::new(
                "[Thermo Trailer Extra]Monoisotopic M/Z:",
                lexical_cast_string(&mz_monoisotopic),
                "xsd:float",
                CVID_Unknown,
            ));
        }

        let injection_time = scan_info.trailer_double_or_zero("Ion Injection Time (ms):");
        scan.set(MS_ion_injection_time, injection_time, UO_millisecond);

        let precursor_count = scan_info.precursors.len();
        // validate that dependent scans have as many precursors as their ms level minus one
        if scan_info.is_dependent()
            && !scan_info.has_multiple_precursors()
            && precursor_count as i32 != ms_level - 1
        {
            return Err(runtime("precursor count does not match ms level"));
        }

        if ms_level > 1 && scan_info.has_multiple_precursors() {
            self.multiple_precursors(index, ms_level, &scan_info, &mut result, &mut scan)?;
        } else if precursor_count > 0 {
            self.single_chain_precursors(
                index,
                ms_level,
                (scan_segment, scan_event),
                detail_level,
                &scan_info,
                centroid,
                &mut result,
            )?;
        }

        if detail_level >= DetailLevel::FullMetadata {
            let (mut mz, mut intensity) =
                raw.mass_list(ie.scan, do_centroid).map_err(io_to_model)?;
            if do_centroid {
                // let SpectrumList_PeakPicker know this was a profile spectrum
                result.set_cv(MS_profile_spectrum);
            }
            result.default_array_length = mz.len();
            if let (Some(first), Some(last)) = (mz.first(), mz.last()) {
                result.set(MS_lowest_observed_m_z, *first, MS_m_z);
                result.set(MS_highest_observed_m_z, *last, MS_m_z);
            }
            if get_binary_data || ms_level < self.max_ms_level {
                result.swap_mz_intensity_arrays(
                    &mut mz,
                    &mut intensity,
                    MS_number_of_detector_counts,
                    MS_m_z,
                )?;
            }
            if ms_level < self.max_ms_level {
                // insert into cache if there is a higher ms level
                let data = Arc::new((
                    result
                        .get_mz_array()
                        .map(|a| a.data.clone())
                        .unwrap_or_default(),
                    result
                        .get_intensity_array()
                        .map(|a| a.data.clone())
                        .unwrap_or_default(),
                ));
                self.precursor_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(index, data);
            }
        }

        result.scan_list.scans.push(scan);
        Ok(result)
    }

    /// The `hasMultiplePrecursors()` branch of pwiz `spectrum()` (SPS and MSX).
    fn multiple_precursors(
        &self,
        index: usize,
        ms_level: i32,
        scan_info: &ScanInfo,
        result: &mut Spectrum,
        scan: &mut Scan,
    ) -> Result<()> {
        let precursor_count = scan_info.precursors.len();
        // check if multiple fill data exists for this scan
        let multi_fill = scan_info
            .trailer_string("Multi Inject Info:")
            .map_err(io_to_model)?;
        let fill_times = match get_multi_fill_times(&multi_fill) {
            Ok(t) => t,
            // the one unreadable form observed (FT-HCD-MSX: "IT=15;15;15;15"); the oracle
            // writes no MultiFillTime for it
            Err(_) if is_semicolon_fill_times(&multi_fill) => Vec::new(),
            Err(e) => return Err(runtime(e)),
        };
        let add_multi_fill = !fill_times.is_empty() && fill_times.len() == precursor_count;
        let mut fill_time_itr = fill_times.iter();

        for precursor_info in scan_info.precursors.iter().rev() {
            let mut precursor = Precursor::default();
            let mut selected_ion = SelectedIon::default();

            let isolation_mz = precursor_info.isolation_mz;
            let mut isolation_width = precursor_info.isolation_width / 2.0;

            // trailer extra isolation width overrides API one for SPS (which isn't always
            // accurate for some reason) but not MSX because it has some crazy Isolation Width
            // trailer values
            if scan_info.is_sps {
                let tag = format!("MS{} Isolation Width:", ms_level - 1);
                let trailer_width = scan_info.trailer_double(&tag).ok_or_else(|| {
                    runtime(format!(
                        "[SpectrumList_Thermo] SPS scan without \"{tag}\" trailer value"
                    ))
                })?;
                isolation_width = isolation_width.max(trailer_width / 2.0);
            }

            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, isolation_mz, MS_m_z);
            precursor.isolation_window.set(
                MS_isolation_window_lower_offset,
                isolation_width,
                MS_m_z,
            );
            precursor.isolation_window.set(
                MS_isolation_window_upper_offset,
                isolation_width,
                MS_m_z,
            );
            precursor.isolation_window.user_params.push(UserParam::new(
                "ms level",
                precursor_info.ms_level.to_string(),
                "",
                CVID_Unknown,
            ));

            let mut activation_type = precursor_info.activation_type;
            if activation_type == crate::adapters::thermo::detail::activation::UNKNOWN {
                activation_type = crate::adapters::thermo::detail::activation::CID; // assume CID
            }
            set_activation_type(
                activation_type,
                scan_info.supplemental_activation_type,
                &mut precursor.activation,
            );
            if activation_type
                & (crate::adapters::thermo::detail::activation::CID
                    | crate::adapters::thermo::detail::activation::HCD)
                != 0
            {
                precursor.activation.set(
                    MS_collision_energy,
                    precursor_info.activation_energy,
                    UO_electronvolt,
                );
            }
            if scan_info.supplemental_activation_type
                != crate::adapters::thermo::detail::activation::UNKNOWN
            {
                precursor.activation.set(
                    MS_supplemental_collision_energy,
                    scan_info.supplemental_activation_energy,
                    UO_electronvolt,
                );
            }

            let mut precursor_charge = precursor_info.charge_state;
            if precursor_charge == 0 && precursor_info.ms_level == ms_level - 1 {
                precursor_charge = scan_info.precursor_charge();
            }
            if precursor_charge > 0 {
                selected_ion.set_value(MS_charge_state, precursor_charge);
            }
            selected_ion.set(MS_selected_ion_m_z, isolation_mz, MS_m_z);
            precursor.selected_ions.push(selected_ion);

            // TODO: how to get precursor's isolation m/z in this branch?
            let precursor_isolation_mz = 0.0;
            let (precursor_scan_index, non_precursor_master_scan_number) = self
                .find_precursor_spectrum_index(
                    precursor_info.ms_level,
                    isolation_mz,
                    precursor_isolation_mz,
                    index,
                )?;
            if precursor_scan_index < self.index.len() {
                precursor.spectrum_id = self.native_id(precursor_scan_index);
            }
            if non_precursor_master_scan_number > 0 {
                result.user_params.push(UserParam::new(
                    "master scan number",
                    non_precursor_master_scan_number.to_string(),
                    "xsd:positiveInteger",
                    CVID_Unknown,
                ));
            }

            if add_multi_fill && let Some(t) = fill_time_itr.next() {
                scan.user_params.push(UserParam::new(
                    "MultiFillTime",
                    lexical_cast_string(t),
                    "xsd:double",
                    CVID_Unknown,
                ));
            }
            result.precursors.push(precursor);
        }
        Ok(())
    }

    /// The single-chain branch of pwiz `spectrum()` (one precursor per MS level).
    #[allow(clippy::too_many_arguments)]
    fn single_chain_precursors(
        &self,
        index: usize,
        ms_level: i32,
        (scan_segment, scan_event): (i32, i32),
        detail_level: DetailLevel,
        scan_info: &ScanInfo,
        centroid: &dyn Fn(&IndexEntry) -> bool,
        result: &mut Spectrum,
    ) -> Result<()> {
        let ie = &self.index[index];
        const DEFAULT_ISOLATION_WINDOW_LOWER_OFFSET: f64 = 1.5;
        const DEFAULT_ISOLATION_WINDOW_UPPER_OFFSET: f64 = 2.5;
        let precursor_count = scan_info.precursors.len();
        for i in (0..precursor_count).rev() {
            let precursor_info = &scan_info.precursors[i];
            let mut precursor = Precursor::default();
            let mut selected_ion = SelectedIon::default();

            if precursor_info.ms_level == ms_level - 1 {
                // Observed (LTQ Velos, format 64): without the trailer value the oracle
                // reports the method's isolation width, not the reaction's, so RawFileReader's
                // width for the primary precursor is taken to be 0 there.
                let tag = format!("MS{ms_level} Isolation Width:");
                let mut isolation_width = scan_info
                    .trailer_double(&tag)
                    .map(|w| w / 2.0)
                    .unwrap_or(0.0);
                // if scan trailer did not have isolation width, try the instrument method
                if isolation_width == 0.0 {
                    isolation_width = self
                        .raw
                        .isolation_width_from_method(scan_segment, scan_event)
                        / 2.0;
                    if isolation_width == 0.0 {
                        isolation_width =
                            self.raw.default_isolation_width(scan_segment, ms_level) / 2.0;
                    }
                    // neither: no isolation offsets, as the oracle writes them (PXD021708,
                    // Fusion Lumos MS2-MS3 crosslink: no "MS3 Isolation Width:" value, no
                    // method width). An MS2 has none either when the method lists the segment's scan
                    // events but no width for this one (PXD000594: "Scan Events 2 and 3 repeated for
                    // top 3 peaks"); without such a list there is a warning.
                    // SRM scans (TSQ Altis, PXD072595): no width anywhere, no offsets in the
                    // oracle either. A file with neither trailer records nor a method (MSV000081157,
                    // LTQ FT) has no width to find.
                    let nothing_stored =
                        !scan_info.has_trailer_record() && !self.raw.has_method_text();
                    if isolation_width == 0.0
                        && !nothing_stored
                        && ms_level < 3
                        && ie.scan_type != ScanType::Srm
                        && !self.raw.method_lists_scan_events(scan_segment)
                    {
                        self.raw.warn_first("isolation width", || {
                            format!(
                                "[SpectrumList_Thermo] isolation window offsets left out, first in scan {}: no \"{tag}\" trailer value and no isolation width in the instrument method",
                                ie.scan
                            )
                        });
                    }
                }
                let isolation_mz = ie.isolation_mz;
                precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    isolation_mz,
                    MS_m_z,
                );
                if isolation_width != 0.0 {
                    precursor.isolation_window.set(
                        MS_isolation_window_lower_offset,
                        isolation_width,
                        MS_m_z,
                    );
                    precursor.isolation_window.set(
                        MS_isolation_window_upper_offset,
                        isolation_width,
                        MS_m_z,
                    );
                }

                let mut selected_ion_mz = scan_info.precursor_mz(i, true); // monoisotopic m/z is preferred
                if selected_ion_mz > 0.0 && detail_level != DetailLevel::FastMetadata {
                    let mut precursor_charge = scan_info.precursor_charge();

                    // if an appropriate zoom scan was found, try to get monoisotopic m/z and/or charge from it
                    if let Some(zoom) =
                        self.find_precursor_zoom_scan(ms_level - 1, isolation_mz, index)?
                    {
                        if selected_ion_mz == isolation_mz
                            && let Some(m) = zoom.trailer_double("Monoisotopic M/Z:")
                            && m > 0.0
                        {
                            selected_ion_mz = m;
                        }
                        if precursor_charge == 0 {
                            precursor_charge = zoom.precursor_charge();
                        }
                    }

                    // if the monoisotopic m/z is outside the isolation window (due to Thermo
                    // firmware bug), reset it to isolation m/z
                    if isolation_width <= 2.0 {
                        if selected_ion_mz
                            < isolation_mz - DEFAULT_ISOLATION_WINDOW_LOWER_OFFSET * 2.0
                            || selected_ion_mz
                                > isolation_mz + DEFAULT_ISOLATION_WINDOW_UPPER_OFFSET
                        {
                            selected_ion_mz = isolation_mz;
                        }
                    } else if selected_ion_mz < isolation_mz - isolation_width
                        || selected_ion_mz > isolation_mz + isolation_width
                    {
                        selected_ion_mz = isolation_mz;
                    }

                    // add selected ion m/z (even if it's still equal to isolation m/z)
                    selected_ion.set(MS_selected_ion_m_z, selected_ion_mz, MS_m_z);

                    // add charge state if available
                    if precursor_charge > 0 {
                        selected_ion.set_value(MS_charge_state, precursor_charge);
                    }

                    let precursor_isolation_mz = if i > 0 {
                        scan_info.precursor_mz(i - 1, false)
                    } else {
                        0.0
                    };
                    let (precursor_scan_index, non_precursor_master_scan_number) = self
                        .find_precursor_spectrum_index(
                            ms_level - 1,
                            isolation_mz,
                            precursor_isolation_mz,
                            index,
                        )?;
                    if precursor_scan_index < self.index.len() {
                        precursor.spectrum_id = self.native_id(precursor_scan_index);
                        if detail_level >= DetailLevel::FullMetadata {
                            let isolation_query_width = if isolation_width == 0.0 {
                                isolation_width
                            } else {
                                DEFAULT_ISOLATION_WINDOW_LOWER_OFFSET
                            };
                            let precursor_intensity = self.get_precursor_intensity(
                                precursor_scan_index,
                                isolation_mz,
                                isolation_query_width,
                                centroid,
                            )?;
                            if precursor_intensity > 0.0 {
                                selected_ion.set(
                                    MS_peak_intensity,
                                    precursor_intensity,
                                    MS_number_of_detector_counts,
                                );
                            }
                        }
                    }
                    if non_precursor_master_scan_number > 0 {
                        result.user_params.push(UserParam::new(
                            "master scan number",
                            non_precursor_master_scan_number.to_string(),
                            "xsd:positiveInteger",
                            CVID_Unknown,
                        ));
                    }
                }

                let mut activation_type = precursor_info.activation_type;
                if activation_type == crate::adapters::thermo::detail::activation::UNKNOWN {
                    activation_type = crate::adapters::thermo::detail::activation::CID; // assume CID
                }
                set_activation_type(
                    activation_type,
                    scan_info.supplemental_activation_type,
                    &mut precursor.activation,
                );
                if activation_type
                    & (crate::adapters::thermo::detail::activation::CID
                        | crate::adapters::thermo::detail::activation::HCD)
                    != 0
                {
                    precursor.activation.set(
                        MS_collision_energy,
                        precursor_info.activation_energy,
                        UO_electronvolt,
                    );
                }
                if scan_info.supplemental_activation_type
                    != crate::adapters::thermo::detail::activation::UNKNOWN
                {
                    precursor.activation.set(
                        MS_supplemental_collision_energy,
                        scan_info.supplemental_activation_energy,
                        UO_electronvolt,
                    );
                }

                precursor.selected_ions.push(selected_ion);
                precursor.isolation_window.user_params.push(UserParam::new(
                    "ms level",
                    precursor_info.ms_level.to_string(),
                    "",
                    CVID_Unknown,
                ));
                result.precursors.push(precursor);
            } else {
                // this is not the primary precursor (precursorMsLevel < msLevel-1)
                let isolation_width = precursor_info.isolation_width / 2.0;
                // pwiz asks the instrument method when the width is 0 (not readable here)
                let isolation_mz = precursor_info.isolation_mz;
                precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    isolation_mz,
                    MS_m_z,
                );
                if isolation_width != 0.0 {
                    precursor.isolation_window.set(
                        MS_isolation_window_lower_offset,
                        isolation_width,
                        MS_m_z,
                    );
                    precursor.isolation_window.set(
                        MS_isolation_window_upper_offset,
                        isolation_width,
                        MS_m_z,
                    );
                }

                let mut selected_ion_mz = precursor_info.monoisotopic_mz; // probably the same as isolationMz
                if isolation_width <= 2.0 {
                    if selected_ion_mz < isolation_mz - DEFAULT_ISOLATION_WINDOW_LOWER_OFFSET * 2.0
                        || selected_ion_mz > isolation_mz + DEFAULT_ISOLATION_WINDOW_UPPER_OFFSET
                    {
                        selected_ion_mz = isolation_mz;
                    }
                } else if selected_ion_mz < isolation_mz - isolation_width
                    || selected_ion_mz > isolation_mz + isolation_width
                {
                    selected_ion_mz = isolation_mz;
                }
                selected_ion.set(MS_selected_ion_m_z, selected_ion_mz, MS_m_z);

                let mut precursor_charge = precursor_info.charge_state;
                if precursor_charge == 0 {
                    precursor_charge = scan_info.precursor_charge();
                }
                if precursor_charge > 0 {
                    selected_ion.set_value(MS_charge_state, precursor_charge);
                }

                let mut activation_type = precursor_info.activation_type;
                if activation_type == crate::adapters::thermo::detail::activation::UNKNOWN {
                    activation_type = crate::adapters::thermo::detail::activation::CID; // assume CID
                }
                set_activation_type(
                    activation_type,
                    scan_info.supplemental_activation_type,
                    &mut precursor.activation,
                );
                if activation_type
                    & (crate::adapters::thermo::detail::activation::CID
                        | crate::adapters::thermo::detail::activation::HCD)
                    != 0
                {
                    precursor.activation.set(
                        MS_collision_energy,
                        precursor_info.activation_energy,
                        UO_electronvolt,
                    );
                }
                if scan_info.supplemental_activation_type
                    != crate::adapters::thermo::detail::activation::UNKNOWN
                {
                    precursor.activation.set(
                        MS_supplemental_collision_energy,
                        scan_info.supplemental_activation_energy,
                        UO_electronvolt,
                    );
                }

                precursor.selected_ions.push(selected_ion);
                precursor.isolation_window.user_params.push(UserParam::new(
                    "ms level",
                    precursor_info.ms_level.to_string(),
                    "",
                    CVID_Unknown,
                ));
                result.precursors.push(precursor);
            }
        }
        Ok(())
    }

    /// pwiz `findPrecursorSpectrumIndex`: (index or `size()`, non-precursor master scan number).
    fn find_precursor_spectrum_index(
        &self,
        precursor_ms_level: i32,
        isolation_mz: f64,
        precursor_isolation_mz: f64,
        mut index: usize,
    ) -> Result<(usize, i64)> {
        let size = self.index.len();
        // exit early if the precursor MS level doesn't exist (i.e. targeted MSn runs)
        if self.num_spectra_of_ms_order(precursor_ms_level) == 0 {
            return Ok((size, 0));
        }
        let mut master_scan = self
            .raw
            .trailer_long(self.index[index].scan, "Master Scan Number:", -1)
            .map_err(io_to_model)?;
        let mut non_precursor_master_scan_number = 0;

        // return first scan with MSn-1 that matches the precursor isolation m/z
        while index > 0 {
            index -= 1;
            let ie = &self.index[index];
            if ie.ms_order < 1 {
                continue;
            }
            if master_scan > -1 {
                if master_scan == ie.scan as i64 {
                    if ie.ms_order == precursor_ms_level {
                        return Ok((index, non_precursor_master_scan_number));
                    }
                    // master scan is a non-precursor triggering scan (e.g. ETD triggers HCD of the same MS level)
                    non_precursor_master_scan_number = master_scan;
                    master_scan = -1;
                    continue;
                }
                // master scan not in index (i.e. SIM scan without simAsSpectra)
                if master_scan > ie.scan as i64 {
                    return Ok((size, non_precursor_master_scan_number));
                }
                continue;
            }

            if ie.ms_order == precursor_ms_level
                && (precursor_isolation_mz == 0.0 || precursor_isolation_mz == ie.isolation_mz)
            {
                // make sure the precursorIsolationMz (for zoom scans) or isolationMz (for
                // other MSn scans) is in the scan window
                let isolation_mz_to_find = if ie.scan_type == ScanType::Zoom {
                    precursor_isolation_mz
                } else {
                    isolation_mz
                };
                let info = self.raw.scan_info(ie.scan).map_err(io_to_model)?;
                let ranges = info.scan_ranges();
                let mz_in_range =
                    if matches!(ie.scan_type, ScanType::Sim | ScanType::Srm) && ranges.len() > 1 {
                        ranges.iter().any(|(lo, hi)| {
                            isolation_mz_to_find >= *lo && isolation_mz_to_find <= *hi
                        })
                    } else {
                        isolation_mz_to_find >= info.low_mass()
                            && isolation_mz_to_find <= info.high_mass()
                    };
                if !mz_in_range {
                    continue;
                }
                return Ok((index, non_precursor_master_scan_number));
            }
        }
        Ok((size, non_precursor_master_scan_number))
    }

    /// pwiz `getPrecursorIntensity`.
    fn get_precursor_intensity(
        &self,
        precursor_spectrum_index: usize,
        isolation_mz: f64,
        isolation_half_width: f64,
        centroid: &dyn Fn(&IndexEntry) -> bool,
    ) -> Result<f64> {
        let cached = self
            .precursor_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .find(precursor_spectrum_index);
        let data = match cached {
            Some(d) => d,
            None => {
                let pie = &self.index[precursor_spectrum_index];
                let do_centroid = centroid(pie);
                let (mz, intensity) = self
                    .raw
                    .mass_list(pie.scan, do_centroid)
                    .map_err(io_to_model)?;
                let d = Arc::new((mz, intensity));
                self.precursor_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(precursor_spectrum_index, d.clone());
                d
            }
        };
        let (mz, intensity) = (&data.0, &data.1);
        let start = mz.partition_point(|&m| m < isolation_mz - isolation_half_width);
        let mut precursor_intensity = 0.0;
        for k in start..mz.len() {
            if mz[k] >= isolation_mz + isolation_half_width {
                break;
            }
            precursor_intensity += intensity[k];
        }
        Ok(precursor_intensity)
    }

    /// pwiz `findPrecursorZoomScan`.
    fn find_precursor_zoom_scan(
        &self,
        precursor_ms_level: i32,
        precursor_isolation_mz: f64,
        mut index: usize,
    ) -> Result<Option<ScanInfo<'_>>> {
        // exit early if no zoom scans exist
        if self.num_spectra_of_scan_type(ScanType::Zoom) == 0 {
            return Ok(None);
        }
        while index > 0 {
            index -= 1;
            let ie = &self.index[index];
            if ie.scan_type != ScanType::Zoom || ie.ms_order != precursor_ms_level {
                continue;
            }
            // pwiz reads scan number index+1 here (correct when scans are numbered from 1 and
            // no scan was skipped before this one)
            let scan = u32::try_from(index + 1).map_err(|_| runtime("scan number overflow"))?;
            let zoom = self.raw.scan_info(scan).map_err(io_to_model)?;
            if precursor_isolation_mz < zoom.low_mass() || precursor_isolation_mz > zoom.high_mass()
            {
                continue;
            }
            return Ok(Some(zoom));
        }
        Ok(None)
    }
}

/// "IT=a;b;c" with numeric fields, the Multi Inject Info form pwiz's parser cannot read.
fn is_semicolon_fill_times(v: &str) -> bool {
    let Some(rest) = v.trim().strip_prefix("IT=") else {
        return false;
    };
    rest.contains(';') && rest.split(';').all(|f| f.trim().parse::<f64>().is_ok())
}

/// pwiz `getMultiFillTimes`: fill times from a "Multi Inject Info:" value such as
/// "IT=12.3,12.3"; empty for a blank value.
pub fn get_multi_fill_times(multi_fill: &str) -> std::result::Result<Vec<f64>, String> {
    let mut fill_times = Vec::new();
    if multi_fill.trim().is_empty() {
        return Ok(fill_times);
    }
    let attribute: Vec<&str> = multi_fill.split('=').collect();
    if attribute.len() != 2 || attribute[0] != "IT" {
        return Err(format!(
            "[SpectrumList_Thermo::getMultiFillTImes()] Unexpected fill time format: {multi_fill}"
        ));
    }
    let data = attribute[1].trim_matches(|c| c == ' ' || c == ',');
    for s in data.split(',') {
        fill_times.push(
            s.parse::<f64>()
                .map_err(|_| format!("bad lexical cast: {s}"))?,
        );
    }
    Ok(fill_times)
}

fn bad_identity(index: usize) -> Error {
    runtime(format!(
        "[SpectrumList_Thermo::spectrumIdentity()] Bad index: {index}"
    ))
}

impl SpectrumList for SpectrumListThermo {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.identities
            .get(index, |i| self.native_id(i))
            .ok_or_else(|| bad_identity(index))
    }

    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.identities
            .make(index, |i| self.native_id(i))
            .ok_or_else(|| bad_identity(index))
    }

    fn find(&self, id: &str) -> usize {
        if let Ok(scan_number) = id.parse::<usize>()
            && scan_number >= 1
            && scan_number <= self.size()
        {
            return scan_number - 1;
        }
        match self.index_of(id) {
            Some(i) => i,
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

impl StoredCentroids for SpectrumListThermo {
    fn processing_method_name(&self) -> &'static str {
        "Thermo/Xcalibur peak picking"
    }

    fn coverage(&self, ms_levels: &IntegerSet) -> StoredCentroidCoverage {
        StoredCentroidCoverage::of(
            self.index
                .iter()
                .filter(|ie| ms_levels.contains(ie.ms_order))
                .filter_map(|ie| self.stores_centroids(ie)),
        )
    }

    fn spectrum_with_stored_centroids(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels: &IntegerSet,
    ) -> Result<SpectrumPtr> {
        self.spectrum_selected(index, detail_level, &|ie| {
            ms_levels.contains(ie.ms_order) && self.stores_centroids(ie) == Some(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SpectrumList_Thermo.cpp TEST_CASE("getMultiFillTimes()")
    #[test]
    fn multi_fill_times() {
        assert_eq!(get_multi_fill_times("").unwrap(), Vec::<f64>::new());
        assert_eq!(
            get_multi_fill_times("IT=12.3,12.3").unwrap(),
            vec![12.3, 12.3]
        );
        assert_eq!(
            get_multi_fill_times("IT=12.3,12.3,").unwrap(),
            vec![12.3, 12.3]
        );
        assert_eq!(
            get_multi_fill_times("IT=12.3,12.3,  ").unwrap(),
            vec![12.3, 12.3]
        );
        assert!(get_multi_fill_times("IT=15;15;15;15 ").is_err());
        assert!(is_semicolon_fill_times("IT=15;15;15;15 "));
        assert!(!is_semicolon_fill_times("IT=15 "));
        assert!(!is_semicolon_fill_times("IT=1;x"));
    }

    /// Ported from ProteoWizard pwiz/data/msdata/SpectrumListCacheTest.cpp (testMemoryMRUCache) at
    /// ed8dc8a (Apache-2.0), on this cache's fixed capacity of 10: eight older entries stand
    /// behind the test's two. Finding an entry makes it the most recent too, as in `mru_list`.
    #[test]
    fn mru_cache_order() {
        let mut c = PrecursorCache::default();
        assert!(c.entries.is_empty());
        let put = |c: &mut PrecursorCache, i: usize| c.insert(i, Arc::new((vec![], vec![])));
        let order =
            |c: &PrecursorCache| -> Vec<usize> { c.entries.iter().map(|(i, _)| *i).collect() };
        put(&mut c, 0);
        put(&mut c, 1);
        assert_eq!(order(&c), [1, 0]);
        put(&mut c, 0);
        assert_eq!(order(&c), [0, 1]);
        for i in 2..10 {
            put(&mut c, i);
        }
        assert_eq!(c.entries.len(), PrecursorCache::CAPACITY);
        assert!(c.find(1).is_some());
        put(&mut c, 10);
        assert_eq!(order(&c), [10, 1, 9, 8, 7, 6, 5, 4, 3, 2]);
    }

    #[test]
    fn mru_cache_keeps_ten() {
        let mut c = PrecursorCache::default();
        for i in 0..12 {
            c.insert(i, Arc::new((vec![i as f64], vec![])));
        }
        assert!(c.find(0).is_none());
        assert!(c.find(1).is_none());
        assert!(c.find(2).is_some());
        assert!(c.find(11).is_some());
    }
}

#[cfg(test)]
mod trailer_memory_tests {
    use super::*;
    use crate::adapters::thermo::chromatogram_list::ChromatogramListThermo;
    use rawbridge_msdata::model::ChromatogramList;

    /// Indexing a run and reading all its spectra and chromatograms keeps no trailer record: they
    /// were 7.8 KB a scan, 2.7 GB on a run of 353,359 scans.
    #[test]
    #[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs"]
    fn no_trailer_record_is_kept() {
        let cache = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"))
            .join(".cache/msconvert-rs/fixtures/Reader_Thermo_Test.data");
        let path = cache.join("090701-LTQVelos-unittest-01.raw");
        let raw = Arc::new(RawFile::open(&path).expect("open"));
        let config = ReaderConfig::default();
        let spectra = SpectrumListThermo::new(raw.clone(), &config).expect("spectra");
        let chromatograms = ChromatogramListThermo::new(raw.clone(), &config).expect("chrom");
        for i in 0..spectra.size() {
            spectra.spectrum(i, true).expect("spectrum");
        }
        for i in 0..chromatograms.size() {
            chromatograms.chromatogram(i, true).expect("chromatogram");
        }
        assert!(spectra.size() > 1);
        assert!(raw.trailer(raw.first_scan()).expect("trailer").is_some());
        assert_eq!(
            raw.raw.scan_parameters.capacity(),
            0,
            "trailer records kept"
        );
    }
}
