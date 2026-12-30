// Ported from ProteoWizard pwiz/data/vendor_readers/ABI/ChromatogramList_ABI.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The vendor-API answers (getTIC, getBPC, getSRM, getSIC,
// getADCTrace) come from crate::adapters::sciex::wiff.

//! `ChromatogramList_ABI`.

use crate::adapters::sciex::detail::translate_polarity;
use crate::adapters::sciex::wiff::{Layout, Sample, WiffFile};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::{format_g_msvc, lexical_cast_string};
use rawbridge_msdata::model::*;
use std::sync::Arc;

struct IndexEntry {
    identity: ChromatogramIdentity,
    chromatogram_type: CVID,
    /// SRM experiment (0-based; 0 otherwise).
    experiment: usize,
    /// SRM transition within its experiment, or ADC channel.
    transition: usize,
}

/// pwiz `ChromatogramList_ABI`.
pub struct ChromatogramListABI {
    wiff: Arc<WiffFile>,
    config: ReaderConfig,
    index: Vec<IndexEntry>,
    dp: Option<DataProcessingPtr>,
}

/// `ostream << double` (default precision 6).
fn os(v: f64) -> String {
    format_g_msvc(v, 6)
}

impl ChromatogramListABI {
    /// `ChromatogramList_ABI` + `createIndex` of the run `wiff` was opened for.
    pub(crate) fn new(wiff: Arc<WiffFile>, config: ReaderConfig) -> Self {
        let mut index = Vec::new();
        let mut push = |id: String, t: CVID, experiment: usize, transition: usize| {
            let n = index.len();
            index.push(IndexEntry {
                identity: ChromatogramIdentity {
                    index: n,
                    id,
                    source_file_position: -1,
                },
                chromatogram_type: t,
                experiment,
                transition,
            });
        };
        push("TIC".into(), MS_TIC_chromatogram, 0, 0);
        // wiff2 (refused at read) has no BPC.
        push("BPC".into(), MS_basepeak_chromatogram, 0, 0);

        let s = &wiff.sample;
        // Experiment by experiment, transitions numbered within each (MTBLS14720 e11.wiff:
        // "experiment=2 transition=1" after experiment 1's 78).
        for (e, exp) in wiff.experiments.iter().enumerate() {
            let polarity = translate_polarity(exp.polarity);
            let prefix = if polarity == MS_negative_scan {
                "- "
            } else {
                ""
            };
            for (i, target) in exp.targets.iter().enumerate() {
                let mut id = format!(
                    "{prefix}SRM SIC Q1={} Q3={} sample={} period=1 experiment={} transition={i}",
                    os(target.q1),
                    os(target.q3),
                    s.number,
                    exp.number
                );
                if target.end_time > 0.0 {
                    id.push_str(&format!(
                        " start={} end={}",
                        os(target.start_time),
                        os(target.end_time)
                    ));
                }
                if target.collision_energy > 0.0 {
                    id.push_str(&format!(" ce={}", os(target.collision_energy)));
                }
                if !target.compound_id.is_empty() {
                    id.push_str(&format!(" name={}", target.compound_id));
                }
                push(id, MS_SRM_chromatogram, e, i);
            }
        }
        // No SIM experiments (refused at read).

        for (i, trace) in s.adc.iter().enumerate() {
            let lower = trace.name.to_lowercase();
            if !lower.contains("pressure") && !lower.contains("flow") {
                continue;
            }
            let mut name = trace.name.replace("AAO Companion App. -", "");
            name = name.trim().to_string();
            name.push_str(&format!(" (channel {})", i + 1));
            let t = if name.to_lowercase().contains("pressure") {
                MS_pressure_chromatogram
            } else {
                MS_flow_rate_chromatogram
            };
            push(name, t, 0, i);
        }
        // No TWC: DAD data are left out with a warning when the sample is opened.

        ChromatogramListABI {
            wiff,
            config,
            index,
            dp: None,
        }
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.dp = Some(dp);
    }

    /// The unit the file states for the pressure or flow trace at `index`, empty when it states
    /// none; `None` for the other chromatograms. msconvert calls every pressure pascal and every
    /// flow microliters per minute.
    pub(crate) fn stated_unit(&self, index: usize) -> Option<&str> {
        let entry = self.index.get(index)?;
        let trace = [MS_pressure_chromatogram, MS_flow_rate_chromatogram]
            .contains(&entry.chromatogram_type)
            .then(|| self.sample().adc.get(entry.transition))??;
        Some(trace.unit.as_deref().unwrap_or_default())
    }

    fn sample(&self) -> &Sample {
        &self.wiff.sample
    }

    /// The full-file TIC (`bpc` false) or BPC: per experiment `getTIC` / `getBPC` merged by
    /// time. MRM cycles store no base peak; the BPC is the largest transition value of the cycle
    /// (observed on both fixtures). Experiments other than MS are left out with
    /// globalChromatogramsAreMs1Only (pwiz reference PressureTrace1-...-globalChromatogramsAreMs1Only).
    fn global(&self, bpc: bool) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>, Vec<i64>)> {
        let s = self.sample();
        if let Some(swath) = &self.wiff.swath {
            if self.config.global_chromatograms_are_ms1_only {
                return Err(rawbridge_msdata::io::Error::Unsupported(
                    "[ChromatogramList_ABI] globalChromatogramsAreMs1Only on SWATH data is not verified".into(),
                ));
            }
            // Every index record, with or without data (T24_WT_1_cj.wiff: 92598 points); the
            // BPC is the record's stored base peak intensity (records without data: see
            // `Swath::base_peak_from_data`).
            let n_exp = swath.experiments.len();
            let mut order: Vec<usize> = (0..s.index.len()).collect();
            order.sort_by(|&a, &b| s.index[a].time_ms.total_cmp(&s.index[b].time_ms));
            return Ok((
                order
                    .iter()
                    .map(|&i| s.index[i].time_ms / 60000.0)
                    .collect(),
                order
                    .iter()
                    .map(|&i| {
                        let r = &s.index[i];
                        if !bpc {
                            r.tic
                        } else if r.byte_len == 0 && swath.base_peak_from_data(s, i) {
                            0.0
                        } else {
                            r.base_peak_intensity
                        }
                    })
                    .collect(),
                order
                    .iter()
                    .map(|&i| i64::from(swath.experiments[i % n_exp].ms_level))
                    .collect(),
            ));
        }
        if self.config.global_chromatograms_are_ms1_only {
            if self
                .wiff
                .experiments
                .iter()
                .any(|e| e.product_ion.as_ref().is_some_and(|p| p.ms_level == 1))
            {
                return Err(rawbridge_msdata::io::Error::Unsupported(
                    "[ChromatogramList_ABI] globalChromatogramsAreMs1Only on Q1, EMS or ER scans is not verified".into(),
                ));
            }
            // No MS1 experiment: MRM, product, precursor ion or neutral loss scans.
            return Ok((Vec::new(), Vec::new(), Vec::new()));
        }
        let times: Vec<f64> = s.index.iter().map(|r| r.time_ms / 60000.0).collect();
        let is_epi = |i: usize| {
            self.wiff
                .experiments
                .get(self.wiff.place(i).1)
                .is_some_and(|e| e.product_ion.is_some())
        };
        let values: Vec<f64> = if bpc {
            // MRM records: the largest transition value; EPI records: the scan's largest
            // intensity (PXD009850: 608 of 608), 0 without data.
            let rows = self.wiff.rows(s)?;
            let mut v = Vec::with_capacity(rows.len());
            for (i, row) in rows.iter().enumerate() {
                v.push(if is_epi(i) {
                    if s.index[i].byte_len == 0 {
                        0.0
                    } else {
                        self.wiff.grid(s, i, false)?.base_peak.map_or(0.0, |b| b.0)
                    }
                } else {
                    f64::from(row.iter().copied().fold(0.0f32, f32::max))
                });
            }
            v
        } else {
            s.index.iter().map(|r| r.tic).collect()
        };
        // multimap by time: a stable sort; MRM experiments report MS level 1, grid scans
        // theirs (Q1 1, product ion and EPI 2).
        let mut order: Vec<usize> = (0..times.len()).collect();
        order.sort_by(|&a, &b| times[a].total_cmp(&times[b]));
        Ok((
            order.iter().map(|&i| times[i]).collect(),
            order.iter().map(|&i| values[i]).collect(),
            order
                .iter()
                .map(|&i| {
                    self.wiff
                        .experiments
                        .get(self.wiff.place(i).1)
                        .and_then(|e| e.product_ion.as_ref())
                        .map_or(1, |p| i64::from(p.ms_level))
                })
                .collect(),
        ))
    }

    /// `getSIC(transition, ignoreScheduledLimits=true)` of experiment `e`: its records (every
    /// `experiments`-th from record `e`).
    fn sic(
        &self,
        e: usize,
        transition: usize,
    ) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let s = self.sample();
        let rows = self.wiff.rows(s)?;
        let n_exp = self.wiff.experiments.len();
        let exp = &self.wiff.experiments[e];
        let mine = s.index.iter().zip(rows).enumerate().skip(e).step_by(n_exp);
        if s.windows_from_method.get(e) == Some(&true) {
            // Scheduled MRM without stored windows: from the first to the last record that meets
            // the method's window or holds counts. A transition without any count starts at the
            // run's first record, as if its first count were there (ZEN7845394: 3 of 434
            // transitions, PXD005017: 1 of 740).
            // pwiz leaves out a record at time 0 (MTBLS14273: experiment 1's first record, in both
            // transitions with counts there; the TIC keeps it).
            let records: Vec<(f64, f64, bool)> = mine
                .filter(|(_, (r, _))| r.time_ms > 0.0)
                .map(|(i, (r, row))| {
                    (
                        r.time_ms / 60000.0,
                        f64::from(row[transition]),
                        s.scheduled_active(e, transition, i, n_exp),
                    )
                })
                .collect();
            let counts = |p: &(f64, f64, bool)| p.1 != 0.0;
            let kept = |p: &(f64, f64, bool)| p.2 || counts(p);
            let first = if records.iter().any(counts) {
                records.iter().position(kept)
            } else {
                Some(0)
            };
            let last = records.iter().rposition(kept).unwrap_or(0);
            return Ok(records
                .get(first.unwrap_or(0)..=last)
                .unwrap_or(&[])
                .iter()
                .map(|p| (p.0, p.1))
                .unzip());
        }
        if exp.scheduled {
            // Scheduled MRM: the records whose span meets the transition's stored window
            // (MTBLS6084, MTBLS14720; see `Sample::scheduled_active`).
            return Ok(mine
                .filter(|&(i, _)| s.scheduled_active(e, transition, i, n_exp))
                .map(|(_, (r, row))| (r.time_ms / 60000.0, f64::from(row[transition])))
                .unzip());
        }
        let all: Vec<(f64, f64)> = mine
            .map(|(_, (r, row))| (r.time_ms / 60000.0, f64::from(row[transition])))
            .collect();
        let kept: &[(f64, f64)] = match self.wiff.layout {
            // Every cycle (pwiz-sciex-pressuretrace-srm, 33 transitions).
            Layout::MassRangeEx => &all,
            // The MassRange layout drops the zero cycles before the first non-zero value; a
            // series that starts non-zero instead drops the zero cycles after its last non-zero
            // value (pwiz-sciex-enolase-srm: 60 transitions, 2 of the second kind).
            Layout::MassRange => {
                // A transition without any count has an empty chromatogram (pwiz-sciex-enolase-srm
                // with one transition's counts zeroed).
                let Some(first) = all.iter().position(|p| p.1 != 0.0) else {
                    return Ok((Vec::new(), Vec::new()));
                };
                if first > 0 {
                    &all[first..]
                } else {
                    let last = all.iter().rposition(|p| p.1 != 0.0).expect("first exists");
                    &all[..=last]
                }
            }
        };
        Ok(kept.iter().copied().unzip())
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::io::Result<Chromatogram> {
        let ie = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[ChromatogramList_ABI::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram {
            identity: ie.identity.clone(),
            ..Default::default()
        };
        result.set_cv(ie.chromatogram_type);
        let get_binary_data = detail_level == DetailLevel::FullData;
        let model = |e: rawbridge_msdata::model::Error| rawbridge_msdata::io::Error::Model(e);

        match ie.chromatogram_type {
            t if t == MS_TIC_chromatogram || t == MS_basepeak_chromatogram => {
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(result);
                }
                let (times, values, levels) = self.global(t == MS_basepeak_chromatogram)?;
                result
                    .set_time_intensity_arrays(&[], &[], UO_minute, MS_number_of_detector_counts)
                    .map_err(model)?;
                if get_binary_data {
                    result
                        .set_time_intensity_arrays(
                            &times,
                            &values,
                            UO_minute,
                            MS_number_of_detector_counts,
                        )
                        .map_err(model)?;
                    let mut ms_level = IntegerDataArray::default();
                    ms_level.set(
                        MS_non_standard_data_array,
                        "ms level",
                        UO_dimensionless_unit,
                    );
                    ms_level.data = levels;
                    result.integer_data_array_ptrs.push(Arc::new(ms_level));
                }
                result.default_array_length = times.len();
            }
            t if t == MS_SRM_chromatogram => {
                let exp = &self.wiff.experiments[ie.experiment];
                let target = &exp.targets[ie.transition];
                result.params.user_params.push(UserParam::new(
                    "MS_dwell_time",
                    lexical_cast_string(&(target.dwell_time / 1000.0)),
                    "xs:float",
                    CVID_Unknown,
                ));
                result.precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    target.q1,
                    MS_m_z,
                );
                result.precursor.activation.set_cv(MS_CID);
                result.precursor.activation.set(
                    MS_collision_energy,
                    target.collision_energy,
                    UO_electronvolt,
                );
                result.product.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    target.q3,
                    MS_m_z,
                );
                let polarity = translate_polarity(exp.polarity);
                if polarity != CVID_Unknown {
                    result.set_cv(polarity);
                }
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(result);
                }
                result
                    .set_time_intensity_arrays(&[], &[], UO_minute, MS_number_of_detector_counts)
                    .map_err(model)?;
                let (times, intensities) = self.sic(ie.experiment, ie.transition)?;
                if get_binary_data {
                    result
                        .set_time_intensity_arrays(
                            &times,
                            &intensities,
                            UO_minute,
                            MS_number_of_detector_counts,
                        )
                        .map_err(model)?;
                }
                result.default_array_length = times.len();
            }
            t if t == MS_pressure_chromatogram || t == MS_flow_rate_chromatogram => {
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(result);
                }
                let trace = &self.sample().adc[ie.transition];
                let units = if t == MS_pressure_chromatogram {
                    UO_pascal
                } else {
                    UO_microliters_per_minute
                };
                let x: Vec<f64> = (0..trace.values.len())
                    .map(|i| i as f64 / trace.rate_hz / 60.0)
                    .collect();
                if get_binary_data {
                    result
                        .set_time_intensity_arrays(&x, &trace.values, UO_minute, units)
                        .map_err(model)?;
                } else {
                    result
                        .set_time_intensity_arrays(&[], &[], UO_minute, units)
                        .map_err(model)?;
                    result.default_array_length = x.len();
                }
            }
            other => {
                return Err(rawbridge_msdata::io::Error::Malformed(format!(
                    "[ChromatogramList_ABI] unexpected chromatogram type {other:?}"
                )));
            }
        }
        Ok(result)
    }
}

impl ChromatogramList for ChromatogramListABI {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            Error::Runtime(format!(
                "[ChromatogramList_ABI::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        // pwiz idToIndexMap_: a later duplicate id overwrites an earlier one.
        self.index
            .iter()
            .rev()
            .find(|e| e.identity.id == id)
            .map(|e| e.identity.index)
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
