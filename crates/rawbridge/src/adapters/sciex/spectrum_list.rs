// Ported from ProteoWizard pwiz/data/vendor_readers/ABI/SpectrumList_ABI.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. Only the MRM path (`srmAsSpectra`) and the TOF path (SWATH and
// data-dependent) of the verified acquisitions are reachable: crate::adapters::sciex::wiff refuses every other experiment type when the
// file is opened.

//! `SpectrumList_ABI`.

use crate::adapters::sciex::detail::{
    ExperimentType, translate_as_spectrum_type, translate_polarity,
};
use crate::adapters::sciex::wiff::{GridScan, Sample, WiffFile};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::sync::Arc;

struct IndexEntry {
    identity: SpectrumIdentity,
    /// 0-based index record (cycle - 1 for MRM).
    record: usize,
    /// SWATH: the decoder's spectrum index of the record.
    decoder_index: u64,
}

/// pwiz `SpectrumList_ABI`.
pub struct SpectrumListABI {
    wiff: Arc<WiffFile>,
    sample: usize,
    config: ReaderConfig,
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    index: Vec<IndexEntry>,
}

impl SpectrumListABI {
    /// Instrument, software, start time and acquisition type of the sample read from `path`.
    pub(crate) fn run_info(&self, path: &std::path::Path) -> rawbridge_core::RunInfo {
        self.wiff.run_info(path, self.sample)
    }

    /// Scans with data of an incomplete last cycle, which are no spectra of the run, as in pwiz.
    pub(crate) fn cut_cycle_scans(&self) -> usize {
        self.sample().cut_cycle_scans
    }

    /// `SpectrumList_ABI` + `createIndex`. `sample` is the 0-based position of the run `wiff` was opened
    /// for.
    pub(crate) fn new(
        wiff: Arc<WiffFile>,
        sample: usize,
        config: ReaderConfig,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut list = SpectrumListABI {
            wiff,
            sample,
            config,
            default_ic: None,
            base: SpectrumListBase::default(),
            index: Vec::new(),
        };
        list.create_index()?;
        Ok(list)
    }

    fn sample(&self) -> &Sample {
        &self.wiff.sample
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    pub(crate) fn set_default_instrument_configuration(
        &mut self,
        ic: Option<InstrumentConfigurationPtr>,
    ) {
        self.default_ic = ic;
    }

    /// pwiz `createIndex`. The only experiment is MRM, so spectra exist only with
    /// `srmAsSpectra`: one per cycle whose base peak (the largest transition value) is above
    /// zero and which has a non-zero value, ordered by time (a stable multimap).
    fn create_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        if self.wiff.swath.is_some() {
            self.create_swath_index();
            return Ok(());
        }
        if self
            .wiff
            .experiments
            .iter()
            .any(|e| e.product_ion.is_some())
        {
            if self.config.srm_as_spectra {
                return Err(rawbridge_msdata::io::Error::Unsupported(
                    "[SpectrumList_ABI] srmAsSpectra on MRM-triggered EPI data is not verified"
                        .into(),
                ));
            }
            self.create_product_ion_index();
            return Ok(());
        }
        if !self.config.srm_as_spectra {
            return Ok(());
        }
        // Scheduled MRM lists every transition in every cycle, as unscheduled MRM does
        // (MTBLS6084 SL_ST_Blank2.wiff: 2800 spectra of 165 points each under pwiz).
        if self.wiff.experiments.len() != 1 {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[SpectrumList_ABI] srmAsSpectra on a method of several MRM experiments is not verified".into(),
            ));
        }
        // srmAsSpectra is verified on positive MRM only (MTBLS6084, the pwiz enolase file).
        if self
            .wiff
            .experiments
            .iter()
            .any(|e| e.polarity == super::detail::Polarity::Negative)
        {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[SpectrumList_ABI] srmAsSpectra on negative-polarity MRM is not verified".into(),
            ));
        }
        let wiff = self.wiff.clone();
        let sample = &wiff.sample;
        let rows = wiff.rows(sample)?;
        let mut by_time: Vec<(f64, usize)> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let bpc = row.iter().copied().fold(0.0f32, f32::max);
            let nonzero = row.iter().filter(|&&v| v != 0.0).count();
            if bpc > 0.0 && nonzero > 0 {
                by_time.push((sample.index[i].time_ms / 60000.0, i));
            }
        }
        by_time.sort_by(|a, b| a.0.total_cmp(&b.0));
        let number = wiff.experiments[0].number;
        for (k, (_, record)) in by_time.into_iter().enumerate() {
            let id = format!(
                "sample={} period=1 cycle={} experiment={number}",
                sample.number,
                record + 1
            );
            self.index.push(IndexEntry {
                identity: SpectrumIdentity {
                    index: k,
                    id,
                    spot_id: String::new(),
                    source_file_position: -1,
                },
                record,
                decoder_index: 0,
            });
        }
        Ok(())
    }

    /// `createIndex` of MRM-triggered EPI: one spectrum per EPI record with data and a non-zero
    /// TIC (records whose grid holds no point are not listed), ordered by time; MRM records give
    /// chromatograms only (PXD009850: 559, 608 and 556 spectra).
    fn create_product_ion_index(&mut self) {
        let wiff = self.wiff.clone();
        let sample = &wiff.sample;
        let mut by_time: Vec<(f64, usize)> = sample
            .index
            .iter()
            .enumerate()
            .filter(|&(i, r)| {
                wiff.experiments[wiff.place(i).1].product_ion.is_some()
                    && r.byte_len > 0
                    && r.tic > 0.0
            })
            .map(|(i, r)| (r.time_ms / 60000.0, i))
            .collect();
        by_time.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (k, (_, record)) in by_time.into_iter().enumerate() {
            let (cycle, experiment) = wiff.place(record);
            let id = format!(
                "sample={} period=1 cycle={} experiment={}",
                sample.number,
                cycle + 1,
                wiff.experiments[experiment].number
            );
            self.index.push(IndexEntry {
                identity: SpectrumIdentity {
                    index: k,
                    id,
                    spot_id: String::new(),
                    source_file_position: -1,
                },
                record,
                decoder_index: 0,
            });
        }
    }

    /// An EPI spectrum: ion-trap MS2 in profile, the grid scan's points, the precursor from
    /// DDERealTimeData with pwiz's isolation offsets, beam-type CID at the method CE.
    fn build_product_ion(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> rawbridge_msdata::io::Result<Spectrum> {
        let ie = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_ABI::spectrum()] Bad index: {index}"
            ))
        })?;
        let exp = &self.wiff.experiments[self.wiff.place(ie.record).1];
        let pi = exp.product_ion.as_ref().expect("an EPI record");
        let sample = self.sample();
        let rec = &sample.index[ie.record];

        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = ie.identity.id.clone();
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan::default();
        let scan_time = rec.time_ms / 60000.0;
        if scan_time > 0.0 {
            scan.set(MS_scan_start_time, scan_time, UO_minute);
        }
        scan.set(MS_preset_scan_configuration, exp.number, CVID_Unknown);
        scan.instrument_configuration_ptr = self.default_ic.clone();
        result.set(MS_ms_level, pi.ms_level, CVID_Unknown);
        result.set_cv(translate_as_spectrum_type(match pi.scan {
            GridScan::PrecursorIon => ExperimentType::Precursor,
            GridScan::NeutralLoss => ExperimentType::NeutralGainOrLoss,
            GridScan::Survey => ExperimentType::MS,
            GridScan::Other if pi.ms_level == 1 => ExperimentType::MS,
            GridScan::Other => ExperimentType::Product,
        }));
        result.set_cv(translate_polarity(exp.polarity));
        if ms_levels_to_centroid(pi.ms_level) {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[SpectrumList_ABI] vendor centroiding of ion-trap and quadrupole scans is not verified"
                    .into(),
            ));
        }
        result.set_cv(MS_profile_spectrum);
        scan.scan_windows
            .push(ScanWindow::new(pi.scan_window.0, pi.scan_window.1, MS_m_z));

        match (pi.scan, pi.fixed_precursor) {
            // Precursor ion scan (MTBLS143 SGN): the fixed product ion as a product's
            // isolation window target, no precursor.
            (GridScan::PrecursorIon, Some(product)) => {
                let mut p = Product::default();
                p.isolation_window
                    .set(MS_isolation_window_target_m_z, product, MS_m_z);
                if let Some(offset) = pi.isolation_offset {
                    p.isolation_window
                        .set(MS_isolation_window_lower_offset, offset, MS_m_z);
                    p.isolation_window
                        .set(MS_isolation_window_upper_offset, offset, MS_m_z);
                }
                result.products.push(p);
            }
            // Neutral loss scan: the loss as a selected ion m/z, beam-type CID, no collision
            // energy or isolation window.
            (GridScan::NeutralLoss, Some(loss)) => {
                let mut precursor = Precursor::default();
                let mut ion = SelectedIon::default();
                ion.set(MS_selected_ion_m_z, loss, MS_m_z);
                precursor.selected_ions.push(ion);
                precursor
                    .activation
                    .set_cv(MS_beam_type_collision_induced_dissociation);
                result.precursors.push(precursor);
            }
            (GridScan::PrecursorIon | GridScan::NeutralLoss, None) => {
                return Err(rawbridge_msdata::io::Error::Malformed(format!(
                    "experiment {}: a precursor ion or neutral loss scan without its m/z",
                    exp.number
                )));
            }
            (GridScan::Survey, _) => {}
            // Product ion and EPI scans: the precursor (fixed, or DDERealTimeData's),
            // isolation by the Q1 resolution setting, beam-type CID at the
            // method CE.
            (GridScan::Other, fixed) => {
                let target = if pi.data_dependent {
                    Some(self.wiff.product_ion_precursor(sample, ie.record)?)
                } else {
                    fixed
                };
                if let Some(target) = target {
                    let mut precursor = Precursor::default();
                    precursor
                        .isolation_window
                        .set(MS_isolation_window_target_m_z, target, MS_m_z);
                    if let Some(offset) = pi.isolation_offset {
                        precursor.isolation_window.set(
                            MS_isolation_window_lower_offset,
                            offset,
                            MS_m_z,
                        );
                        precursor.isolation_window.set(
                            MS_isolation_window_upper_offset,
                            offset,
                            MS_m_z,
                        );
                    }
                    let mut ion = SelectedIon::default();
                    ion.set(MS_selected_ion_m_z, target, MS_m_z);
                    if pi.data_dependent
                        && let Some(z) = self.wiff.product_ion_charge(sample, ie.record)
                    {
                        ion.set(MS_charge_state, z, CVID_Unknown);
                    }
                    precursor.selected_ions.push(ion);
                    precursor
                        .activation
                        .set_cv(MS_beam_type_collision_induced_dissociation);
                    if let Some(ce) = pi.collision_energy {
                        precursor
                            .activation
                            .set(MS_collision_energy, ce, UO_electronvolt);
                    }
                    result.precursors.push(precursor);
                }
            }
        }
        result.scan_list.scans.push(scan);
        if detail_level == DetailLevel::InstantMetadata {
            return Ok(result);
        }
        let grid = self.wiff.grid(sample, ie.record, self.config.beyond_pwiz)?;
        // Base peak: the largest point (count x scale, as f64) and its m/z; TIC: the record's.
        if let Some((y, x)) = grid.base_peak {
            result.set(MS_base_peak_intensity, y, MS_number_of_detector_counts);
            result.set(MS_base_peak_m_z, x, MS_m_z);
        }
        result.set(MS_total_ion_current, rec.tic, MS_number_of_detector_counts);
        if detail_level == DetailLevel::FullData {
            result
                .set_mz_intensity_arrays(&grid.mz, &grid.intensity, MS_number_of_detector_counts)
                .map_err(rawbridge_msdata::io::Error::Model)?;
        }
        result.default_array_length = grid.mz.len();
        Ok(result)
    }

    /// `createIndex` of a SWATH file: one spectrum per index record that holds data, ordered by
    /// time (a stable multimap), as the oracle lists them (T24_WT_1_cj.wiff: records without
    /// data, whose TIC is 0, are not listed).
    fn create_swath_index(&mut self) {
        let wiff = self.wiff.clone();
        let Some(swath) = &wiff.swath else {
            return;
        };
        let n_exp = swath.experiments.len();
        let sample = &wiff.sample;
        let mut by_time: Vec<(f64, usize, u64)> = Vec::new();
        let mut rank = 0u64;
        for (i, r) in sample.index.iter().enumerate() {
            if r.byte_len == 0 {
                continue;
            }
            by_time.push((r.time_ms / 60000.0, i, rank));
            rank += 1;
        }
        by_time.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (k, (_, record, decoder_index)) in by_time.into_iter().enumerate() {
            let id = format!(
                "sample={} period=1 cycle={} experiment={}",
                sample.number,
                record / n_exp + 1,
                swath.experiments[record % n_exp].number
            );
            self.index.push(IndexEntry {
                identity: SpectrumIdentity {
                    index: k,
                    id,
                    spot_id: String::new(),
                    source_file_position: -1,
                },
                record,
                decoder_index,
            });
        }
    }

    /// A TOF spectrum of a SWATH or data-dependent method: TOF MS (MS1) or TOF product ion
    /// (MS2), in profile.
    fn build_swath(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> rawbridge_msdata::io::Result<Spectrum> {
        let ie = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_ABI::spectrum()] Bad index: {index}"
            ))
        })?;
        let swath = self.wiff.swath.as_ref().expect("a SWATH file");
        let exp = &swath.experiments[ie.record % swath.experiments.len()];
        let sample = self.sample();
        let rec = &sample.index[ie.record];

        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = ie.identity.id.clone();
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan::default();
        let scan_time = rec.time_ms / 60000.0;
        if scan_time > 0.0 {
            scan.set(MS_scan_start_time, scan_time, UO_minute);
        }
        scan.set(MS_preset_scan_configuration, exp.number, CVID_Unknown);
        scan.instrument_configuration_ptr = self.default_ic.clone();

        let ms_level = exp.ms_level;
        result.set(MS_ms_level, ms_level, CVID_Unknown);
        let experiment_type = if ms_level == 1 {
            ExperimentType::MS
        } else {
            ExperimentType::Product
        };
        result.set_cv(translate_as_spectrum_type(experiment_type));
        result.set_cv(translate_polarity(exp.polarity));
        if ms_levels_to_centroid(ms_level) {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[SpectrumList_ABI] vendor centroiding of TOF spectra is not verified".into(),
            ));
        }
        result.set_cv(MS_profile_spectrum);
        scan.scan_windows.push(ScanWindow::new(
            exp.scan_window.0,
            exp.scan_window.1,
            MS_m_z,
        ));

        if ms_level == 2 && (swath.data_dependent || exp.fixed_precursor.is_some()) {
            // The precursor of this cycle's slot (data-dependent) or of the experiment
            // (PXD002537), isolation by the Q1 resolution, beam-type CID and the method collision
            // energy when it is not rolling (IDA oracle slices).
            let target = match exp.fixed_precursor {
                Some(mz) => mz,
                None => swath.dependent_precursor(sample, ie.record)?,
            };
            let mut precursor = Precursor::default();
            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, target, MS_m_z);
            if let Some(offset) = exp.isolation_offset {
                precursor
                    .isolation_window
                    .set(MS_isolation_window_lower_offset, offset, MS_m_z);
                precursor
                    .isolation_window
                    .set(MS_isolation_window_upper_offset, offset, MS_m_z);
            }
            let mut ion = SelectedIon::default();
            ion.set(MS_selected_ion_m_z, target, MS_m_z);
            precursor.selected_ions.push(ion);
            precursor
                .activation
                .set_cv(MS_beam_type_collision_induced_dissociation);
            if let Some(ce) = exp.collision_energy {
                precursor
                    .activation
                    .set(MS_collision_energy, ce, UO_electronvolt);
            }
            result.precursors.push(precursor);
        } else if let Some((lo, hi)) = exp.isolation {
            let target = (lo + hi) / 2.0;
            let mut precursor = Precursor::default();
            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, target, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_lower_offset, target - lo, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_upper_offset, hi - target, MS_m_z);
            let mut ion = SelectedIon::default();
            ion.set(MS_selected_ion_m_z, target, MS_m_z);
            precursor.selected_ions.push(ion);
            precursor
                .activation
                .set_cv(MS_beam_type_collision_induced_dissociation);
            // None where the method stores 0 or nothing (MTBLS851 edited), as pwiz.
            if let Some(ce) = exp.collision_energy {
                precursor
                    .activation
                    .set(MS_collision_energy, ce, UO_electronvolt);
            }
            result.precursors.push(precursor);
        }
        result.scan_list.scans.push(scan);
        if detail_level == DetailLevel::InstantMetadata {
            return Ok(result);
        }
        let tof = swath.scan(self.sample, ie.decoder_index, ie.record)?;
        // getBasePeakY / getBasePeakX / getTIC: the index record's values (the base peak's m/z
        // calibrated from its stored TDC bin). A record that stores bin 0 has its largest count
        // at the first point, whose m/z pwiz does not always report.
        let bp_mz = if rec.base_peak_x <= 0.0 && !swath.base_peak_from_data(sample, ie.record) {
            tof.bin_0_mz
        } else {
            tof.base_peak_mz
        };
        if rec.base_peak_intensity > 0.0
            && let Some(bp_mz) = bp_mz
        {
            result.set(
                MS_base_peak_intensity,
                rec.base_peak_intensity,
                MS_number_of_detector_counts,
            );
            result.set(MS_base_peak_m_z, bp_mz, MS_m_z);
        }
        result.set(MS_total_ion_current, rec.tic, MS_number_of_detector_counts);
        if detail_level == DetailLevel::FullData {
            result
                .set_mz_intensity_arrays(&tof.mz, &tof.intensity, MS_number_of_detector_counts)
                .map_err(rawbridge_msdata::io::Error::Model)?;
        }
        result.default_array_length = tof.mz.len();
        Ok(result)
    }

    /// pwiz `spectrum(index, DetailLevel, msLevelsToCentroid)`, the vendor-centroiding entry
    /// point. Vendor centroiding of SRM spectra is unverified, so any MS level asked to be
    /// centroided fails closed.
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
        if self.wiff.swath.is_some() {
            return self.build_swath(index, detail_level, ms_levels_to_centroid);
        }
        if self
            .wiff
            .experiments
            .iter()
            .any(|e| e.product_ion.is_some())
        {
            return self.build_product_ion(index, detail_level, ms_levels_to_centroid);
        }
        let ie = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_ABI::spectrum()] Bad index: {index}"
            ))
        })?;
        let sample = self.sample();
        let rows = self.wiff.rows(sample)?;
        let row = &rows[ie.record];
        let rec = &sample.index[ie.record];

        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = ie.identity.id.clone();
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan::default();

        let scan_time = rec.time_ms / 60000.0;
        if scan_time > 0.0 {
            scan.set(MS_scan_start_time, scan_time, UO_minute);
        }
        let exp = &self.wiff.experiments[0];
        scan.set(MS_preset_scan_configuration, exp.number, CVID_Unknown);
        scan.instrument_configuration_ptr = self.default_ic.clone();

        // MRM spectra are MS level 1 (observed on both fixtures).
        let ms_level = 1;
        result.set(MS_ms_level, ms_level, CVID_Unknown);
        let spectrum_type = translate_as_spectrum_type(ExperimentType::MRM);
        result.set_cv(spectrum_type);
        result.set_cv(translate_polarity(exp.polarity));

        // getAcquisitionMassRange of an MRM experiment: 0, 0.
        scan.scan_windows.push(ScanWindow::new(0.0, 0.0, MS_m_z));

        let do_centroid = ms_levels_to_centroid(ms_level);
        if do_centroid {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[SpectrumList_ABI] vendor centroiding of SRM spectra is not verified".into(),
            ));
        }
        // MRM data are not continuous.
        result.set_cv(MS_centroid_spectrum);
        // An MRM spectrum has no precursor information.

        result.scan_list.scans.push(scan);
        if detail_level == DetailLevel::InstantMetadata {
            return Ok(result);
        }
        let get_binary_data = detail_level == DetailLevel::FullData;

        // getBasePeakY / getBasePeakX: the largest value and its transition position.
        let mut base: Option<(usize, f32)> = None;
        for (k, &v) in row.iter().enumerate() {
            if base.is_none_or(|(_, b)| v > b) {
                base = Some((k, v));
            }
        }
        let (bp_x, bp_y) = base.map_or((0.0, 0.0), |(k, v)| (k as f64, f64::from(v)));
        if !self.config.accept_zero_length_spectra && bp_y > 0.0 {
            result.set(MS_base_peak_intensity, bp_y, MS_number_of_detector_counts);
            result.set(MS_base_peak_m_z, bp_x, MS_m_z);
        }
        let sum: f64 = row.iter().map(|&v| f64::from(v)).sum();
        result.set(MS_total_ion_current, sum, MS_number_of_detector_counts);

        if get_binary_data {
            let mz: Vec<f64> = exp.targets.iter().map(|t| t.q3).collect();
            let intensity: Vec<f64> = row.iter().map(|&v| f64::from(v)).collect();
            result
                .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
                .map_err(rawbridge_msdata::io::Error::Model)?;
        }
        result.default_array_length = row.len();
        Ok(result)
    }
}

impl SpectrumList for SpectrumListABI {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            Error::Runtime(format!(
                "[SpectrumList_ABI::spectrumIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        match self.index.iter().find(|e| e.identity.id == id) {
            Some(e) => e.identity.index,
            None => self
                .base
                .check_native_id_find_result(self, self.index.len(), id),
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
