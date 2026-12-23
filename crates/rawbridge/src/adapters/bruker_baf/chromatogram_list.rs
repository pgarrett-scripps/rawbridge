// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/ChromatogramList_Bruker.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. BAF path: TIC and BPC from the vendor API's getTIC/getBPC
// (reconstructed in crate::adapters::bruker_baf::baf: one point per spectrum, retention time against the spectrum's
// TIC or base peak intensity; observed on CsI_Pos_0_G1_000003.d). The traces of
// chromatography-data.sqlite follow, as for TDF and TSF (crate::adapters::bruker::chromatogram_list).

//! `ChromatogramList_Bruker` for BAF.

use crate::adapters::bruker::chromatogram_list::LcTrace;
use crate::adapters::bruker_baf::baf::BafData;
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// pwiz `ChromatogramList_Bruker` (BAF).
pub struct ChromatogramListBrukerBaf {
    data: Arc<BafData>,
    /// TIC, BPC, then the LC traces in order.
    index: Vec<(ChromatogramIdentity, CVID)>,
    lc_traces: Vec<LcTrace>,
    dp: Option<DataProcessingPtr>,
}

impl ChromatogramListBrukerBaf {
    pub(crate) fn new(
        data: Arc<BafData>,
        lc_traces: Vec<LcTrace>,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut entries = vec![
            ("TIC".to_string(), MS_TIC_chromatogram),
            ("BPC".to_string(), MS_basepeak_chromatogram),
        ];
        for t in &lc_traces {
            entries.push((t.description.clone(), t.chromatogram_type()?));
        }
        let index = entries
            .into_iter()
            .enumerate()
            .map(|(i, (id, t))| {
                (
                    ChromatogramIdentity {
                        index: i,
                        id,
                        source_file_position: -1,
                    },
                    t,
                )
            })
            .collect();
        Ok(ChromatogramListBrukerBaf {
            data,
            index,
            lc_traces,
            dp: None,
        })
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.dp = Some(dp);
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::io::Result<Chromatogram> {
        let (identity, chromatogram_type) = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[ChromatogramList_Bruker::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram {
            identity: identity.clone(),
            ..Default::default()
        };
        result.set_cv(*chromatogram_type);
        if detail_level < DetailLevel::FullMetadata {
            return Ok(result);
        }
        let bpc = *chromatogram_type == MS_basepeak_chromatogram;
        // A stored TIC or BPC trace gives the run's own TIC or BPC, as in pwiz.
        if !bpc && *chromatogram_type != MS_TIC_chromatogram {
            self.lc_traces[index - 2].fill(&mut result)?;
            return Ok(result);
        }
        let spectra = &self.data.spectra;
        let times: Vec<f64> = spectra.iter().map(|s| s.retention_time).collect();
        let values: Vec<f64> = spectra
            .iter()
            .map(|s| if bpc { s.bpi } else { s.tic })
            .collect();
        result
            .set_time_intensity_arrays(&times, &values, UO_second, MS_number_of_detector_counts)
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;
        // The times always match the spectrum count here (one point per spectrum).
        let mut levels = IntegerDataArray::default();
        levels.set(
            MS_non_standard_data_array,
            "ms level",
            UO_dimensionless_unit,
        );
        levels.data = spectra.iter().map(|s| i64::from(s.ms_level)).collect();
        result.integer_data_array_ptrs.push(Arc::new(levels));
        Ok(result)
    }
}

impl ChromatogramList for ChromatogramListBrukerBaf {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.0).ok_or_else(|| {
            Error::Runtime(format!(
                "[ChromatogramList_Bruker::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        // pwiz idToIndexMap_: a later duplicate id overwrites an earlier one.
        self.index
            .iter()
            .rev()
            .find(|e| e.0.id == id)
            .map(|e| e.0.index)
            .unwrap_or(self.index.len())
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        let level = if get_binary_data {
            DetailLevel::FullData
        } else {
            DetailLevel::FullMetadata
        };
        self.chromatogram_with_detail(index, level)
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        self.build(index, detail_level)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}
