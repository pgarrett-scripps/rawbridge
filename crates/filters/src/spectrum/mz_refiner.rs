// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_MZRefiner.cpp,
// SpectrumList_MZRefiner.hpp and SpectrumListFactory.cpp (filterCreator_mzRefine,
// unescapeQuotedPath) and pwiz/utility/misc/Filesystem.cpp (expand_pathmask, WIN32 branch)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `mzRefiner`: recalibrates m/z values from peptide identifications.
//!
//! Identifications (mzIdentML or pepXML) passing a score threshold give
//! precursor mass measurement errors; mzRefiner picks a global (median ppm),
//! scan-time-dependent or m/z-dependent shift and applies it to the m/z
//! arrays and m/z metadata of high-resolution spectra (orbitrap, FT-ICR,
//! TOF), and to precursor m/z values whose precursor scan is high resolution.
//! MS2 spectra get a separate shift from matched b/y (or c/z) fragment ions.
//! A row of statistics is appended to `<identfile>.mzRefinement.tsv`.

mod adjust;
mod ident;
mod peptide;
#[cfg(test)]
mod tests;
mod threshold;

use crate::error::{FilterError, Result};
use crate::factory::{
    FilterContext, FilterInfo, IterationListener, IterationStatus, SpectrumFilterEntry,
};
use crate::integer_set::IntegerSet;
use crate::istream::is_space;
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::append_processing_method;
use adjust::{Adjustment, ShiftData};
use peptide::Fragmentation;
use rawbridge_msdata::model::lexical::{format_g_msvc, lexical_cast_string};
use rawbridge_msdata::model::{
    CVParam, InstrumentConfiguration, LexicalCast, MS_MS1_spectrum, MS_base_peak_m_z,
    MS_beam_type_collision_induced_dissociation, MS_collision_induced_dissociation,
    MS_dissociation_method, MS_electron_capture_dissociation, MS_electron_transfer_dissociation,
    MS_fourier_transform_ion_cyclotron_resonance,
    MS_higher_energy_beam_type_collision_induced_dissociation, MS_highest_observed_m_z,
    MS_in_source_collision_induced_dissociation, MS_isolation_window_target_m_z,
    MS_lowest_observed_m_z, MS_m_z_array, MS_m_z_calibration, MS_ms_level, MS_orbitrap,
    MS_peak_list_scans, MS_post_source_decay, MS_retention_time, MS_retention_time_s__OBSOLETE,
    MS_scan_number_s__OBSOLETE, MS_scan_start_time, MS_selected_ion_m_z,
    MS_stored_waveform_inverse_fourier_transform, MS_time_of_flight,
    MS_trap_type_collision_induced_dissociation, MSData, Precursor, Scan, Spectrum,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
    id,
};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use threshold::{CvConditionalFilter, FilterConfig};

/// pwiz `MINIMUM_RESULTS_FOR_GLOBAL_SHIFT`.
const MINIMUM_RESULTS_FOR_GLOBAL_SHIFT: usize = 100;
/// pwiz `MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT`.
const MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT: usize = 500;

/// An identification file: the path as pwiz spells it (Windows
/// `parent\name` from the glob) and the path to open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentPath {
    /// pwiz's string (messages, the "Identification File" userParam).
    pub display: String,
    /// The file to read.
    pub path: PathBuf,
}

/// pwiz `ScanData`: a threshold-passing identification.
#[derive(Clone, Debug, Default)]
struct ScanData {
    shift: ShiftData,
    scan_id: u64,
    native_id: String,
    rank: i32,
    peptide_seq: String,
    peptide_seq_length: usize,
    ms_level: i32,
    score_value: f64,
    charge: i32,
}

fn listener_cancelled(
    progress: Option<&dyn IterationListener>,
    index: usize,
    count: usize,
    message: &str,
) -> bool {
    progress.is_some_and(|l| l.update(index, count, message) == IterationStatus::Cancel)
}

/// pwiz `configurationIsHighRes`: the last analyzer is an orbitrap, TOF, FT-ICR or SWIFT.
fn configuration_is_high_res(ic: &InstrumentConfiguration) -> Result<bool> {
    let mut la = ic.component_list.analyzer(0)?;
    for c in ic.component_list.iter() {
        if c.type_ == rawbridge_msdata::model::ComponentType::Analyzer {
            la = c;
        }
    }
    Ok(la.params.has_cv_param(MS_orbitrap)
        || la.params.has_cv_param(MS_time_of_flight)
        || la
            .params
            .has_cv_param(MS_fourier_transform_ion_cyclotron_resonance)
        || la
            .params
            .has_cv_param(MS_stored_waveform_inverse_fourier_transform))
}

/// pwiz `getSpectrumHighResAndStartTime`: whether the first scan is high
/// resolution; `start_time` gets its scan start time (seconds) if present.
fn get_spectrum_high_res_and_start_time(
    scans: &[Scan],
    start_time: &mut f64,
    all_high_res: bool,
) -> Result<bool> {
    let mut is_high_res = false;
    if let Some(scan) = scans.first() {
        if all_high_res {
            is_high_res = true;
        } else {
            let Some(ic) = scan.instrument_configuration_ptr.as_ref() else {
                return Err(FilterError::runtime(
                    "[mzRefiner] scan has no instrument configuration (pwiz dereferences a null pointer)",
                ));
            };
            if configuration_is_high_res(ic)? {
                is_high_res = true;
            }
        }
        let scan_start_time = scan.params.cv_param(MS_scan_start_time);
        if !scan_start_time.empty() {
            *start_time = scan_start_time.time_in_seconds()?;
        }
    }
    Ok(is_high_res)
}

/// pwiz `SpectrumList_MZRefiner::Impl`.
struct Impl {
    adjust: Option<Arc<Adjustment>>,
    ms2_adjust: Option<Arc<Adjustment>>,
    ident_file: IdentPath,
    data: Vec<ScanData>,
    ms2_data: Vec<ShiftData>,
    spectrum_list: SpectrumListPtr,
    ms_levels_to_refine: IntegerSet,
    filter_score_name: String,
    filter_threshold: String,
    stat_stream: Option<File>,
    bad: i32,
    bad_by_score: i32,
    bad_by_mass_error: i32,
    all_high_res: bool,
    filter_config: FilterConfig,
    isotope_screen_adj: f64,
    isotope_filter: f64,
    ppm_error_limit: f64,
}

/// pwiz `openFilestreamIfWritable`: (stream, file existed before).
fn open_filestream_if_writable(path: &Path) -> (Option<File>, bool) {
    let exists = path.exists();
    let file = OpenOptions::new().append(true).create(true).open(path).ok();
    (file, exists)
}

/// boost `path(identFile).replace_extension("mzRefinement.tsv")`.
fn stat_file_path(ident: &Path) -> PathBuf {
    if ident.as_os_str().is_empty() {
        return PathBuf::from(".mzRefinement.tsv");
    }
    ident.with_extension("mzRefinement.tsv")
}

/// Writes text through a Windows text-mode stream (`\n` becomes `\r\n`), as
/// the oracle's `std::ofstream` does.
fn write_text(stream: &mut File, text: &str) -> Result<()> {
    stream
        .write_all(text.replace('\n', "\r\n").as_bytes())
        .map_err(|e| {
            FilterError::runtime(format!(
                "[mzRefiner] writing the mzRefinement stats file: {e}"
            ))
        })
}

impl Impl {
    /// pwiz `containsHighResData`: also sets `all_high_res`.
    fn contains_high_res_data(&mut self, msd: &MSData) -> Result<bool> {
        if self.all_high_res {
            return Ok(true);
        }
        let mut has_high_res = false;
        self.all_high_res = true;
        for ic in &msd.instrument_configuration_ptrs {
            if configuration_is_high_res(ic)? {
                has_high_res = true;
            } else {
                self.all_high_res = false;
            }
        }
        Ok(has_high_res)
    }

    /// pwiz `configureShift`.
    fn configure_shift(
        &mut self,
        msd: &MSData,
        progress: Option<&dyn IterationListener>,
    ) -> Result<()> {
        let stat_path = stat_file_path(&self.ident_file.path);
        let mut opened = open_filestream_if_writable(&stat_path);
        if opened.0.is_none()
            && let Some(name) = stat_path.file_name()
        {
            opened = open_filestream_if_writable(Path::new(name));
            if opened.0.is_none() {
                opened = open_filestream_if_writable(&std::env::temp_dir().join(name));
            }
        }
        let (Some(mut stream), file_exists) = opened else {
            return Err(FilterError::runtime(
                "[SpectrumList_MZRefiner::configureShift] unable to open a writable mzRefinement stats file",
            ));
        };
        if !file_exists {
            write_text(
                &mut stream,
                "ThresholdScore\tThresholdValue\tExcluded (score)\tExcluded (mass error)\tMS1 Included\tMS1 Shift method\tMS1 Final stDev\tMS1 Tolerance for 99%\tMS1 Final MAD\tMS1 MAD Tolerance for 99%\tMS2 Included\tMS2 Shift method\tMS2 Final stDev\tMS2 Tolerance for 99%\tMS2 Final MAD\tMS2 MAD Tolerance for 99%\n",
            )?;
        }
        self.stat_stream = Some(stream);

        self.isotope_screen_adj = 0.15;
        self.isotope_filter = 0.20;
        self.ppm_error_limit = 50.0;
        self.bad = 0;
        self.contains_high_res_data(msd)?;
        self.adjust = None;
        self.ms2_adjust = None;
        self.process_ident_data(msd, progress)?;
        self.get_ms_data_data(msd, progress)?;
        self.shift_calculator_all(progress)
    }

    /// pwiz `getPrecursorHighResAndStartTime`.
    fn get_precursor_high_res_and_start_time(
        &self,
        p: &Precursor,
        scan_start_time: &mut f64,
    ) -> Result<bool> {
        if p.source_file_ptr.is_some() {
            return Ok(false);
        }
        let precursor_index = self.spectrum_list.find(&p.spectrum_id);
        if precursor_index != self.spectrum_list.size() {
            let precursor_data = self.spectrum_list.spectrum(precursor_index, false)?;
            if !get_spectrum_high_res_and_start_time(
                &precursor_data.scan_list.scans,
                scan_start_time,
                self.all_high_res,
            )? {
                return Ok(false);
            }
        } else if !self.all_high_res {
            return Ok(false);
        }
        Ok(true)
    }

    /// pwiz `cleanIsotopes`: removes a 1-5 neutron isotope error.
    fn clean_isotopes(sd: &mut ScanData) -> bool {
        let window_adj = 0.05;
        let mut charge_with_sign = sd.charge as f64;
        if sd.shift.mass_error < 0.0 {
            charge_with_sign = -charge_with_sign;
        }
        if sd.charge != 0 {
            for i in 1..=5 {
                let adjustment = i as f64 / charge_with_sign;
                if (adjustment - window_adj) <= sd.shift.mass_error
                    && sd.shift.mass_error <= (adjustment + window_adj)
                {
                    sd.shift.exper_mz -= adjustment;
                    sd.shift.mass_error = sd.shift.exper_mz - sd.shift.calc_mz;
                    sd.shift.ppm_error = (sd.shift.mass_error / sd.shift.calc_mz) * 1.0e6;
                    return true;
                }
            }
        }
        false
    }

    /// pwiz `processIdentData`.
    fn process_ident_data(
        &mut self,
        msd: &MSData,
        progress: Option<&dyn IterationListener>,
    ) -> Result<()> {
        let b = ident::read_ident_data_file(&self.ident_file.path, &self.ident_file.display)?;

        if let Some(sw) = b.analysis_software_names.iter().find(|sw| !sw.is_empty()) {
            self.filter_config.software = sw[0].cvid;
        }

        let mut filter = CvConditionalFilter::new(&self.filter_config)?;
        self.filter_score_name = filter.score_name().to_string();
        self.filter_threshold = filter.threshold().to_string();

        let total_results: usize = b.spectrum_identification_lists.iter().map(Vec::len).sum();
        let message = "Processing and filtering spectrum identifications...";
        let steps = if self.filter_config.max_steps > 0 {
            self.filter_config.max_steps as usize
        } else {
            1
        };
        let message_count = total_results * steps;
        if listener_cancelled(progress, 0, message_count, message) {
            return Ok(());
        }
        let nat_id_type = id::get_default_native_id_format(msd);

        let mut step_counter: i64 = -1;
        let mut less_bad;
        let mut adjusted_filter = true;
        while adjusted_filter {
            step_counter += 1;
            let mut spec_counter: usize = 0;
            adjusted_filter = false;
            self.data.clear();
            self.bad = 0;
            less_bad = 0;
            for sil in &b.spectrum_identification_lists {
                for sir in sil {
                    spec_counter += 1;
                    if progress.is_some()
                        && listener_cancelled(
                            progress,
                            spec_counter + step_counter as usize * total_results,
                            message_count,
                            message,
                        )
                    {
                        return Ok(());
                    }

                    let native_id = sir.spectrum_id.clone();
                    let mut scan_num = sir.cv_param(MS_scan_number_s__OBSOLETE);
                    if scan_num.empty() {
                        scan_num = sir.cv_param(MS_peak_list_scans);
                    }
                    let scan_id: u64 = if scan_num.empty() {
                        let scan_number =
                            id::translate_native_id_to_scan_number(nat_id_type, &sir.spectrum_id)?;
                        if !scan_number.is_empty() {
                            usize::lexical_cast(&scan_number)? as u64
                        } else if sir.spectrum_id.len() >= 6
                            && sir.spectrum_id.as_bytes()[..6].eq_ignore_ascii_case(b"merged")
                        {
                            // (1 << 31) is INT_MIN, converted to size_t
                            (i32::MIN as i64 as u64).wrapping_add(id::value_as::<usize>(
                                &sir.spectrum_id,
                                "merged",
                            )?
                                as u64)
                        } else {
                            spec_counter as u64
                        }
                    } else {
                        scan_num.value_as::<usize>()? as u64
                    };

                    let mut scan_start_time = 0.0;
                    let mut scan_time = sir.cv_param(MS_scan_start_time);
                    if scan_time.empty() {
                        scan_time = sir.cv_param(MS_retention_time);
                    }
                    if scan_time.empty() {
                        scan_time = sir.cv_param(MS_retention_time_s__OBSOLETE);
                    }
                    if !scan_time.empty() {
                        scan_start_time = scan_time.time_in_seconds()?;
                    }

                    let mut temp_data: Vec<ScanData> = Vec::new();
                    for sii in &sir.items {
                        let Some(score_val) = filter.passes_filter(sii)? else {
                            self.bad += 1;
                            continue;
                        };
                        let Some(peptide) = sii.peptide.as_ref() else {
                            return Err(FilterError::runtime(format!(
                                "[mzRefiner] identification {} has no peptide (pwiz dereferences a null peptide)",
                                sii.id
                            )));
                        };
                        let mut sd = ScanData {
                            scan_id,
                            native_id: native_id.clone(),
                            charge: sii.charge_state,
                            rank: sii.rank,
                            score_value: score_val,
                            ..ScanData::default()
                        };
                        sd.shift.scan_time = scan_start_time;
                        sd.shift.calc_mz = sii.calculated_mass_to_charge;
                        sd.shift.exper_mz = sii.experimental_mass_to_charge;
                        sd.shift.mass_error = sd.shift.exper_mz - sd.shift.calc_mz;
                        sd.shift.ppm_error = (sd.shift.mass_error / sd.shift.calc_mz) * 1.0e6;
                        sd.peptide_seq = peptide.peptide_sequence.clone();
                        sd.peptide_seq_length = sd.peptide_seq.len();

                        if !peptide.modification.is_empty() {
                            let n = sd.peptide_seq.len() + 2;
                            let mut mods = vec![String::new(); n];
                            for m in &peptide.modification {
                                let loc = usize::try_from(m.location)
                                    .ok()
                                    .filter(|&l| l < n)
                                    .ok_or_else(|| {
                                        FilterError::runtime(format!(
                                            "[mzRefiner] modification location {} is outside peptide {} (pwiz indexes past its modification list)",
                                            m.location, peptide.peptide_sequence
                                        ))
                                    })?;
                                if !mods[loc].is_empty() {
                                    mods[loc].push(',');
                                }
                                mods[loc]
                                    .push_str(&lexical_cast_string(&m.monoisotopic_mass_delta));
                            }
                            for i in (0..n).rev() {
                                if !mods[i].is_empty() {
                                    if i > sd.peptide_seq.len() {
                                        // std::string::insert past the end (MSVC message)
                                        return Err(FilterError::runtime(
                                            "invalid string position",
                                        ));
                                    }
                                    sd.peptide_seq.insert_str(i, &format!("({})", mods[i]));
                                }
                            }
                        }

                        if self.isotope_screen_adj <= 0.20
                            && sd.shift.mass_error.abs() >= self.isotope_screen_adj
                        {
                            Self::clean_isotopes(&mut sd);
                        }
                        if sd.shift.mass_error.abs() < self.isotope_filter
                            && sd.shift.ppm_error.abs() <= self.ppm_error_limit
                        {
                            if sir.items.len() == 1 {
                                self.data.push(sd);
                            } else {
                                temp_data.push(sd);
                            }
                        } else {
                            self.bad += 1;
                            less_bad += 1;
                        }
                    }
                    if !temp_data.is_empty() {
                        if temp_data.len() == 1 {
                            self.data.push(temp_data.pop().expect("one item"));
                        } else {
                            let mut order: Vec<usize> = (0..temp_data.len()).collect();
                            msvc_sort(&mut order, &mut |&l, &r| {
                                filter.is_better(
                                    temp_data[l].rank,
                                    temp_data[l].score_value,
                                    temp_data[r].rank,
                                    temp_data[r].score_value,
                                )
                            });
                            self.data.push(temp_data[order[0]].clone());
                        }
                    }
                }
            }
            if self.data.len() < MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT {
                adjusted_filter = filter.adjust_filter_by_step();
            }
            self.bad_by_score = self.bad - less_bad;
            self.bad_by_mass_error = less_bad;
        }

        if self.data.len() < MINIMUM_RESULTS_FOR_GLOBAL_SHIFT {
            println!(
                "Excluding file \"{}\" from data set.",
                self.ident_file.display
            );
            println!(
                "\tLess than {} ({}) results after filtering.",
                MINIMUM_RESULTS_FOR_GLOBAL_SHIFT,
                self.data.len()
            );
            self.data.clear();
            return Err(FilterError::runtime(format!(
                "[mzRefiner::ctor] Less than {} ({}) values in identfile that pass the threshold.",
                MINIMUM_RESULTS_FOR_GLOBAL_SHIFT,
                self.data.len()
            )));
        } else if self.data.len() < MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT {
            println!(
                "Low number of good identifications found. Will not perform dependent shifts."
            );
            println!(
                "\tLess than {} ({}) results after filtering.",
                MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT,
                self.data.len()
            );
        }
        Ok(())
    }

    /// pwiz `getMSDataData`: scan start times (of the precursor scans) and,
    /// for high-resolution MSn spectra being refined, fragment ion errors.
    fn get_ms_data_data(
        &mut self,
        _msd: &MSData,
        progress: Option<&dyn IterationListener>,
    ) -> Result<()> {
        if self.data.len() < MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT {
            return Ok(());
        }
        let sl = self.spectrum_list.clone();
        let message = "Reading scan start times and/or data arrays from data file...";
        if listener_cancelled(progress, 0, sl.size(), message) {
            return Ok(());
        }
        // std::sort(data, ScanData::byScanIdPtr2)
        let mut order: Vec<usize> = (0..self.data.len()).collect();
        msvc_sort(&mut order, &mut |&l, &r| {
            self.data[l].scan_id < self.data[r].scan_id
        });
        let mut slots: Vec<Option<ScanData>> = std::mem::take(&mut self.data)
            .into_iter()
            .map(Some)
            .collect();
        self.data = order
            .into_iter()
            .map(|i| slots[i].take().expect("permutation"))
            .collect();

        let mut data_index = 0usize;
        let mut i = 0usize;
        while i < sl.size() && data_index < self.data.len() {
            if progress.is_some() && listener_cancelled(progress, i, sl.size(), message) {
                return Ok(());
            }
            let mut s = sl.spectrum(i, false)?;
            if s.identity.id != self.data[data_index].native_id {
                i += 1;
                continue;
            }

            let mut scan_start_time = 0.0;
            let is_high_res = get_spectrum_high_res_and_start_time(
                &s.scan_list.scans,
                &mut scan_start_time,
                self.all_high_res,
            )?;
            if let Some(p) = s.precursors.first() {
                self.get_precursor_high_res_and_start_time(p, &mut scan_start_time)?;
            }

            let mut ms_level = 0;
            if s.params.has_cv_param(MS_MS1_spectrum) {
                ms_level = 1;
            } else if s.params.has_cv_param(MS_ms_level) {
                ms_level = s.params.cv_param(MS_ms_level).value_as::<i32>()?;
            }

            while s.identity.id == self.data[data_index].native_id {
                self.data[data_index].shift.scan_time = scan_start_time;
                self.data[data_index].ms_level = ms_level;
                if is_high_res && ms_level > 1 && self.ms_levels_to_refine.contains(ms_level) {
                    if !s.has_binary_data() {
                        s = sl.spectrum(i, true)?;
                    }
                    let seq = self.data[data_index].peptide_seq.clone();
                    let len = self.data[data_index].peptide_seq_length;
                    self.fragmentation_ion_ppm_errors(&seq, len, &s)?;
                }
                data_index += 1;
                if data_index >= self.data.len() {
                    break;
                }
            }
            i += 1;
        }
        Ok(())
    }

    /// pwiz `fragmentationIonPpmErrors`: matches theoretical fragment ions to
    /// the nearest peak (within 0.2 m/z and 50 ppm) and records the errors.
    fn fragmentation_ion_ppm_errors(
        &mut self,
        peptide_seq: &str,
        peptide_seq_length: usize,
        s: &Spectrum,
    ) -> Result<()> {
        let mz_error_threshold = 0.2;
        let ppm_error_threshold = 50.0;
        let mut scan_start_time = 0.0;
        if !get_spectrum_high_res_and_start_time(
            &s.scan_list.scans,
            &mut scan_start_time,
            self.all_high_res,
        )? {
            return Ok(());
        }

        let mz_ptr = s.get_mz_array().ok_or_else(|| {
            FilterError::runtime(format!(
                "[mzRefiner] spectrum {} has no m/z array (pwiz dereferences a null pointer)",
                s.identity.id
            ))
        })?;
        crate::peak_filter::require_mz_order("mzRefiner", s)?;
        let mz_array = &mz_ptr.data;
        let Some(&max_mz) = mz_array.last() else {
            return Err(FilterError::runtime(format!(
                "[mzRefiner] spectrum {} has an empty m/z array (pwiz reads past the end)",
                s.identity.id
            )));
        };
        let max_map = (max_mz + 5.0) as i32;
        let mut mapping = vec![0i32; max_map.max(0) as usize];
        let mut j = 0usize;
        for (i, m) in mapping.iter_mut().enumerate() {
            while j < mz_array.len() && (i as f64) > mz_array[j] {
                j += 1;
            }
            *m = j as i32;
        }

        let mut cvps: Vec<CVParam> = Vec::new();
        for p in &s.precursors {
            cvps.extend(
                p.activation
                    .params
                    .cv_param_children(MS_dissociation_method),
            );
        }
        let has_a_ions = false;
        let mut has_b_ions = false;
        let mut has_c_ions = false;
        let has_x_ions = false;
        let mut has_y_ions = false;
        let mut has_z_ions = false;
        for cvp in &cvps {
            let d = cvp.cvid;
            if d == MS_collision_induced_dissociation
                || d == MS_trap_type_collision_induced_dissociation
                || d == MS_in_source_collision_induced_dissociation
                || d == MS_beam_type_collision_induced_dissociation
                || d == MS_higher_energy_beam_type_collision_induced_dissociation
                || d == MS_post_source_decay
            {
                has_b_ions = true;
                has_y_ions = true;
            }
            if d == MS_electron_capture_dissociation || d == MS_electron_transfer_dissociation {
                has_c_ions = true;
                has_z_ions = true;
            }
        }

        if peptide_seq.is_empty() {
            return Err(FilterError::runtime(
                "[mzRefiner] identification with an empty peptide sequence (pwiz reads past an empty vector)",
            ));
        }
        let frag = Fragmentation::new(peptide_seq)?;

        let mut ions: Vec<f64> = Vec::new();
        for i in 0..=peptide_seq_length {
            if has_a_ions {
                ions.extend([frag.a(i, 1), frag.a(i, 2), frag.a(i, 3)]);
            }
            if has_b_ions {
                ions.extend([frag.b(i, 1), frag.b(i, 2), frag.b(i, 3)]);
            }
            if has_c_ions && i != peptide_seq_length {
                ions.extend([frag.c(i, 1), frag.c(i, 2), frag.c(i, 3)]);
            }
            if has_x_ions && i != peptide_seq_length {
                // pwiz never enables x ions
            }
            if has_y_ions {
                ions.extend([frag.y(i, 1), frag.y(i, 2), frag.y(i, 3)]);
            }
            if has_z_ions {
                ions.extend([frag.z(i, 1), frag.z(i, 2), frag.z(i, 3)]);
            }
        }

        for ion in ions {
            if ion >= 0.0 && ion < mapping.len() as f64 {
                let close_index = mapping[ion as i32 as usize];
                let low_search = (close_index - 10).max(0);
                let high_search = (close_index + 10).min(mz_array.len() as i32);
                let mut mass_error = 100.0f64;
                let mut exper_mass = 0.0;
                let mut ppm_error = 100.0f64;
                for k in low_search..high_search {
                    let m = mz_array[k as usize];
                    if (ion - m).abs() < mass_error.abs() {
                        exper_mass = m;
                        mass_error = ion - m;
                        ppm_error = ((m - ion) / ion) * 1.0e6;
                    }
                }
                if mass_error.abs() <= mz_error_threshold && ppm_error.abs() <= ppm_error_threshold
                {
                    self.ms2_data.push(ShiftData {
                        calc_mz: ion,
                        exper_mz: exper_mass,
                        mass_error,
                        ppm_error,
                        scan_time: scan_start_time,
                    });
                }
            }
        }
        Ok(())
    }

    /// pwiz `shiftCalculator(ilr)`: MS1 and MS2 shifts plus the stats row.
    fn shift_calculator_all(&mut self, progress: Option<&dyn IterationListener>) -> Result<()> {
        let mut global: Option<Arc<Adjustment>> = None;
        let mut scan_time: Option<Arc<Adjustment>> = None;
        let mut mz: Option<Arc<Adjustment>> = None;

        let mut row = format!(
            "{}\t{}\t{}\t{}\t",
            self.filter_score_name,
            self.filter_threshold,
            self.bad_by_score,
            self.bad_by_mass_error
        );

        let same = |a: &Option<Arc<Adjustment>>, b: &Option<Arc<Adjustment>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };

        if self.ms_levels_to_refine.contains(1) {
            let mut shift_data: Vec<ShiftData> = self.data.iter().map(|d| d.shift).collect();
            self.adjust = shift_calculator(
                progress,
                &mut shift_data,
                &mut global,
                &mut scan_time,
                &mut mz,
                "MS1",
            )?;
            row.push_str(&format!("{}\t", self.data.len()));
            let method = if same(&self.adjust, &global) {
                "global"
            } else if same(&self.adjust, &scan_time) {
                "scan time"
            } else if same(&self.adjust, &mz) {
                "m/z"
            } else {
                return Err(FilterError::runtime(
                    "[SpectrumList_MZRefiner::shiftCalculator] could not determine chosen shift method",
                ));
            };
            let a = self.adjust.as_ref().ok_or_else(|| {
                FilterError::runtime(
                    "[mzRefiner] no MS1 adjustment (pwiz dereferences a null pointer)",
                )
            })?;
            row.push_str(&format!("{method}\t{}", stats_columns(a)));
        } else {
            row.push_str("\t\t\t\t\t");
        }

        row.push('\t');

        if self.ms_levels_to_refine.contains(2) {
            if self.ms2_data.len() >= 100 {
                let mut ms2 = std::mem::take(&mut self.ms2_data);
                self.ms2_adjust = shift_calculator(
                    progress,
                    &mut ms2,
                    &mut global,
                    &mut scan_time,
                    &mut mz,
                    "MS2",
                )?;
                self.ms2_data = ms2;
            } else {
                self.ms2_adjust = self.adjust.clone();
            }
            row.push_str(&format!("{}\t", self.ms2_data.len()));
            let method = if same(&self.ms2_adjust, &global) {
                "global"
            } else if same(&self.ms2_adjust, &scan_time) {
                "scan time"
            } else if same(&self.ms2_adjust, &mz) {
                "m/z"
            } else if same(&self.ms2_adjust, &self.adjust) {
                "same as MS1"
            } else {
                return Err(FilterError::runtime(
                    "[SpectrumList_MZRefiner::shiftCalculator] could not determine chosen shift method",
                ));
            };
            let a = self.ms2_adjust.as_ref().ok_or_else(|| {
                FilterError::runtime(
                    "[mzRefiner] no MS2 adjustment and no MS1 adjustment to fall back on (pwiz dereferences a null pointer)",
                )
            })?;
            row.push_str(&format!("{method}\t{}", stats_columns(a)));
        } else {
            row.push_str("\t\t\t\t\t");
        }
        row.push('\n');
        if let Some(mut stream) = self.stat_stream.take() {
            write_text(&mut stream, &row)?;
        }
        Ok(())
    }
}

/// stDev, 3 stDev, MAD, MAD * 3 * 1.4826 (ostream default precision 6).
fn stats_columns(a: &Adjustment) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        format_g_msvc(a.stdev, 6),
        format_g_msvc(a.stdev * 3.0, 6),
        format_g_msvc(a.mad, 6),
        format_g_msvc(a.mad * (3.0 * 1.4826), 6)
    )
}

/// pwiz `shiftCalculator(ilr, shiftData, globalShift, scanTimeShift, mzShift, adjustment, type)`:
/// computes the global shift and, with enough data, both dependent shifts,
/// and returns the chosen one.
fn shift_calculator(
    progress: Option<&dyn IterationListener>,
    shift_data: &mut [ShiftData],
    global: &mut Option<Arc<Adjustment>>,
    scan_time: &mut Option<Arc<Adjustment>>,
    mz: &mut Option<Arc<Adjustment>>,
    shift_data_type: &str,
) -> Result<Option<Arc<Adjustment>>> {
    let message = "Calculating and comparing possible adjustments";
    if listener_cancelled(progress, 0, 4, message) {
        return Ok(None);
    }
    if shift_data.len() < MINIMUM_RESULTS_FOR_GLOBAL_SHIFT {
        return Ok(None);
    }
    let mut g = Adjustment::simple_global();
    g.calculate(shift_data);
    let g = Arc::new(g);
    *global = Some(g.clone());

    if !g.check_for_peak() && shift_data_type == "MS1" {
        return Err(FilterError::runtime(
            "[mzRefiner::shiftCalculator] No significant peak (ppm error histogram) found.",
        ));
    }
    if listener_cancelled(progress, 1, 4, message) {
        return Ok(None);
    }

    let mut adjustment: Option<Arc<Adjustment>> = None;
    if shift_data.len() >= MINIMUM_RESULTS_FOR_DEPENDENT_SHIFT {
        let (g_shift, g_st_dev, g_mad) = (g.get_shift(), g.stdev, g.mad);
        let mut st = Adjustment::by_scan_time(g_shift, g_st_dev, g_mad);
        if listener_cancelled(progress, 2, 4, message) {
            return Ok(None);
        }
        let mut mzs = Adjustment::by_mass_to_charge(g_shift, g_st_dev, g_mad);
        if listener_cancelled(progress, 3, 4, message) {
            return Ok(None);
        }
        st.calculate(shift_data);
        mzs.calculate(shift_data);
        let st = Arc::new(st);
        let mzs = Arc::new(mzs);
        *scan_time = Some(st.clone());
        *mz = Some(mzs.clone());

        let improv_threshold = 3.0;
        if st.percent_improvement > improv_threshold
            && st.percent_improvement > mzs.percent_improvement
        {
            adjustment = Some(st);
        } else if mzs.percent_improvement > improv_threshold {
            adjustment = Some(mzs);
        }
    }
    if adjustment.is_none() {
        adjustment = Some(g);
    }
    if listener_cancelled(progress, 4, 4, message) {
        return Ok(None);
    }
    Ok(adjustment)
}

/// pwiz `SpectrumList_MZRefiner`.
pub struct SpectrumListMzRefiner {
    base: SpectrumListWrapper,
    imp: Impl,
}

/// Arguments of [`SpectrumListMzRefiner::new`] (pwiz's constructor parameters).
#[derive(Clone, Debug)]
pub struct MzRefinerConfig {
    /// The identification file.
    pub ident_file: IdentPath,
    /// Score name (`thresholdScore`).
    pub cv_term: String,
    /// Threshold range (`thresholdValue`).
    pub range_set: String,
    /// MS levels to refine (`msLevels`).
    pub ms_levels_to_refine: IntegerSet,
    /// `thresholdStep`.
    pub step: f64,
    /// `maxSteps`.
    pub max_steps: i32,
    /// `assumeHighRes`.
    pub assume_high_res: bool,
}

impl SpectrumListMzRefiner {
    /// pwiz `SpectrumList_MZRefiner(msd, identFilePath, cvTerm, rangeSet,
    /// msLevelsToRefine, step, maxStep, assumeHighRes, ilr)`; `inner` is
    /// pwiz's `msd.run.spectrumListPtr`.
    pub fn new(
        msd: &MSData,
        inner: SpectrumListPtr,
        config: MzRefinerConfig,
        progress: Option<&dyn IterationListener>,
    ) -> Result<Self> {
        let mut base = SpectrumListWrapper::new(inner.clone());
        let mut imp = Impl {
            adjust: None,
            ms2_adjust: None,
            ident_file: config.ident_file,
            data: Vec::new(),
            ms2_data: Vec::new(),
            spectrum_list: inner,
            ms_levels_to_refine: config.ms_levels_to_refine,
            filter_score_name: String::new(),
            filter_threshold: String::new(),
            stat_stream: None,
            bad: 0,
            bad_by_score: 0,
            bad_by_mass_error: 0,
            all_high_res: config.assume_high_res,
            filter_config: FilterConfig {
                software: rawbridge_msdata::model::CVID_Unknown,
                cv_term: config.cv_term,
                range_set: config.range_set,
                step: config.step,
                max_steps: config.max_steps,
            },
            isotope_screen_adj: 0.0,
            isotope_filter: 0.0,
            ppm_error_limit: 0.0,
        };

        if !imp.contains_high_res_data(msd)? {
            eprintln!("\tError: No high-resolution data in input file.\n\tSkipping mzRefiner.");
            return Err(FilterError::user(
                "[mzRefiner::ctor] No high-resolution data in input file.",
            ));
        }

        imp.configure_shift(msd, progress)?;

        let Some(adjust) = imp.adjust.clone().filter(|_| !imp.data.is_empty()) else {
            return Err(FilterError::runtime(
                "[mzRefiner::ctor] Shift calculation failed.",
            ));
        };

        let ident_display = imp.ident_file.display.clone();
        let score_name = imp.filter_score_name.clone();
        let threshold = imp.filter_threshold.clone();
        append_processing_method(base.dp_mut(), |m| {
            m.params.cv_params.push(CVParam::new(MS_m_z_calibration));
            let up = |name: &str, value: String| {
                UserParam::new(name, value, "", rawbridge_msdata::model::CVID_Unknown)
            };
            m.params
                .user_params
                .push(up("Identification File", ident_display));
            m.params
                .user_params
                .push(up("Filter score name", score_name));
            m.params
                .user_params
                .push(up("Filter score threshold", threshold));
            m.params
                .user_params
                .push(up("Shift dependency", adjust.pretty_adjustment.clone()));
            m.params
                .user_params
                .push(up("Shift range", adjust.get_shift_range()));
            m.params.user_params.push(up(
                "Global Median Mass Measurement Error (PPM)",
                lexical_cast_string(&adjust.global_shift),
            ));
        });

        Ok(SpectrumListMzRefiner { base, imp })
    }

    fn refine(&self, original: SpectrumPtr) -> Result<SpectrumPtr> {
        let Some(ms1_adjust) = self.imp.adjust.as_ref() else {
            return Ok(original);
        };
        let mut spectrum = original;
        let mut scan_time = 0.0;
        let is_high_res = get_spectrum_high_res_and_start_time(
            &spectrum.scan_list.scans,
            &mut scan_time,
            self.imp.all_high_res,
        )?;

        let ms_level = spectrum.params.cv_param(MS_ms_level);
        let mut ms_level_int = 1;
        if !ms_level.empty() {
            ms_level_int = ms_level.value_as::<i32>()?;
        }

        if is_high_res && self.imp.ms_levels_to_refine.contains(ms_level_int) {
            let adjust = if ms_level_int > 1 {
                self.imp.ms2_adjust.as_ref().ok_or_else(|| {
                    FilterError::runtime(
                        "[mzRefiner] no MSn adjustment (pwiz dereferences a null pointer)",
                    )
                })?
            } else {
                ms1_adjust
            };
            let s = Arc::make_mut(&mut spectrum);
            for cvid in [
                MS_base_peak_m_z,
                MS_lowest_observed_m_z,
                MS_highest_observed_m_z,
            ] {
                if let Some(p) = s.params.cv_params.iter_mut().find(|p| p.cvid == cvid) {
                    let value = adjust.shift(scan_time, p.value_as::<f64>()?);
                    p.value = lexical_cast_string(&value);
                }
            }
            for bda in s.binary_data_array_ptrs.iter_mut() {
                if bda.params.has_cv_param(MS_m_z_array) {
                    let bda = Arc::make_mut(bda);
                    for mass in bda.data.iter_mut() {
                        *mass = adjust.shift(scan_time, *mass);
                    }
                }
            }
        }

        if !ms_level.empty()
            && ms_level_int >= 2
            && self.imp.ms_levels_to_refine.contains(ms_level_int - 1)
        {
            let mut p_scan_time = scan_time;
            let s = Arc::make_mut(&mut spectrum);
            for p in s.precursors.iter_mut() {
                p_scan_time = scan_time;
                if !self
                    .imp
                    .get_precursor_high_res_and_start_time(p, &mut p_scan_time)?
                {
                    continue;
                }
                if let Some(c) = p
                    .isolation_window
                    .params
                    .cv_params
                    .iter_mut()
                    .find(|c| c.cvid == MS_isolation_window_target_m_z)
                {
                    let value = ms1_adjust.shift(p_scan_time, c.value_as::<f64>()?);
                    c.value = lexical_cast_string(&value);
                }
                for si in p.selected_ions.iter_mut() {
                    if let Some(c) = si
                        .params
                        .cv_params
                        .iter_mut()
                        .find(|c| c.cvid == MS_selected_ion_m_z)
                    {
                        let value = ms1_adjust.shift(p_scan_time, c.value_as::<f64>()?);
                        c.value = lexical_cast_string(&value);
                    }
                }
            }
            for scan in s.scan_list.scans.iter_mut() {
                for up in scan.params.user_params.iter_mut() {
                    if up.name == "[Thermo Trailer Extra]Monoisotopic M/Z:" {
                        let value = ms1_adjust.shift(p_scan_time, up.value_as::<f64>()?);
                        up.value = lexical_cast_string(&value);
                    }
                }
            }
        }
        Ok(spectrum)
    }
}

impl SpectrumList for SpectrumListMzRefiner {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<SpectrumIdentity> {
        self.base.inner.make_spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let original = self.base.inner.spectrum(index, get_binary_data)?;
        self.refine(original)
            .map_err(|e| rawbridge_msdata::model::Error::runtime(e.what().to_string()))
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// pwiz `unescapeQuotedPath`.
fn unescape_quoted_path(path: &str) -> &str {
    let b = path.as_bytes();
    if b.len() >= 2
        && ((b[0] == b'\'' && b[b.len() - 1] == b'\'') || (b[0] == b'"' && b[b.len() - 1] == b'"'))
    {
        return &path[1..path.len() - 1];
    }
    if path == "'" || path == "\"" {
        // a lone quote both starts and ends with the quote: substr(1, -1) is ""
        return "";
    }
    path
}

/// Case-insensitive `*`/`?` match of a file name (Win32 FindFirstFile).
fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|k| wildcard_match(rest, &name[k..])),
        Some((b'?', rest)) => !name.is_empty() && wildcard_match(rest, &name[1..]),
        Some((&c, rest)) => {
            !name.is_empty() && name[0].eq_ignore_ascii_case(&c) && wildcard_match(rest, &name[1..])
        }
    }
}

/// pwiz `expand_pathmask` (Windows build): files and directories in the
/// mask's parent matching its last component; each result is
/// `parent \ name` as boost::filesystem joins it on Windows.
pub(crate) fn expand_pathmask(mask: &str) -> Vec<IdentPath> {
    let split = mask.rfind(['/', '\\']);
    let (parent, pattern) = match split {
        Some(p) => (&mask[..p], &mask[p + 1..]),
        None => ("", mask),
    };
    let dir: PathBuf = if split.is_some() {
        if parent.is_empty() {
            PathBuf::from("/")
        } else {
            PathBuf::from(parent.replace('\\', "/"))
        }
    } else {
        PathBuf::from(".")
    };
    let mut names: Vec<String> = Vec::new();
    if pattern.contains(['*', '?']) {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name != "."
                    && name != ".."
                    && wildcard_match(pattern.as_bytes(), name.as_bytes())
                {
                    names.push(name);
                }
            }
        }
        names.sort_by_key(|n| n.to_ascii_uppercase());
    } else if !pattern.is_empty() && dir.join(pattern).exists() {
        names.push(pattern.to_string());
    }
    names
        .into_iter()
        .map(|name| {
            // boost::filesystem (Windows): parent_path() / name
            let display = match split {
                None => name.clone(),
                Some(0) => format!("{}{}", &mask[..1], name),
                Some(_) if parent.ends_with(['/', '\\']) => format!("{parent}{name}"),
                Some(_) => format!("{parent}\\{name}"),
            };
            IdentPath {
                display,
                path: dir.join(&name),
            }
        })
        .collect()
}

/// pwiz `filterCreator_mzRefine`.
fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut globbed: Vec<IdentPath> = Vec::new();
    let mut threshold_cv = "MS-GF:SpecEValue".to_string();
    let mut threshold_set = "-1e-10".to_string();
    let mut threshold_step = 0.0f64;
    let mut max_steps = 0i32;
    let mut assume_high_res = false;
    let mut ms_level_sets = "1-".to_string();

    for next_str in arg
        .split(|c: char| c.is_ascii() && is_space(c as u8))
        .filter(|t| !t.is_empty())
    {
        match next_str.rfind('=') {
            None => {
                let path = unescape_quoted_path(next_str);
                let found = expand_pathmask(path);
                if found.is_empty() {
                    println!("[mzRefiner] no files found matching \"{path}\"");
                }
                globbed.extend(found);
            }
            Some(p) => {
                let keyword = &next_str[..p];
                let param_val = &next_str[p + 1..];
                match keyword {
                    "msLevels" => ms_level_sets = param_val.to_string(),
                    "thresholdScore" => threshold_cv = param_val.to_string(),
                    "thresholdValue" => threshold_set = param_val.to_string(),
                    "thresholdStep" => threshold_step = f64::lexical_cast(param_val)?,
                    "maxSteps" => max_steps = i32::lexical_cast(param_val)?,
                    "assumeHighRes" => assume_high_res = bool::lexical_cast(param_val)?,
                    _ => {}
                }
            }
        }
    }

    let ms_levels_to_refine = IntegerSet::parsed(&ms_level_sets)?;

    let msd = ctx.msd;
    let mut last_source_file = msd
        .file_description
        .source_file_ptrs
        .last()
        .map(|sf| sf.name.clone())
        .unwrap_or_default();
    if let Some(p) = last_source_file.rfind(".gz") {
        last_source_file.truncate(p);
    }
    if let Some(p) = last_source_file.rfind('.') {
        last_source_file.truncate(p);
    }
    let possible_data_files = [last_source_file, msd.run.id.clone()];

    let mut ident_file = IdentPath::default();
    'search: for data_file in &possible_data_files {
        for file in &globbed {
            if file.display.contains(data_file.as_str()) {
                ident_file = file.clone();
                break 'search;
            }
        }
    }

    let config = MzRefinerConfig {
        ident_file,
        cv_term: threshold_cv,
        range_set: threshold_set,
        ms_levels_to_refine,
        step: threshold_step,
        max_steps,
        assume_high_res,
    };
    Ok(Arc::new(SpectrumListMzRefiner::new(
        msd,
        inner,
        config,
        ctx.progress(),
    )?))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "mzRefiner",
    usage: "input1.pepXML input2.mzid [msLevels=<1->] [thresholdScore=<CV_Score_Name>] [thresholdValue=<floatset>] [thresholdStep=<float>] [maxSteps=<count>]",
    details: "This filter recalculates the m/z and charges, adjusting precursors for MS2 spectra and spectra masses for MS1 spectra. It uses an ident file with a threshold field and value to calculate the error and will then choose a shifting mechanism to correct masses throughout the file. It only works on orbitrap, FT, and TOF data. It is designed to work on mzML files created by msconvert from a single dataset (single run), and with an identification file created using that mzML file. It does not use any 3rd party (vendor DLL) code. Recommended Scores and thresholds: MS-GF:SpecEValue,-1e-10 (<1e-10); MyriMatch:MVH,35- (>35); xcorr,3- (>3)",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });
