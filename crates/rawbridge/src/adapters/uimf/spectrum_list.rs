// Ported from ProteoWizard pwiz/data/vendor_readers/UIMF/SpectrumList_UIMF.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `SpectrumList_UIMF`.

use crate::adapters::uimf::data::{FrameType, UimfFile};
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// pwiz `SpectrumList_UIMF`: one spectrum per drift scan.
pub struct SpectrumListUimf {
    file: Arc<UimfFile>,
    scan_window: (f64, f64),
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    identities: Vec<SpectrumIdentity>,
}

impl SpectrumListUimf {
    pub(crate) fn new(
        file: Arc<UimfFile>,
        default_ic: Option<InstrumentConfigurationPtr>,
        dp: DataProcessingPtr,
    ) -> rawbridge_msdata::io::Result<Self> {
        let identities = file
            .index()
            .iter()
            .enumerate()
            .map(|(index, e)| {
                Ok(SpectrumIdentity {
                    index,
                    id: format!(
                        "frame={} scan={} frameType={}",
                        e.frame,
                        e.scan,
                        file.frame(e.frame)?.frame_type as i32
                    ),
                    spot_id: String::new(),
                    source_file_position: -1,
                })
            })
            .collect::<rawbridge_msdata::io::Result<_>>()?;
        let mut base = SpectrumListBase::default();
        base.set_data_processing_ptr(Some(dp));
        Ok(SpectrumListUimf {
            scan_window: file.scan_range()?,
            file,
            default_ic,
            base,
            identities,
        })
    }

    /// The indices of each frame's scans, and the id `frame=N frameType=T`.
    pub(crate) fn frames(&self) -> Vec<(std::ops::Range<usize>, String)> {
        let mut end = 0;
        let index = self.file.index();
        index
            .chunk_by(|a, b| a.frame == b.frame)
            .map(|scans| {
                let start = end;
                end += scans.len();
                // `new` found the type of every frame
                let id = &self.identities[start].id;
                let id = id.replace(&format!(" scan={}", scans[0].scan), "");
                (start..end, id)
            })
            .collect()
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::io::Result<Spectrum> {
        let (Some(identity), Some(entry)) =
            (self.identities.get(index), self.file.index().get(index))
        else {
            return Err(rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_UIMF::spectrum] Bad index: {index}"
            )));
        };
        let frame = self.file.frame(entry.frame)?;
        let mut result = Spectrum {
            identity: identity.clone(),
            ..Default::default()
        };

        let ms_level = frame.frame_type.ms_level();
        result.set(MS_ms_level, ms_level, CVID_Unknown);
        result.set_cv(match frame.frame_type {
            FrameType::Calibration => MS_calibration_spectrum,
            FrameType::Ms1 | FrameType::Prescan => MS_MS1_spectrum,
            FrameType::Ms2 => MS_MSn_spectrum,
        });
        result.set_cv(MS_profile_spectrum);

        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_ic.clone(),
            ..Default::default()
        };
        scan.set(MS_scan_start_time, frame.start_time, UO_minute);
        scan.set(
            MS_ion_mobility_drift_time,
            self.file.drift_time(frame, entry.scan),
            UO_millisecond,
        );
        let (low, high) = self.scan_window;
        scan.scan_windows.push(ScanWindow::new(low, high, MS_m_z));
        result.scan_list.scans.push(scan);

        // pwiz: UIMF always represents DIA data; the middle of the scan window is a placeholder
        // selected ion, for mzXML, and CID is assumed.
        if ms_level > 1 {
            let mut precursor = Precursor::default();
            precursor
                .selected_ions
                .push(SelectedIon::new((low + high) / 2.0));
            precursor.activation.set_cv(MS_CID);
            result.precursors.push(precursor);
        }

        if detail_level < DetailLevel::FullMetadata {
            return Ok(result);
        }
        let (mz, intensity) = self.file.scan(entry)?;
        result
            .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;
        Ok(result)
    }
}

impl SpectrumList for SpectrumListUimf {
    fn size(&self) -> usize {
        self.identities.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.identities.get(index).ok_or_else(|| {
            Error::Runtime(format!(
                "[SpectrumList_UIMF::spectrumIdentity] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        let field = |name| id::value(id, name).ok()?.parse::<i32>().ok();
        field("frame")
            .zip(field("scan"))
            .and_then(|key| {
                self.file
                    .index()
                    .binary_search_by_key(&key, |e| (e.frame, e.scan))
                    .ok()
            })
            .filter(|&i| self.identities[i].id == id)
            .unwrap_or_else(|| {
                self.base
                    .check_native_id_find_result(self, self.identities.len(), id)
            })
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.spectrum_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.build(index, detail_level)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}
