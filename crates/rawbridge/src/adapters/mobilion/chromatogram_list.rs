// Ported from ProteoWizard pwiz/data/vendor_readers/Mobilion/ChromatogramList_Mobilion.cpp at
// ed8dc8a (Apache-2.0). See NOTICE.

//! `ChromatogramList_Mobilion`: the TIC, one point per frame.

use crate::adapters::mobilion::data::MbiFile;
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// pwiz `ChromatogramList_Mobilion`.
pub struct ChromatogramListMobilion {
    file: Arc<MbiFile>,
    identity: ChromatogramIdentity,
    dp: DataProcessingPtr,
}

impl ChromatogramListMobilion {
    pub(crate) fn new(file: Arc<MbiFile>, dp: DataProcessingPtr) -> Self {
        ChromatogramListMobilion {
            file,
            identity: ChromatogramIdentity {
                index: 0,
                id: "TIC".into(),
                source_file_position: -1,
            },
            dp,
        }
    }
}

impl ChromatogramList for ChromatogramListMobilion {
    fn size(&self) -> usize {
        1
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        if index != 0 {
            return Err(Error::Runtime(format!(
                "[ChromatogramList_Mobilion::chromatogramIdentity()] Bad index: {index}"
            )));
        }
        Ok(&self.identity)
    }

    fn find(&self, id: &str) -> usize {
        usize::from(id != self.identity.id)
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.chromatogram_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        let mut result = Chromatogram {
            identity: self.chromatogram_identity(index)?.clone(),
            ..Default::default()
        };
        result.set_cv(MS_TIC_chromatogram);
        let frames = self.file.frames();
        result.default_array_length = frames.len();
        if detail_level < DetailLevel::FullData {
            return Ok(Arc::new(result));
        }
        let mut times = Vec::with_capacity(frames.len());
        let mut tic = Vec::with_capacity(frames.len());
        let mut levels = IntegerDataArray::default();
        levels.set(
            MS_non_standard_data_array,
            "ms level",
            UO_dimensionless_unit,
        );
        for (i, frame) in frames.iter().enumerate() {
            let data = self
                .file
                .frame_data(i + 1)
                .map_err(|e| Error::Runtime(e.to_string()))?;
            times.push(frame.start_time);
            tic.push(data.total());
            levels.data.push(i64::from(frame.ms_level()));
        }
        // pwiz labels the times, which are in seconds, as minutes
        result.set_time_intensity_arrays(&times, &tic, UO_minute, MS_number_of_detector_counts)?;
        result.integer_data_array_ptrs.push(Arc::new(levels));
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        Some(self.dp.clone())
    }
}
