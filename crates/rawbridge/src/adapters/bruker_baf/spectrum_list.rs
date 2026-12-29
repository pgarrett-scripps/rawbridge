// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/SpectrumList_Bruker.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. Only the BAF code path is ported (createIndex "scan=N" ids, the MS
// branch of spectrum()); the vendor-API calls are answered by crate::adapters::bruker_baf::baf.

//! `SpectrumList_Bruker` for BAF.

use crate::adapters::bruker_baf::baf::{BafActivation, BafData};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// pwiz `SpectrumList_Bruker` (BAF).
pub struct SpectrumListBrukerBaf {
    data: Arc<BafData>,
    #[allow(dead_code)]
    config: ReaderConfig,
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    identities: Vec<SpectrumIdentity>,
}

impl SpectrumListBrukerBaf {
    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        self.data.run_info()
    }

    pub(crate) fn new(data: Arc<BafData>, config: ReaderConfig) -> Self {
        // createIndex: scan=1..getMSSpectrumCount()
        let identities = (0..data.spectra.len())
            .map(|i| SpectrumIdentity {
                index: i,
                id: format!("scan={}", i + 1),
                spot_id: String::new(),
                source_file_position: -1,
            })
            .collect();
        SpectrumListBrukerBaf {
            data,
            config,
            default_ic: None,
            base: SpectrumListBase::default(),
            identities,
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

    /// pwiz `spectrum(index, DetailLevel, msLevelsToCentroid)`: the vendor-centroiding entry
    /// point (`peakPicking vendor`). Asking for line (centroid) data of any spectrum fails
    /// closed: no oracle output verifies the vendor API's BAF line spectra.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        self.build(index, detail_level, ms_levels_to_centroid)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> rawbridge_msdata::io::Result<Spectrum> {
        let si = self.identities.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_Bruker::spectrum()] Bad index: {index}"
            ))
        })?;
        let mut result = Spectrum::default();
        result.identity.index = si.index;
        result.identity.id = si.id.clone();

        // the scan element may be empty for MALDI spectra, but it's required for a valid file
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_ic.clone(),
            ..Default::default()
        };

        let v = &self.data.spectra[index];
        let ms_level = v.ms_level;
        result.set(MS_ms_level, ms_level, CVID_Unknown);
        if ms_level == 1 {
            result.set_cv(MS_MS1_spectrum);
        } else {
            result.set_cv(MS_MSn_spectrum);
        }

        if v.retention_time > 0.0 {
            scan.set(MS_scan_start_time, v.retention_time, UO_second);
        }
        if v.scan_range.0 > 0.0 && v.scan_range.1 > 0.0 {
            scan.scan_windows
                .push(ScanWindow::new(v.scan_range.0, v.scan_range.1, MS_m_z));
        }
        if v.positive {
            result.set_cv(MS_positive_scan);
        } else {
            result.set_cv(MS_negative_scan);
        }
        if v.tic > 0.0 {
            result.set(MS_base_peak_intensity, v.bpi, CVID_Unknown);
            result.set(MS_total_ion_current, v.tic, CVID_Unknown);
        }

        if detail_level == DetailLevel::InstantMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }
        // msLevel > 1: getFragmentationData/getIsolationData (one CID precursor; BafData::open
        // admits nothing else).
        if ms_level > 1
            && let Some(p) = &v.precursor
        {
            let mut precursor = Precursor::default();
            if p.mz > 0.0 {
                let mut selected_ion = SelectedIon::new(p.mz);
                if p.charge > 0 {
                    selected_ion.set(MS_charge_state, p.charge, CVID_Unknown);
                }
                match p.activation {
                    BafActivation::Cid => precursor.activation.set_cv(MS_CID),
                    BafActivation::InSourceCid => precursor
                        .activation
                        .set_cv(MS_in_source_collision_induced_dissociation),
                    BafActivation::Unknown => {}
                }
                precursor.selected_ions.push(selected_ion);
                // isolationInfo.isolationMz is the same value as the selected ion here.
                precursor
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, p.mz, MS_m_z);
                if p.isolation_width > 0.0 {
                    let half = p.isolation_width / 2.0;
                    precursor
                        .isolation_window
                        .set(MS_isolation_window_lower_offset, half, MS_m_z);
                    precursor
                        .isolation_window
                        .set(MS_isolation_window_upper_offset, half, MS_m_z);
                }
                if p.collision_energy.abs() > 0.0 {
                    precursor.activation.set(
                        MS_collision_energy,
                        p.collision_energy.abs(),
                        CVID_Unknown,
                    );
                }
            }
            if !precursor.selected_ions.is_empty() || !precursor.isolation_window.empty() {
                result.precursors.push(precursor);
            }
        }
        if detail_level == DetailLevel::FastMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }
        result.scan_list.set_cv(MS_no_combination);
        result.scan_list.scans.push(scan);

        let get_line_data = ms_levels_to_centroid(ms_level);
        if get_line_data {
            return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                "[SpectrumList_Bruker] vendor centroiding (line data) of Bruker BAF spectra is unverified; spectrum {} was asked for centroids",
                si.id
            )));
        }
        if detail_level == DetailLevel::FullData {
            // getProfileData, or getLineData when there is no profile; BafData::open admits
            // only spectra with a non-empty profile or a line block.
            let (mz, intensity) = self.data.data(index)?;
            result.set_cv(if v.centroid {
                MS_centroid_spectrum
            } else {
                MS_profile_spectrum
            });
            result
                .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
                .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;
            result.default_array_length = mz.len();
        } else if detail_level == DetailLevel::FullMetadata {
            result.default_array_length = v.data_size;
            result.set_cv(if v.centroid {
                MS_centroid_spectrum
            } else {
                MS_profile_spectrum
            });
        }
        Ok(result)
    }
}

impl SpectrumList for SpectrumListBrukerBaf {
    fn size(&self) -> usize {
        self.identities.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.identities.get(index).ok_or_else(|| {
            Error::Runtime(format!(
                "[SpectrumList_Bruker::spectrumIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        let found = id::value(id, "scan")
            .ok()
            .filter(|_| id.starts_with("scan=") && !id.contains(' '))
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n >= 1 && n <= self.identities.len() && self.identities[n - 1].id == id)
            .map(|n| n - 1);
        match found {
            Some(i) => i,
            None => self
                .base
                .check_native_id_find_result(self, self.identities.len(), id),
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
}
