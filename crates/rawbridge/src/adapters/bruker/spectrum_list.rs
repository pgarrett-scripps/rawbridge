// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/SpectrumList_Bruker.cpp at ed8dc8a (Apache-2.0).
// See NOTICE. Only the TDF and TSF code paths are ported; the vendor-API calls are answered by
// crate::adapters::bruker::tims (reconstructed on rawbridge-bruker).

//! `SpectrumList_Bruker` for TDF and TSF.

use crate::adapters::bruker::tims::{Backend, CompassData, ccs_to_one_over_k0, one_over_k0_to_ccs};
use rawbridge_filters::IntegerSet;
use rawbridge_filters::spectrum::peak_picking::{StoredCentroidCoverage, StoredCentroids};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::sync::{Arc, OnceLock};

const CHUNK: usize = 1 << 14;

/// pwiz `SpectrumList_Bruker` (TDF/TSF).
pub struct SpectrumListBruker {
    pub(crate) data: Arc<CompassData>,
    config: ReaderConfig,
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    size: usize,
    /// Lazily materialized identities in chunks (pwiz keeps `index_` for every spectrum).
    identities: Vec<OnceLock<Box<[SpectrumIdentity]>>>,
}

impl SpectrumListBruker {
    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        match &self.data.backend {
            Backend::Tdf(t) => t.reader.info(),
            Backend::Tsf(t) => t.reader.info(),
        }
    }

    pub(crate) fn new(data: Arc<CompassData>, config: ReaderConfig) -> Self {
        let size = data.spectrum_count();
        let chunks = size.div_ceil(CHUNK);
        SpectrumListBruker {
            data,
            config,
            default_ic: None,
            base: SpectrumListBase::default(),
            size,
            identities: (0..chunks).map(|_| OnceLock::new()).collect(),
        }
    }

    pub(crate) fn set_default_instrument_configuration(
        &mut self,
        ic: Option<InstrumentConfigurationPtr>,
    ) {
        self.default_ic = ic;
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    /// Whether spectrum `index` is an isolation window or a mobility scan of a frame, so that the
    /// frame's `SummedIntensities` and `MaxIntensity`, which msconvert writes, are not its own.
    pub(crate) fn is_part_of_frame(&self, index: usize) -> bool {
        match &self.data.backend {
            Backend::Tdf(t) if self.data.combine => t.combined[index].window.is_some(),
            Backend::Tdf(_) => true,
            Backend::Tsf(_) => false,
        }
    }

    /// Frames with data that are no spectra of this run: why, and how many.
    pub(crate) fn left_out(&self) -> Option<(&'static str, usize)> {
        let left_out = match &self.data.backend {
            Backend::Tdf(t) => (
                "diaPASEF MS2 frames without an isolation window (msconvert leaves them out)",
                t.frames_without_window(),
            ),
            Backend::Tsf(t) => (
                "TSF frames whose line spectrum has no peaks; their profile is not read (msconvert leaves them out)",
                t.profiles_without_peaks,
            ),
        };
        Some(left_out).filter(|(_, n)| *n > 0)
    }

    /// Native ID of spectrum `index` (pwiz `createIndex`).
    fn native_id(&self, index: usize) -> String {
        match &self.data.backend {
            Backend::Tdf(t) if self.data.combine => {
                let c = &t.combined[index];
                format!(
                    "merged={index} frame={} scanStart={} scanEnd={}",
                    t.frames[c.frame as usize].info.id,
                    c.begin + 1,
                    c.end
                )
            }
            Backend::Tdf(t) => {
                let (pos, scan) = t.scan_at(index).expect("index < size");
                format!("frame={} scan={}", t.frames[pos as usize].info.id, scan + 1)
            }
            Backend::Tsf(t) => format!("frame={}", t.frames[t.spectra[index] as usize].id),
        }
    }

    fn spot_id(&self, index: usize) -> String {
        match &self.data.backend {
            Backend::Tsf(t) => {
                let id = t.frames[t.spectra[index] as usize].id;
                t.maldi
                    .get(&id)
                    .map(|(chip, spot)| format!("chip={chip} spot={spot}"))
                    .unwrap_or_default()
            }
            Backend::Tdf(_) => String::new(),
        }
    }

    fn chunk(&self, c: usize) -> &[SpectrumIdentity] {
        self.identities[c].get_or_init(|| {
            let start = c * CHUNK;
            let end = (start + CHUNK).min(self.size);
            (start..end).map(|i| self.identity(i)).collect()
        })
    }

    /// The identity of spectrum `index`, which must be less than `size`.
    fn identity(&self, index: usize) -> SpectrumIdentity {
        SpectrumIdentity {
            index,
            id: self.native_id(index),
            spot_id: self.spot_id(index),
            source_file_position: -1,
        }
    }

    fn check_index(&self, index: usize) -> Result<()> {
        if index >= self.size {
            return Err(Error::Runtime(format!(
                "[SpectrumList_Bruker::spectrumIdentity()] Bad index: {index}"
            )));
        }
        Ok(())
    }

    /// pwiz `spectrum(index, DetailLevel, msLevelsToCentroid)`: the vendor-centroiding entry
    /// point. For TSF a level in `ms_levels_to_centroid` reads line spectra; TDF data is
    /// always centroided.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        crate::adapters::bruker::spectrum::build(self, index, detail_level, ms_levels_to_centroid)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    pub(crate) fn config(&self) -> &ReaderConfig {
        &self.config
    }
    pub(crate) fn default_ic(&self) -> Option<InstrumentConfigurationPtr> {
        self.default_ic.clone()
    }
}

impl StoredCentroids for SpectrumListBruker {
    fn processing_method_name(&self) -> &'static str {
        "Bruker/Agilent/CompassXtract peak picking"
    }

    /// TDF stores centroids only; TSF declares its line spectra for the whole file.
    fn coverage(&self, _ms_levels: &IntegerSet) -> StoredCentroidCoverage {
        match &self.data.backend {
            Backend::Tsf(t) if !t.has_line => StoredCentroidCoverage::None,
            _ => StoredCentroidCoverage::All,
        }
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

impl SpectrumList for SpectrumListBruker {
    fn size(&self) -> usize {
        self.size
    }

    /// One spectrum per TIMS scan has tens of points, and a frame about a thousand such spectra.
    fn read_ahead_batch(&self) -> usize {
        match &self.data.backend {
            Backend::Tdf(_) if !self.data.combine => 64,
            _ => 1,
        }
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.check_index(index)?;
        Ok(&self.chunk(index / CHUNK)[index % CHUNK])
    }

    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.check_index(index)?;
        Ok(self.identity(index))
    }

    fn find(&self, id: &str) -> usize {
        let found = match &self.data.backend {
            Backend::Tdf(_) if self.data.combine => {
                // merged ids are in the id map; parse the index out and confirm.
                id::value(id, "merged")
                    .ok()
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|&i| i < self.size && self.native_id(i) == id)
            }
            Backend::Tdf(t) => (|| {
                let frame = id::value(id, "frame").ok()?.parse::<u64>().ok()?;
                let scan = id::value(id, "scan").ok()?.parse::<u32>().ok()?;
                t.index_of(frame, scan)
            })(),
            Backend::Tsf(t) => (|| {
                let frame = id::value(id, "frame").ok()?.parse::<u64>().ok()?;
                let pos = *t.frame_pos.get(&frame)?;
                t.spectra.binary_search(&pos).ok()
            })(),
        };
        match found {
            Some(i) => i,
            None => self.base.check_native_id_find_result(self, self.size, id),
        }
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        let level = if get_binary_data {
            DetailLevel::FullData
        } else {
            DetailLevel::FullMetadata
        };
        self.spectrum_centroided(index, level, &|_| false)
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

    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        Some(self)
    }
}

impl SpectrumListIonMobility for SpectrumListBruker {
    fn has_ion_mobility(&self) -> bool {
        matches!(self.data.backend, Backend::Tdf(_))
    }
    fn has_combined_ion_mobility(&self) -> bool {
        matches!(self.data.backend, Backend::Tdf(_)) && self.data.combine
    }
    fn can_convert_ion_mobility_and_ccs(&self) -> bool {
        matches!(self.data.backend, Backend::Tdf(_))
    }
    fn ion_mobility_to_ccs(&self, ion_mobility: f64, mz: f64, charge: i32) -> f64 {
        one_over_k0_to_ccs(ion_mobility, mz, charge)
    }
    fn ccs_to_ion_mobility(&self, ccs: f64, mz: f64, charge: i32) -> f64 {
        ccs_to_one_over_k0(ccs, mz, charge)
    }
}
