//! One spectrum per UIMF frame, for the library. msconvert has no such form: `rawbridge convert` gives
//! one spectrum per scan whatever `--combineIonMobilitySpectra` says.

use super::spectrum_list::SpectrumListUimf;
use rawbridge_msdata::model::*;
use std::ops::Range;
use std::sync::Arc;

/// The scans of each frame put together, in scan order, with the drift time of every point.
pub(crate) struct FramesUimf {
    scans: SpectrumListPtr,
    /// The indices of each frame's scans in `scans`.
    frames: Vec<Range<usize>>,
    identities: Vec<SpectrumIdentity>,
}

impl FramesUimf {
    /// The frames of a UIMF spectrum list; `None` for any other list.
    pub(crate) fn new(scans: SpectrumListPtr) -> Option<Self> {
        let entries = scans.as_any().downcast_ref::<SpectrumListUimf>()?.frames();
        let (frames, ids): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        let identity = |(index, id)| SpectrumIdentity {
            index,
            id,
            ..Default::default()
        };
        Some(FramesUimf {
            scans,
            frames,
            identities: ids.into_iter().enumerate().map(identity).collect(),
        })
    }
}

impl SpectrumList for FramesUimf {
    fn size(&self) -> usize {
        self.frames.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        let bad = || Error::Runtime(format!("[UIMF frames] Bad index: {index}"));
        self.identities.get(index).ok_or_else(bad)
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
        let identity = self.spectrum_identity(index)?.clone();
        let scans = self.frames[index].clone();
        let mut frame = self
            .scans
            .spectrum_with_detail(scans.start, DetailLevel::FastMetadata)?;
        let result = Arc::make_mut(&mut frame);
        result.identity = identity;
        for scan in &mut result.scan_list.scans {
            let is_drift_time = |p: &CVParam| p.cvid == MS_ion_mobility_drift_time;
            scan.params.cv_params.retain(|p| !is_drift_time(p));
        }
        if detail_level < DetailLevel::FullData {
            return Ok(frame);
        }
        let (mut mz, mut intensity, mut drift) = (Vec::new(), Vec::new(), Vec::new());
        for i in scans {
            let scan = self.scans.spectrum(i, true)?;
            let time = scan.scan_list.scans.first();
            let time = time.and_then(|s| s.params.cv_param_ref(MS_ion_mobility_drift_time));
            let time: f64 = time
                .ok_or_else(|| Error::Runtime(format!("{} has no drift time", scan.id())))?
                .value_as()?;
            if let (Some(x), Some(y)) = (scan.get_mz_array(), scan.get_intensity_array()) {
                mz.extend_from_slice(&x.data);
                intensity.extend_from_slice(&y.data);
                drift.resize(mz.len(), time);
            }
        }
        result.set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)?;
        let mut mobility = BinaryDataArray::default();
        mobility.set(MS_raw_ion_mobility_array, "", UO_millisecond);
        mobility.data = drift;
        result.binary_data_array_ptrs.push(Arc::new(mobility));
        Ok(frame)
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.scans.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.scans.warn_once(msg);
    }
}
