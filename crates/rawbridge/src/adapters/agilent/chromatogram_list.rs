// Ported from ProteoWizard pwiz/data/vendor_readers/Agilent/ChromatogramList_Agilent.cpp and
// ChromatogramList_Agilent.hpp at ed8dc8a (Apache-2.0). See NOTICE. The vendor-API calls are
// answered by crate::adapters::agilent::data.

//! `ChromatogramList_Agilent`.

use crate::adapters::agilent::data::MassHunterData;
use crate::adapters::agilent::detail::*;
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
enum Source {
    Tic,
    Transition(usize),
    Signal(usize),
}

/// pwiz `ChromatogramList_Agilent::IndexEntry`.
#[derive(Clone, Debug)]
struct IndexEntry {
    identity: ChromatogramIdentity,
    chromatogram_type: CVID,
    source: Source,
}

/// pwiz `ChromatogramList_Agilent`.
pub struct ChromatogramListAgilent {
    data: Arc<MassHunterData>,
    config: ReaderConfig,
    base: ChromatogramListBase,
    index: Vec<IndexEntry>,
    id_map: HashMap<String, usize>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

impl ChromatogramListAgilent {
    pub(crate) fn new(data: Arc<MassHunterData>, config: ReaderConfig) -> Self {
        let mut list = ChromatogramListAgilent {
            data,
            config,
            base: ChromatogramListBase::default(),
            index: Vec::new(),
            id_map: HashMap::new(),
        };
        list.create_index();
        list
    }

    /// The values and unit of a device signal as the file has them: MHDAC scales pressures and
    /// flows, and the unit msconvert writes is not always that of its values.
    pub(crate) fn recorded(&self, index: usize) -> Option<(Vec<f64>, String)> {
        let Source::Signal(k) = self.index.get(index)?.source else {
            return None;
        };
        let signal = &self.data.signals[k];
        Some((signal.values.clone(), signal.stored_unit.clone()))
    }

    /// Whether chromatogram `index` is a transition without a known collision energy, for which
    /// msconvert writes 0.
    pub(crate) fn energy_unknown(&self, index: usize) -> bool {
        matches!(self.index.get(index), Some(IndexEntry { source: Source::Transition(k), .. })
            if self.data.transitions[*k].energy_unknown)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.dp = Some(dp);
    }

    fn push(&mut self, id: String, chromatogram_type: CVID, source: Source) {
        let index = self.index.len();
        self.id_map.insert(id.clone(), index);
        self.index.push(IndexEntry {
            identity: ChromatogramIdentity {
                index,
                id,
                ..Default::default()
            },
            chromatogram_type,
            source,
        });
    }

    /// pwiz `createIndex`.
    fn create_index(&mut self) {
        // support file-level TIC for all file types
        self.push("TIC".into(), MS_TIC_chromatogram, Source::Tic);

        let data = self.data.clone();
        for (k, t) in data.transitions.iter().enumerate() {
            let polarity = ChromatogramListBase::polarity_string_for_filter(
                if t.polarity == IonPolarity::Negative {
                    MS_negative_scan
                } else {
                    MS_positive_scan
                },
            );
            if t.sim {
                let id = format!(
                    "{polarity}SIM SIC Q1={} start={} end={}",
                    nosci9(t.q1),
                    nosci9(t.start),
                    nosci9(t.end)
                );
                self.push(id, MS_SIM_chromatogram, Source::Transition(k));
                continue;
            }
            let id = format!(
                "{polarity}SRM SIC Q1={} Q3={} start={} end={}",
                nosci9(t.q1),
                nosci9(t.q3),
                nosci9(t.start),
                nosci9(t.end)
            );
            self.push(id, MS_SRM_chromatogram, Source::Transition(k));
        }

        for (k, s) in data.signals.iter().enumerate() {
            // DAD detector signals only (others fail closed in MassHunterData::open)
            self.push(s.id.clone(), s.kind, Source::Signal(k));
        }
    }

    /// `getTicTimes(onlyMs1)`, `getTicIntensities(onlyMs1)` and the MS levels of those scans.
    fn tic(&self, only_ms1: bool) -> (Vec<f64>, Vec<f64>, Vec<i64>) {
        let mut t = Vec::new();
        let mut v = Vec::new();
        let mut l = Vec::new();
        if let Some(ims) = &self.data.ims {
            // MIDAC: one TIC point per frame
            for f in &ims.frames {
                if only_ms1 && f.ms_level != 1 {
                    continue;
                }
                t.push(f.rt_min);
                v.push(f64::from(f.tic as f32));
                // the scan records pwiz asks for the levels report MS1 for every frame, high-energy
                // ones included (ImsSynthAllIons.d: 97 ones); MS1-only keeps the 49 low-energy
                // frames, as pwiz's ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML
                l.push(1);
            }
            return (t, v, l);
        }
        for row in &self.data.rows {
            if only_ms1 && row.rec.ms_level != 1 {
                continue;
            }
            t.push(row.rec.scan_time_min);
            v.push(f64::from((row.rec.tic * row.chrom_scale) as f32));
            l.push(i64::from(row.rec.ms_level));
        }
        (t, v, l)
    }
}

impl ChromatogramList for ChromatogramListAgilent {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Agilent::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        self.id_map.get(id).copied().unwrap_or(self.index.len())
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
        let ci = self.index.get(index).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Agilent::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram::default();
        result.identity.index = ci.identity.index;
        result.identity.id = ci.identity.id.clone();
        result.set_cv(ci.chromatogram_type);
        let get_binary_data = detail_level == DetailLevel::FullData;

        match ci.source {
            Source::Tic => {
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                let only_ms1 = self.config.global_chromatograms_are_ms1_only;
                let (t, v, levels) = self.tic(only_ms1);
                if get_binary_data {
                    result.set_time_intensity_arrays(
                        &t,
                        &v,
                        UO_minute,
                        MS_number_of_detector_counts,
                    )?;
                    let mut ms_level_array = IntegerDataArray::default();
                    ms_level_array.set(
                        MS_non_standard_data_array,
                        "ms level",
                        UO_dimensionless_unit,
                    );
                    ms_level_array.data = levels;
                    result
                        .integer_data_array_ptrs
                        .push(Arc::new(ms_level_array));
                    result.default_array_length = t.len();
                } else {
                    result.default_array_length = t.len();
                }
            }
            Source::Transition(k) => {
                let t = &self.data.transitions[k];
                result.set_cv(translate_as_polarity_type(t.polarity));
                result
                    .precursor
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, t.q1, MS_m_z);
                if !t.sim {
                    result.precursor.activation.set_cv(MS_CID);
                    result
                        .precursor
                        .activation
                        .set_value(MS_collision_energy, t.collision_energy);
                    result.product.isolation_window.set(
                        MS_isolation_window_target_m_z,
                        t.q3,
                        MS_m_z,
                    );
                }
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                if get_binary_data {
                    let y: Vec<f64> = t.intensities.iter().map(|&v| f64::from(v)).collect();
                    result.set_time_intensity_arrays(
                        &t.times,
                        &y,
                        UO_minute,
                        MS_number_of_detector_counts,
                    )?;
                }
                result.default_array_length = t.times.len();
            }
            Source::Signal(k) => {
                let s = &self.data.signals[k];
                if get_binary_data {
                    let y: Vec<f64> = s.written().collect();
                    result.set_time_intensity_arrays(&s.times, &y, UO_minute, s.unit)?;
                }
                result.default_array_length = s.times.len();
            }
        }
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}
