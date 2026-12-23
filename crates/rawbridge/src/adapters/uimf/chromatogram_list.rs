// Ported from ProteoWizard pwiz/data/vendor_readers/UIMF/ChromatogramList_UIMF.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `ChromatogramList_UIMF`: the TIC, one point per frame.

use crate::adapters::uimf::data::UimfFile;
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// pwiz `ChromatogramList_UIMF`.
pub struct ChromatogramListUimf {
    file: Arc<UimfFile>,
    identity: ChromatogramIdentity,
    dp: DataProcessingPtr,
}

impl ChromatogramListUimf {
    pub(crate) fn new(file: Arc<UimfFile>, dp: DataProcessingPtr) -> Self {
        ChromatogramListUimf {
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

impl ChromatogramList for ChromatogramListUimf {
    fn size(&self) -> usize {
        1
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        if index != 0 {
            return Err(Error::Runtime(format!(
                "[ChromatogramList_UIMF::chromatogramIdentity()] Bad index: {index}"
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
        if detail_level == DetailLevel::FullData {
            let (times, tic): (Vec<f64>, Vec<f64>) = self.file.tic().iter().copied().unzip();
            result.set_time_intensity_arrays(
                &times,
                &tic,
                UO_minute,
                MS_number_of_detector_counts,
            )?;
        } else if detail_level == DetailLevel::FullMetadata {
            result.default_array_length = self.file.tic().len();
        }
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        Some(self.dp.clone())
    }
}
