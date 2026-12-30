// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ChargeFromIsotope.hpp/.cpp and
// SpectrumListFactory.cpp (filterCreator_chargeFromIsotope) at ed8dc8a (Apache-2.0). See NOTICE.

//! `turbocharger`: predicts MSn precursor charge (and monoisotopic m/z) from
//! isotope envelopes in the neighbouring survey (MS1) scans.
//!
//! pwiz builds three null distributions in the constructor (m/z spacing error,
//! Kullback-Leibler divergence of relative intensities against a Poisson
//! model, and intensity rank sums) from `srand(1234)`/`rand()`. The oracle is
//! the Windows build, so `msvc::Rand` reproduces the MSVC CRT generator
//! exactly, and every `std::sort` whose ties are observable uses
//! [`msvc_sort`]. pwiz's undefined behaviour (integer division by zero,
//! reading past an empty vector, null binary arrays) fails closed with a
//! runtime error naming the cause; see docs/differences/filters-turbo.md.
//!
//! The parser accepts exactly pwiz's keywords: `useVendorPeaks=`, though in
//! the usage text, is rejected as an invalid keyword, as in pwiz.

mod msvc;

#[cfg(test)]
mod tests;

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::istream::is_space;
use crate::msvc_sort::msvc_sort;
use crate::spectrum::peak_picking::{CwtPeakDetector, SpectrumListPeakPicker};
use msvc::{Rand, lower_bound, trunc_to_i32, upper_bound};
use rawbridge_msdata::model::{
    BinaryDataArray, CVID_Unknown, CVParam, DetailLevel, LexicalCast, MS_MSn_spectrum,
    MS_centroid_spectrum, MS_charge_state, MS_intensity_array, MS_isolation_window_lower_offset,
    MS_isolation_window_target_m_z, MS_isolation_window_upper_offset, MS_m_z, MS_m_z_array,
    MS_ms_level, MS_number_of_detector_counts, MS_possible_charge_state,
    MS_preset_scan_configuration, MS_profile_spectrum, MS_scan_start_time, MS_selected_ion_m_z,
    MS_spectrum_type, Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr,
    SpectrumListSimple, SpectrumListWrapper, SpectrumPtr, UserParam,
};
use std::sync::Arc;

/// m/z and intensity arrays per parent scan.
type PeakLists = (Vec<Vec<f64>>, Vec<Vec<f64>>);

/// pwiz `isotopeChain`.
#[derive(Clone, Debug)]
struct IsotopeChain {
    charge: i32,
    index_list: Vec<usize>,
    parent_index: usize,
}

/// pwiz `scoreChain`.
#[derive(Clone, Copy, Debug, Default)]
struct ScoreChain {
    mz_pvalue: f64,
    intensity_pvalue: f64,
    intensity_sum_pvalue: f64,
    overall_pvalue: f64,
    mz_rank: i32,
    intensity_rank: i32,
    intensity_sum_rank: i32,
    sum_ranks: i32,
    chain_index: usize,
}

/// pwiz `rtimeMap`.
#[derive(Clone, Copy, Debug)]
struct RtimeMap {
    rtime: f64,
    index_map: usize,
}

// Fixed parameters set in pwiz's constructor.
const OVERRIDE: bool = true;
const SIG_VAL: f64 = 0.30;
const N_CHAINS_CHECK: usize = 8;
const MZ_TOL: f64 = 0.06;
const MAX_ISOTOPE_PEAKS: usize = 5; // monoisotope included
const MIN_ISOTOPE_PEAKS: usize = 2;
const MASS_NEUTRON: f64 = 1.00335; // massC13 - massC12
const N_SAMPLES: usize = 10000;
const UPPER_LIMIT_PADDING: f64 = 1.25;
const MAX_NUMBER_PEAKS: usize = 40;
const MIN_NUMBER_PEAKS: usize = 2;
const N_ISOTOPE_PEAK_POSSIBILITIES: usize = MAX_ISOTOPE_PEAKS - MIN_ISOTOPE_PEAKS + 1;

fn runtime(msg: impl Into<String>) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::runtime(msg.into())
}

/// MSVC `rand() % n` with pwiz's int operands; `n == 0` is an integer
/// division by zero in pwiz (a crash), so fail closed.
fn rand_mod(rng: &mut Rand, n: usize, what: &str) -> rawbridge_msdata::model::Result<usize> {
    if n == 0 {
        return Err(runtime(format!(
            "[SpectrumList_chargeFromIsotope] integer division by zero: {what} is empty (pwiz crashes here)"
        )));
    }
    Ok(rng.next() as usize % n)
}

/// pwiz `nChoosek` (int arithmetic).
fn n_choose_k(n: i32, k: i32) -> i32 {
    let mut numerator: i32 = 1;
    let mut denominator: i32 = 1;
    for i in 0..k {
        numerator = numerator.wrapping_mul(n - i);
        denominator = denominator.wrapping_mul(i + 1);
    }
    numerator.wrapping_div(denominator)
}

/// pwiz `getKLscore`.
fn get_kl_score(
    chain: &IsotopeChain,
    mzs: &[f64],
    intensities: &[f64],
) -> rawbridge_msdata::model::Result<f64> {
    if mzs.len() != intensities.len() {
        return Err(runtime(
            "[SpectrumList_chargeFromIsotope, getKLscore] m/z and intensity vectors must be equal in size.",
        ));
    }

    // convert from molecular weight of ion to Mstar, which is a linear mapping
    let lambda = 1.0 / 1800.0; // parameter for poisson model
    let mstar = lambda * mzs[chain.index_list[0]] * f64::from(chain.charge); // from msInspect paper
    let mexp = (-mstar).exp();

    let mut poisson_sum = 0.0;
    let mut observed_intensity_sum = 0.0;
    let mut kl_score = 0.0;
    let mut poisson_vals = vec![0.0; chain.index_list.len()];

    for (k, &idx) in chain.index_list.iter().enumerate() {
        // probability of seeing isotope with k additional ions relative to monoisotope
        let mut poisson = mexp * mstar.powf(k as f64);
        let mut w = k;
        while w > 1 {
            poisson /= w as f64;
            w -= 1;
        }
        poisson_vals[k] = poisson;
        poisson_sum += poisson;
        observed_intensity_sum += intensities[idx];
    }

    for (k, &idx) in chain.index_list.iter().enumerate() {
        poisson_vals[k] /= poisson_sum;
        let norm_observed_intensity = intensities[idx] / observed_intensity_sum;
        kl_score += norm_observed_intensity * (norm_observed_intensity / poisson_vals[k]).log10();
    }
    Ok(kl_score)
}

/// pwiz's erase loop: delete every listed index from both arrays.
fn erase_indices(mzs: &mut Vec<f64>, intensities: &mut Vec<f64>, mut indices: Vec<usize>) {
    indices.sort_unstable_by(|a, b| b.cmp(a));
    for i in indices {
        intensities.remove(i);
        mzs.remove(i);
    }
}

/// pwiz `std::minmax_element` values: (first smallest, last largest).
#[allow(clippy::neg_cmp_op_on_partial_ord)] // "not less than", as the standard library compares
fn min_max(v: &[f64]) -> (f64, f64) {
    let mut min = v[0];
    let mut max = v[0];
    for &x in &v[1..] {
        if x < min {
            min = x;
        }
        if !(x < max) {
            max = x;
        }
    }
    (min, max)
}

/// pwiz: delete peaks below 5% of the maximum and peaks equal to the minimum.
fn delete_low_and_min(mzs: &mut Vec<f64>, intensities: &mut Vec<f64>) {
    if intensities.is_empty() {
        return;
    }
    let (min, max) = min_max(intensities);
    let del: Vec<usize> = intensities
        .iter()
        .enumerate()
        .filter(|&(_, &y)| y < max * 0.05 || y == min)
        .map(|(i, _)| i)
        .collect();
    erase_indices(mzs, intensities, del);
}

/// pwiz: reduce the window to `maxNumberPeaks` by repeatedly deleting the
/// peaks equal to the minimum.
fn reduce_by_min(mzs: &mut Vec<f64>, intensities: &mut Vec<f64>) {
    while intensities.len() > MAX_NUMBER_PEAKS {
        // std::min_element: first smallest
        let mut min = intensities[0];
        for &y in &intensities[1..] {
            if y < min {
                min = y;
            }
        }
        let del: Vec<usize> = intensities
            .iter()
            .enumerate()
            .filter(|&(_, &y)| y == min)
            .map(|(i, _)| i)
            .collect();
        if del.is_empty() {
            // only possible with a NaN minimum; pwiz loops forever
            break;
        }
        erase_indices(mzs, intensities, del);
    }
}

/// m/z and intensity data of a spectrum; pwiz dereferences the arrays
/// unchecked, so a missing array fails closed.
fn mz_intensity(s: &Spectrum, what: &str) -> rawbridge_msdata::model::Result<(Vec<f64>, Vec<f64>)> {
    match (s.get_mz_array(), s.get_intensity_array()) {
        (Some(mz), Some(intensity)) => {
            crate::peak_filter::require_mz_order("turbocharger", s)?;
            Ok((mz.data.clone(), intensity.data.clone()))
        }
        _ => Err(runtime(format!(
            "[SpectrumList_chargeFromIsotope] {what} spectrum {} has no m/z or intensity array (pwiz dereferences a null array here)",
            s.identity.id
        ))),
    }
}

/// pwiz `instantiatePeakPicker`: CWT picker (snr 0, mzTol 0.05) on MS level 1.
fn cwt_peak_picker(
    spectra: Vec<SpectrumPtr>,
    fixed_peaks_keep: i32,
) -> Result<SpectrumListPeakPicker> {
    let simple: SpectrumListPtr = Arc::new(SpectrumListSimple { spectra, dp: None });
    let ms_levels_to_centroid = IntegerSet::parsed("1")?;
    let snr = 0.0;
    let mz_tol = 0.05;
    Ok(SpectrumListPeakPicker::new(
        simple,
        Some(Arc::new(CwtPeakDetector::new(
            snr,
            fixed_peaks_keep,
            mz_tol,
            false,
        ))),
        ms_levels_to_centroid,
    ))
}

/// pwiz `SpectrumList_ChargeFromIsotope`.
pub struct SpectrumListChargeFromIsotope {
    base: SpectrumListWrapper,
    max_charge: i32,
    min_charge: i32,
    parents_before: i32,
    parents_after: i32,
    default_charge_max: i32,
    default_charge_min: i32,
    default_isolation_width: f64,
    simulated_sses: Vec<f64>,
    simulated_kls: Vec<f64>,
    simulated_intensity_rank_sum: Vec<i32>,
    ms1_retention_times: Vec<RtimeMap>,
}

impl SpectrumListChargeFromIsotope {
    /// pwiz constructor (`msd.run.spectrumListPtr` is `inner`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inner: SpectrumListPtr,
        max_charge: i32,
        min_charge: i32,
        parents_before: i32,
        parents_after: i32,
        isolation_width: f64,
        default_charge_max: i32,
        default_charge_min: i32,
    ) -> Result<Self> {
        // the same seed ensures consistency between runs
        let mut rng = Rand::new(1234);

        let mut this = SpectrumListChargeFromIsotope {
            base: SpectrumListWrapper::new(inner),
            max_charge,
            min_charge,
            parents_before,
            parents_after,
            default_charge_max,
            default_charge_min,
            default_isolation_width: isolation_width,
            simulated_sses: Vec::new(),
            simulated_kls: Vec::new(),
            simulated_intensity_rank_sum: Vec::new(),
            ms1_retention_times: Vec::new(),
        };
        let n_charges = max_charge - min_charge + 1;

        this.get_ms1_retention_times()?;
        let survey_cnt = this.ms1_retention_times.len();
        let final_retention_time = this.ms1_retention_times[survey_cnt - 1].rtime;

        this.simulate_sse(&mut rng, n_charges);
        this.simulate_kl(&mut rng, final_retention_time, survey_cnt.min(9))?;
        this.simulate_tot_intensity(&mut rng);
        Ok(this)
    }

    fn inner(&self) -> &SpectrumListPtr {
        &self.base.inner
    }

    /// pwiz `getMS1RetentionTimes`.
    fn get_ms1_retention_times(&mut self) -> rawbridge_msdata::model::Result<()> {
        let n_scans = self.inner().size();
        let mut times = Vec::with_capacity(n_scans);
        for i in 0..n_scans {
            // FullMetadata avoids invoking nested filters unnecessarily
            let s = self
                .inner()
                .spectrum_with_detail(i, DetailLevel::FullMetadata)?;

            // Waters: function number; Thermo: msLevel; Agilent: always zero;
            // AB Sciex: experiment number (MS1 is experiment 1)
            let Some(scan) = s.scan_list.scans.first().filter(|scan| !scan.empty()) else {
                return Err(runtime(
                    "SpectrumList_chargeFromIsotope: no scanEvent present in raw data!",
                ));
            };
            let scan_config: i32 = scan.cv_param(MS_preset_scan_configuration).value_as()?;
            if scan_config == 0 {
                let level: i32 = s.cv_param(MS_ms_level).value_as()?;
                if level != 1 {
                    continue;
                }
            } else if scan_config != 1 {
                continue;
            }

            let r_time = scan.cv_param(MS_scan_start_time).time_in_seconds()?;
            times.push(RtimeMap {
                rtime: r_time,
                index_map: i,
            });
        }
        if times.is_empty() {
            return Err(runtime(
                "[SpectrumList_chargeFromIsotope] No survey scan found!",
            ));
        }
        // generally already sorted, but just in case
        msvc_sort(&mut times, &mut |a: &RtimeMap, b: &RtimeMap| {
            a.rtime < b.rtime
        });
        self.ms1_retention_times = times;
        Ok(())
    }

    /// pwiz `simulateSSE`: null distribution of the summed squared m/z error.
    fn simulate_sse(&mut self, rng: &mut Rand, n_charges: i32) {
        let n_charges_u = n_charges.max(0) as usize;
        self.simulated_sses = vec![0.0; N_SAMPLES * n_charges_u * N_ISOTOPE_PEAK_POSSIBILITIES];
        for i in 0..N_ISOTOPE_PEAK_POSSIBILITIES {
            let chain_length = i + MIN_ISOTOPE_PEAKS;
            for w in 0..n_charges_u {
                let charge = f64::from(self.min_charge + w as i32);
                let mut spacings = vec![0.0; N_SAMPLES];
                for spacing in spacings.iter_mut() {
                    let mut mz_points = vec![0.0; chain_length];
                    let mut average_monoisotope = 0.0;
                    for (k, point) in mz_points.iter_mut().enumerate().skip(1) {
                        let theoretical_mz = k as f64 * MASS_NEUTRON / charge;
                        // between -mzTol and +mzTol
                        let random_var = -MZ_TOL
                            + (f64::from(rng.next()) / f64::from(msvc::RAND_MAX)) * 2.0 * MZ_TOL;
                        *point = theoretical_mz + random_var;
                        average_monoisotope += random_var;
                    }
                    average_monoisotope /= chain_length as f64;

                    let mut sse = 0.0;
                    for (k, &point) in mz_points.iter().enumerate() {
                        let d = average_monoisotope - (point - k as f64 * MASS_NEUTRON / charge);
                        sse += d * d;
                    }
                    *spacing = sse;
                }
                msvc_sort(&mut spacings, &mut |a: &f64, b: &f64| a < b);
                let start_index = i * n_charges_u * N_SAMPLES + w * N_SAMPLES;
                self.simulated_sses[start_index..start_index + N_SAMPLES]
                    .copy_from_slice(&spacings);
            }
        }
    }

    /// pwiz `simulateKL`: null distribution of the K-L score from random
    /// windows of up to nine CWT-picked survey scans.
    fn simulate_kl(
        &mut self,
        rng: &mut Rand,
        final_retention_time: f64,
        n_ms1_sims: usize,
    ) -> Result<()> {
        // grab nine survey scans from which to perform simulations
        let mut nine_ms1_indices = Vec::with_capacity(n_ms1_sims);
        for i in 1..=n_ms1_sims {
            let r_time = i as f64 * final_retention_time / (n_ms1_sims + 1) as f64;
            let i1 = upper_bound(&self.ms1_retention_times, |m| m.rtime > r_time);
            let nearest = i1.saturating_sub(1);
            nine_ms1_indices.push(self.ms1_retention_times[nearest].index_map);
        }

        self.simulated_kls = vec![0.0; N_ISOTOPE_PEAK_POSSIBILITIES * N_SAMPLES];
        let mut spectra = Vec::with_capacity(nine_ms1_indices.len());
        for &i in &nine_ms1_indices {
            spectra.push(self.inner().spectrum(i, true)?);
        }
        let picker = cwt_peak_picker(spectra, 0)?;
        let number_intense_peaks = 200;
        let mut all_mz = Vec::new();
        let mut all_intensity = Vec::new();
        let mut most_intense_peaks: Vec<Vec<usize>> = Vec::new();
        for i in 0..nine_ms1_indices.len() {
            let s = picker.spectrum(i, true)?;
            let (mzs, intensities) = mz_intensity(&s, "survey")?;
            let mut sorted = intensities.clone();
            msvc_sort(&mut sorted, &mut |a: &f64, b: &f64| a < b);
            let mut intensity_cutoff = 0.0;
            if sorted.len() >= number_intense_peaks {
                intensity_cutoff = sorted[intensities.len() - number_intense_peaks];
            }
            let high: Vec<usize> = intensities
                .iter()
                .enumerate()
                .filter(|&(_, &y)| y >= intensity_cutoff)
                .map(|(j, _)| j)
                .collect();
            all_mz.push(mzs);
            all_intensity.push(intensities);
            most_intense_peaks.push(high);
        }

        let n_charges = (self.max_charge - self.min_charge + 1).max(0) as usize;
        for j in 0..N_ISOTOPE_PEAK_POSSIBILITIES {
            let chain_length = j + MIN_ISOTOPE_PEAKS;
            let mut kl_scores = vec![0.0; N_SAMPLES];
            for kl in kl_scores.iter_mut() {
                // get a random spectrum
                let random_spectrum = rand_mod(rng, n_ms1_sims, "the survey scan list")?;
                let peak_mzs = &all_mz[random_spectrum];
                let peak_intensities = &all_intensity[random_spectrum];
                let intense = &most_intense_peaks[random_spectrum];
                let random_peak_index =
                    rand_mod(rng, intense.len(), "the survey scan's peak list")?;
                let target_mz_value = peak_mzs[intense[random_peak_index]];

                let mut lower = lower_bound(peak_mzs, |&x| {
                    x < target_mz_value - self.default_isolation_width
                });
                if lower == peak_mzs.len() {
                    lower = 0; // value out of bounds
                }
                let mut upper = lower_bound(peak_mzs, |&x| {
                    x < target_mz_value + self.default_isolation_width + UPPER_LIMIT_PADDING
                });
                if upper == peak_mzs.len() {
                    upper = peak_mzs.len() - 1; // value out of bounds
                }
                if lower > upper {
                    // vector::assign of a reversed range
                    return Err(FilterError::runtime("vector too long"));
                }
                let mut window_mz = peak_mzs[lower..upper].to_vec();
                // possible if we chose the last peak of the spectrum and there is nothing around it
                if window_mz.is_empty() {
                    *kl = 100.0; // a really bad KL score
                    continue;
                }
                let mut window_intensity = peak_intensities[lower..upper].to_vec();

                // remove zero-intensity peaks, which lead to NaN K-L scores
                let mut w = 0;
                while w < window_intensity.len() {
                    if window_intensity[w] == 0.0 {
                        window_intensity.remove(w);
                        window_mz.remove(w);
                    } else {
                        w += 1;
                    }
                }

                // filter the peaks
                while window_intensity.len() > MAX_NUMBER_PEAKS {
                    let before = window_intensity.len();
                    delete_low_and_min(&mut window_mz, &mut window_intensity);
                    if window_intensity.len() == before {
                        break; // only with NaN intensities; pwiz loops forever
                    }
                }

                let window_size = window_intensity.len();
                let charge = rand_mod(rng, n_charges, "the charge range")? as i32 + self.min_charge;
                let mut random_indices = Vec::with_capacity(chain_length);
                for _ in 0..chain_length {
                    random_indices.push(rand_mod(rng, window_size, "the K-L simulation window")?);
                }
                msvc_sort(&mut random_indices, &mut |a: &usize, b: &usize| a < b);
                let local_chain = IsotopeChain {
                    charge,
                    index_list: random_indices,
                    parent_index: 0,
                };
                *kl = get_kl_score(&local_chain, &window_mz, &window_intensity)?;
            }
            msvc_sort(&mut kl_scores, &mut |a: &f64, b: &f64| a < b);
            let start_index = j * N_SAMPLES;
            self.simulated_kls[start_index..start_index + N_SAMPLES].copy_from_slice(&kl_scores);
        }
        Ok(())
    }

    /// pwiz `simulateTotIntensity`: null distribution of intensity rank sums,
    /// enumerated when there are fewer than `nSamples` combinations.
    fn simulate_tot_intensity(&mut self, rng: &mut Rand) {
        let peak_number = MAX_NUMBER_PEAKS - MIN_NUMBER_PEAKS + 1;
        self.simulated_intensity_rank_sum =
            vec![0; N_ISOTOPE_PEAK_POSSIBILITIES * N_SAMPLES * peak_number];
        for n_peaks in MIN_NUMBER_PEAKS..=MAX_NUMBER_PEAKS {
            let max_random_rank = n_peaks;
            for w in 0..N_ISOTOPE_PEAK_POSSIBILITIES {
                let chain_length = w + MIN_ISOTOPE_PEAKS;
                if chain_length > n_peaks {
                    break;
                }
                let combinations = if n_peaks > 40 && chain_length > 2 {
                    N_SAMPLES as i32
                } else {
                    n_choose_k(n_peaks as i32, chain_length as i32)
                };
                let sample_size = (combinations.max(0) as usize).min(N_SAMPLES);
                let mut intensity_rank_sum = vec![0i32; sample_size];
                if combinations >= N_SAMPLES as i32 {
                    // sample nSamples random combinations
                    for sum in intensity_rank_sum.iter_mut() {
                        for _ in 0..chain_length {
                            *sum += (rng.next() as usize % max_random_rank + 1) as i32;
                        }
                    }
                } else {
                    // enumerate all combinations (order is irrelevant: sorted below)
                    let mut cnt = 0;
                    enumerate_rank_sums(n_peaks, chain_length, 0, 0, &mut |sum| {
                        intensity_rank_sum[cnt] = sum;
                        cnt += 1;
                    });
                }
                msvc_sort(&mut intensity_rank_sum, &mut |a: &i32, b: &i32| a < b);
                let start_index =
                    (n_peaks - MIN_NUMBER_PEAKS) * N_ISOTOPE_PEAK_POSSIBILITIES * N_SAMPLES
                        + w * N_SAMPLES;
                self.simulated_intensity_rank_sum[start_index..start_index + sample_size]
                    .copy_from_slice(&intensity_rank_sum);
            }
        }
    }

    /// pwiz `getParentIndices`.
    fn get_parent_indices(&self, r_time: f64) -> Vec<usize> {
        let mut parents = Vec::new();
        let ms1 = &self.ms1_retention_times;
        if ms1.is_empty() {
            return parents;
        }
        let i1 = upper_bound(ms1, |m| m.rtime > r_time);
        let mut nearest = i1 as isize - 1;
        if i1 == 0 {
            nearest = 0;
        }
        let mut parent_cnt = 0;
        while nearest >= 0 && parent_cnt < self.parents_before {
            parents.push(ms1[nearest as usize].index_map);
            nearest -= 1;
            parent_cnt += 1;
        }
        let mut nearest = i1;
        parent_cnt = 0;
        while nearest < ms1.len() && parent_cnt < self.parents_after {
            parents.push(ms1[nearest].index_map);
            nearest += 1;
            parent_cnt += 1;
        }
        parents
    }

    /// pwiz `getParentPeaks`: peaks of each parent scan in the isolation
    /// window (plus padding for heavier isotopes).
    fn get_parent_peaks(
        &self,
        parents: &[usize],
        target_iso_mz: f64,
        lower_iso_width: f64,
        upper_iso_width: f64,
    ) -> Result<PeakLists> {
        let mut all_mzs = Vec::with_capacity(parents.len());
        let mut all_intensities = Vec::with_capacity(parents.len());
        for &parent in parents {
            let s_survey = self
                .inner()
                .spectrum_with_detail(parent, DetailLevel::FullMetadata)?;
            let centroided = s_survey
                .cv_params
                .iter()
                .any(|p| *p == MS_centroid_spectrum);

            let (mut mzs, mut intensities) = if centroided {
                // already centroided: just grab the peaks in the isolation window
                let s_par = self.inner().spectrum(parent, true)?;
                let (mut mzs, mut intensities) = mz_intensity(&s_par, "survey")?;
                if mzs.len() != intensities.len() {
                    return Err(FilterError::runtime(format!(
                        "[SpectrumList_chargeFromIsotope] survey spectrum {} has m/z and intensity arrays of different lengths (pwiz reads past an array here)",
                        s_par.identity.id
                    )));
                }
                let del: Vec<usize> = (0..intensities.len())
                    .filter(|&j| {
                        mzs[j] < target_iso_mz - lower_iso_width
                            || mzs[j] > target_iso_mz + upper_iso_width + UPPER_LIMIT_PADDING
                    })
                    .collect();
                erase_indices(&mut mzs, &mut intensities, del);
                (mzs, intensities)
            } else {
                // CWT peak picking of the window; an additional padding on the
                // right checks for heavy isotopes
                let picker = self.window_peak_picker(
                    parent,
                    target_iso_mz,
                    lower_iso_width,
                    upper_iso_width + UPPER_LIMIT_PADDING,
                )?;
                let s_par = picker.spectrum(0, true)?;
                let (mut mzs, mut intensities) = mz_intensity(&s_par, "picked survey")?;
                delete_low_and_min(&mut mzs, &mut intensities);
                (mzs, intensities)
            };
            reduce_by_min(&mut mzs, &mut intensities);
            all_mzs.push(mzs);
            all_intensities.push(intensities);
        }
        Ok((all_mzs, all_intensities))
    }

    /// pwiz `instantiatePeakPicker(indices, targetIsoMZ, lowerIsoWidth, upperIsoWidth)`:
    /// a one-spectrum profile list holding the parent's points in the window.
    fn window_peak_picker(
        &self,
        parent: usize,
        target_iso_mz: f64,
        lower_iso_width: f64,
        upper_iso_width: f64,
    ) -> Result<SpectrumListPeakPicker> {
        let s_parent = self.inner().spectrum(parent, true)?;
        let (parent_mz, parent_intensity) = mz_intensity(&s_parent, "survey")?;
        let mut lower = lower_bound(&parent_mz, |&x| x < target_iso_mz - lower_iso_width);
        if lower == parent_mz.len() {
            lower = 0;
        }
        let upper = lower_bound(&parent_mz, |&x| x < target_iso_mz + upper_iso_width);
        let upper = if upper == parent_mz.len() {
            match upper.checked_sub(1) {
                Some(u) => u,
                // pwiz assigns [begin, begin - 1): std::length_error
                None => return Err(FilterError::runtime("vector too long")),
            }
        } else {
            upper
        };
        if lower > upper {
            return Err(FilterError::runtime("vector too long"));
        }
        let (summed_mz, summed_intensity) = if upper - lower > 1 {
            if parent_intensity.len() < upper {
                return Err(FilterError::runtime(format!(
                    "[SpectrumList_chargeFromIsotope] survey spectrum {} has fewer intensity than m/z values (pwiz reads past the intensity array here)",
                    s_parent.identity.id
                )));
            }
            (
                parent_mz[lower..upper].to_vec(),
                parent_intensity[lower..upper].to_vec(),
            )
        } else {
            (Vec::new(), Vec::new())
        };

        let mut p_spec = Spectrum::default();
        p_spec.identity.index = 0;
        p_spec.set_value(MS_ms_level, 1);
        p_spec.set_cv(MS_profile_spectrum);
        let mut mz_array = BinaryDataArray::default();
        mz_array.set(MS_m_z_array, "", MS_m_z);
        mz_array.data = summed_mz;
        let mut intensity_array = BinaryDataArray::default();
        intensity_array.set(MS_intensity_array, "", MS_number_of_detector_counts);
        intensity_array.data = summed_intensity;
        p_spec.default_array_length = mz_array.data.len();
        p_spec.binary_data_array_ptrs.push(Arc::new(mz_array));
        p_spec
            .binary_data_array_ptrs
            .push(Arc::new(intensity_array));

        cwt_peak_picker(vec![Arc::new(p_spec)], MAX_NUMBER_PEAKS as i32)
    }

    // index loops mirror pwiz, which indexes several parallel arrays
    #[allow(clippy::needless_range_loop)]
    fn process(&self, index: usize) -> Result<SpectrumPtr> {
        let mut s = self.inner().spectrum(index, true)?;

        // return non-MS/MS as-is
        if s.cv_param_child(MS_spectrum_type) != MS_MSn_spectrum {
            return Ok(s);
        }
        // return MS1 as-is
        if !s.has_cv_param(MS_ms_level) || s.cv_param(MS_ms_level).value_as::<i32>()? < 2 {
            return Ok(s);
        }
        // return peakless spectrum as-is
        if s.default_array_length == 0 {
            return Ok(s);
        }
        // return precursorless MS/MS as-is
        if s.precursors.is_empty() || s.precursors[0].selected_ions.is_empty() {
            return Ok(s);
        }

        let r_time = match s.scan_list.scans.first() {
            Some(scan) => scan.cv_param(MS_scan_start_time).time_in_seconds()?,
            None => {
                return Err(FilterError::runtime(format!(
                    "[SpectrumList_chargeFromIsotope] spectrum {} has no scan (pwiz reads scanList.scans[0] unchecked)",
                    s.identity.id
                )));
            }
        };

        let spectrum = Arc::make_mut(&mut s);
        // use first selected ion in first precursor
        let precursor = &mut spectrum.precursors[0];

        // erase any existing charge-state-related cvParams
        let possible_charge_states = IntegerSet::new();
        {
            let selected_ion = &mut precursor.selected_ions[0];
            let mut kept = Vec::with_capacity(selected_ion.cv_params.len());
            for p in std::mem::take(&mut selected_ion.cv_params) {
                if p.cvid == MS_charge_state || p.cvid == MS_possible_charge_state {
                    // OVERRIDE is always true in pwiz (and some files have a bogus "0")
                    if OVERRIDE || p.value == "0" {
                        selected_ion.user_params.push(UserParam::new(
                            "old charge state",
                            p.value.clone(),
                            "",
                            CVID_Unknown,
                        ));
                        continue;
                    }
                }
                kept.push(p);
            }
            selected_ion.cv_params = kept;
        }

        let precursor_mz: f64 = precursor.selected_ions[0]
            .cv_param(MS_selected_ion_m_z)
            .value_as()?;
        let n_possible_charge_states = (self.max_charge - self.min_charge + 1).max(0) as usize;

        // bounds of the precursor isolation window
        let iw = &precursor.isolation_window;
        let upper_iso_width: f64 = iw.cv_param(MS_isolation_window_upper_offset).value_as()?;
        let upper_iso_width = if upper_iso_width > 0.0 {
            upper_iso_width
        } else {
            self.default_isolation_width
        };
        let lower_iso_width: f64 = iw.cv_param(MS_isolation_window_lower_offset).value_as()?;
        let lower_iso_width = if lower_iso_width > 0.0 {
            lower_iso_width
        } else {
            self.default_isolation_width
        };
        let target_iso_mz: f64 = iw.cv_param(MS_isolation_window_target_m_z).value_as()?;
        let target_iso_mz = if target_iso_mz > 0.0 {
            target_iso_mz
        } else {
            precursor_mz
        };

        let parent_index = self.get_parent_indices(r_time);

        let mut all_scores: Vec<ScoreChain> = Vec::new();
        let mut all_chains: Vec<IsotopeChain> = Vec::new();
        let mut all_chains_cnt = 0usize;
        let mut assigned_charge = 0;
        let mut assigned_mz = target_iso_mz;

        let (all_mzs, all_intensities) = self.get_parent_peaks(
            &parent_index,
            target_iso_mz,
            lower_iso_width,
            upper_iso_width,
        )?;

        // build isotope chains in each parent's peaks and score them
        for i in 0..parent_index.len() {
            let peak_mzs = &all_mzs[i];
            let peak_intensities = &all_intensities[i];
            let n_peaks = peak_mzs.len();
            let mut sorted_peak_intensities = peak_intensities.clone();
            msvc_sort(&mut sorted_peak_intensities, &mut |a: &f64, b: &f64| a < b);

            let mut chains: Vec<IsotopeChain> = Vec::new();
            if n_peaks > 1 {
                for j in 0..n_peaks {
                    // don't let the monoisotope move outside the isolation width
                    if peak_mzs[j] > target_iso_mz + upper_iso_width {
                        break;
                    }
                    for k in j + 1..n_peaks {
                        let mz_diff = peak_mzs[k] - peak_mzs[j];
                        if mz_diff > MASS_NEUTRON + MZ_TOL {
                            break; // later peaks are spaced too far
                        }
                        let recip = MASS_NEUTRON / mz_diff;
                        let possible_charge = trunc_to_i32(recip + 0.50);
                        if possible_charge > self.max_charge || possible_charge < self.min_charge {
                            continue;
                        }
                        if (MASS_NEUTRON / f64::from(possible_charge) - mz_diff).abs() < MZ_TOL {
                            // connect to previous chains ending at j
                            let wend = chains.len();
                            for w in 0..wend {
                                if possible_charge != chains[w].charge {
                                    continue;
                                }
                                if chains[w].index_list.len() >= MAX_ISOTOPE_PEAKS {
                                    continue;
                                }
                                if *chains[w].index_list.last().expect("chains have 2+ peaks") == j
                                {
                                    // keep a copy of the shorter chain, then extend
                                    let copy = chains[w].clone();
                                    chains.push(copy);
                                    chains[w].index_list.push(k);
                                }
                            }
                            // also create a new chain of length 2
                            chains.push(IsotopeChain {
                                charge: possible_charge,
                                index_list: vec![j, k],
                                parent_index: i,
                            });
                        }
                    }
                }
            }

            // drop chains that are not the required length
            chains.retain(|c| !(c.charge > 4 && c.index_list.len() < 3));

            let mut scores = vec![ScoreChain::default(); chains.len()];
            if !chains.is_empty() {
                for (j, chain) in chains.iter().enumerate() {
                    let len = chain.index_list.len();

                    // relative intensity score: K-L divergence from a Poisson model
                    let kl_score = get_kl_score(chain, peak_mzs, peak_intensities)?;
                    let start_index = (len - MIN_ISOTOPE_PEAKS) * N_SAMPLES;
                    let sim = &self.simulated_kls[start_index..start_index + N_SAMPLES - 1];
                    let kl_vector_index = upper_bound(sim, |&x| kl_score < x);
                    scores[j].intensity_pvalue =
                        (kl_vector_index + 1) as f64 / (N_SAMPLES + 1) as f64;

                    // average monoisotopic m/z from the chain's positions
                    let charge = f64::from(chain.charge);
                    let mut average = 0.0;
                    for (k, &idx) in chain.index_list.iter().enumerate() {
                        average += peak_mzs[idx] - k as f64 * MASS_NEUTRON / charge;
                    }
                    average /= len as f64;
                    // summed squared error relative to that average
                    let mut sse = 0.0;
                    for (k, &idx) in chain.index_list.iter().enumerate() {
                        let d = average - (peak_mzs[idx] - k as f64 * MASS_NEUTRON / charge);
                        sse += d * d;
                    }
                    let start_index =
                        (len - MIN_ISOTOPE_PEAKS) * n_possible_charge_states * N_SAMPLES
                            + (chain.charge - self.min_charge) as usize * N_SAMPLES;
                    let sim = &self.simulated_sses[start_index..start_index + N_SAMPLES - 1];
                    let mz_vector_index = upper_bound(sim, |&x| sse < x);

                    // sum of intensity ranks
                    if n_peaks > MAX_NUMBER_PEAKS {
                        return Err(FilterError::runtime(
                            "[SpectrumList_chargeFromIsotope] nPeaks exceeds maxNumberPeaks for scoring.",
                        ));
                    }
                    let mut intensity_sum_rank: i64 = 0;
                    for &idx in &chain.index_list {
                        let intensity = peak_intensities[idx];
                        let i1 = upper_bound(&sorted_peak_intensities, |&x| intensity < x);
                        let rank = i1 as i64 - 1;
                        intensity_sum_rank += n_peaks as i64 - rank;
                    }
                    let start_index =
                        (n_peaks - MIN_NUMBER_PEAKS) * N_ISOTOPE_PEAK_POSSIBILITIES * N_SAMPLES
                            + (len - MIN_ISOTOPE_PEAKS) * N_SAMPLES;
                    // samples generated when N choose k was below nSamples
                    let combos = if n_peaks > 40 && len > 2 {
                        N_SAMPLES
                    } else {
                        let combinations = n_choose_k(n_peaks as i32, len as i32).max(0) as usize;
                        combinations.min(N_SAMPLES)
                    };
                    let sim =
                        &self.simulated_intensity_rank_sum[start_index..start_index + combos - 1];
                    let intensity_sum_vector_index =
                        upper_bound(sim, |&x| intensity_sum_rank < i64::from(x));

                    scores[j].mz_pvalue = (mz_vector_index + 1) as f64 / (N_SAMPLES + 1) as f64;
                    // no +1 here: the top rank sum cannot be beaten
                    scores[j].intensity_sum_pvalue =
                        intensity_sum_vector_index as f64 / combos as f64;
                    scores[j].overall_pvalue = scores[j].mz_pvalue
                        * scores[j].intensity_pvalue
                        * scores[j].intensity_sum_pvalue;
                    scores[j].chain_index = all_chains_cnt;
                    all_chains_cnt += 1;
                }
                all_chains.extend(chains);
                all_scores.extend(scores);
            }
        }

        if !all_scores.is_empty() {
            msvc_sort(&mut all_scores, &mut |a: &ScoreChain, b: &ScoreChain| {
                a.mz_pvalue < b.mz_pvalue
            });
            for (j, sc) in all_scores.iter_mut().enumerate() {
                sc.mz_rank = j as i32 + 1;
            }
            msvc_sort(&mut all_scores, &mut |a: &ScoreChain, b: &ScoreChain| {
                a.intensity_pvalue < b.intensity_pvalue
            });
            for (j, sc) in all_scores.iter_mut().enumerate() {
                sc.intensity_rank = j as i32 + 1;
            }
            msvc_sort(&mut all_scores, &mut |a: &ScoreChain, b: &ScoreChain| {
                a.intensity_sum_pvalue < b.intensity_sum_pvalue
            });
            for (j, sc) in all_scores.iter_mut().enumerate() {
                sc.intensity_sum_rank = j as i32 + 1;
            }
            for sc in all_scores.iter_mut() {
                sc.sum_ranks = sc.mz_rank + sc.intensity_rank + sc.intensity_sum_rank;
            }
            // sorting by the sum of ranks works better than the overall p-value
            msvc_sort(&mut all_scores, &mut |a: &ScoreChain, b: &ScoreChain| {
                a.sum_ranks < b.sum_ranks
            });

            let score_list_length = all_scores.len();
            let jend = score_list_length.min(N_CHAINS_CHECK);
            let mut j = 0;
            let mut best_chain_index: Option<usize> = None;
            while j < jend {
                if all_scores[j].intensity_pvalue < SIG_VAL {
                    best_chain_index = Some(all_scores[j].chain_index);
                    break;
                }
                j += 1;
            }

            if let Some(mut best) = best_chain_index {
                let mz_tol_parts = 100.0 / 1_000_000.0; // 100 ppm
                // search for a longer version of the chain: x-y-z matches
                // w-x-y-z and w-x-y; at least two m/z values must match
                let mut update_chain = true;
                while update_chain {
                    update_chain = false;
                    for k in j + 1..jend {
                        if all_scores[k].intensity_pvalue > SIG_VAL {
                            continue;
                        }
                        let map_index_k = all_scores[k].chain_index;
                        let large = &all_chains[map_index_k];
                        let small = &all_chains[best];
                        if small.charge != large.charge {
                            continue;
                        }
                        if large.index_list.len() < 3 {
                            continue;
                        }
                        let epsilon =
                            mz_tol_parts * all_mzs[large.parent_index][large.index_list[0]];
                        let mut related_chains = true;
                        for w in 0..2 {
                            let small_chain_mz = all_mzs[small.parent_index][small.index_list[w]];
                            let large_chain_mz =
                                all_mzs[large.parent_index][large.index_list[w + 1]];
                            if (small_chain_mz - large_chain_mz).abs() > epsilon {
                                related_chains = false;
                                break;
                            }
                        }
                        if related_chains {
                            update_chain = true;
                            best = map_index_k;
                            j = k;
                            break;
                        }
                    }
                }
                let chain = &all_chains[best];
                assigned_charge = chain.charge;
                assigned_mz = all_mzs[chain.parent_index][chain.index_list[0]];
            }
        }

        // pwiz erases possible charge states here only when it kept some
        // (never: OVERRIDE is true, so possibleChargeStates stays empty)
        let selected_ion = &mut precursor.selected_ions[0];
        if assigned_charge != 0 {
            // output single charge and m/z value
            let cvid = if OVERRIDE {
                MS_charge_state
            } else {
                MS_possible_charge_state
            };
            selected_ion
                .cv_params
                .push(CVParam::with_value(cvid, assigned_charge));
            selected_ion.set_value(MS_selected_ion_m_z, assigned_mz);
        } else if self.default_charge_min > 0 {
            // output default charges, if requested by user
            for z in self.default_charge_min..=self.default_charge_max {
                if !possible_charge_states.contains(z) && z != 1 {
                    selected_ion
                        .cv_params
                        .push(CVParam::with_value(MS_possible_charge_state, z));
                }
            }
        }
        Ok(s)
    }
}

/// Calls `f` with the rank sum (1-based positions) of every `k`-subset of `n`.
fn enumerate_rank_sums(n: usize, k: usize, start: usize, sum: i32, f: &mut dyn FnMut(i32)) {
    if k == 0 {
        f(sum);
        return;
    }
    for p in start..=n - k {
        enumerate_rank_sums(n, k - 1, p + 1, sum + p as i32 + 1, f);
    }
}

impl SpectrumList for SpectrumListChargeFromIsotope {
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
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.process(index)
            .map_err(|e| runtime(e.what().to_string()))
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// pwiz `lexical_cast<T>(paramVal)` behind a `user_error` message.
fn parse_value<T: LexicalCast>(val: &str, msg: &str) -> Result<T> {
    T::lexical_cast(val).map_err(|_| FilterError::user(msg))
}

/// pwiz `filterCreator_chargeFromIsotope`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    const P: &str = "[filterCreator_turbocharger] ";
    let mut max_charge = 8;
    let mut min_charge = 1;
    let mut precursors_before = 2;
    let mut precursors_after = 0;
    let mut isolation_width = 1.25;
    let mut default_charge_max = 0;
    let mut default_charge_min = 0;

    // istringstream >> string
    for next_str in arg
        .split(|c: char| c.is_ascii() && is_space(c as u8))
        .filter(|t| !t.is_empty())
    {
        let Some(eq) = next_str.rfind('=') else {
            return Err(FilterError::user(format!(
                "{P}= sign required after keyword argument: {next_str}"
            )));
        };
        let keyword = &next_str[..eq];
        let param_val = &next_str[eq + 1..];
        let is = |name: &str| keyword.eq_ignore_ascii_case(name);

        if is("minCharge") {
            min_charge = parse_value(
                param_val,
                &format!("{P}An integer must follow the minCharge argument."),
            )?;
            if min_charge < 0 {
                return Err(FilterError::user(format!(
                    "{P}minCharge must be a positive integer."
                )));
            }
        } else if is("maxCharge") {
            max_charge = parse_value(
                param_val,
                &format!("{P}An integer must follow the maxCharge argument."),
            )?;
            if max_charge < 0 {
                return Err(FilterError::user(format!(
                    "{P}maxCharge must be a positive integer."
                )));
            }
        } else if is("precursorsBefore") {
            precursors_before = parse_value(
                param_val,
                &format!("{P}An integer must follow the precursorsBefore argument."),
            )?;
            if precursors_before < 0 {
                return Err(FilterError::user(format!(
                    "{P}precursorsBefore must be a positive integer."
                )));
            }
        } else if is("precursorsAfter") {
            precursors_after = parse_value(
                param_val,
                &format!("{P}An integer must follow the precursorsAfter argument."),
            )?;
            if precursors_after < 0 {
                return Err(FilterError::user(format!(
                    "{P}precursorsAfter must be a positive integer."
                )));
            }
        } else if is("halfIsoWidth") {
            isolation_width = parse_value(
                param_val,
                &format!("{P}A numeric value must follow the halfIsoWidth argument."),
            )?;
            if isolation_width <= 0.0 {
                return Err(FilterError::user(format!(
                    "{P}halfIsoWidth must be positive."
                )));
            }
        } else if is("defaultMinCharge") {
            default_charge_min = parse_value(
                param_val,
                &format!("{P}An integer must follow the defaultChargeMin argument."),
            )?;
            if default_charge_min < 0 {
                return Err(FilterError::user(format!(
                    "{P}defaultChargeMin must be a positive integer."
                )));
            }
        } else if is("defaultMaxCharge") {
            default_charge_max = parse_value(
                param_val,
                &format!("{P}An integer must follow the defaultChargeMax argument."),
            )?;
            if default_charge_max < 0 {
                return Err(FilterError::user(format!(
                    "{P}defaultChargeMax must be a positive integer."
                )));
            }
        } else {
            return Err(FilterError::user(format!(
                "{P}Invalid keyword entered: {keyword}"
            )));
        }
    }

    // a few more sanity checks
    if min_charge > max_charge {
        return Err(FilterError::user(format!(
            "{P}maxCharge must be greater than or equal to minCharge."
        )));
    }
    if default_charge_min > default_charge_max {
        return Err(FilterError::user(format!(
            "{P}defaultMaxCharge must be greater than or equal to defaultMinCharge."
        )));
    }

    Ok(Arc::new(SpectrumListChargeFromIsotope::new(
        inner,
        max_charge,
        min_charge,
        precursors_before,
        precursors_after,
        isolation_width,
        default_charge_max,
        default_charge_min,
    )?))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "turbocharger",
    usage: "[minCharge=<minCharge>] [maxCharge=<maxCharge>] [precursorsBefore=<before>] [precursorsAfter=<after>] [halfIsoWidth=<half-width of isolation window>] [defaultMinCharge=<defaultMinCharge>] [defaultMaxCharge=<defaultMaxCharge>] [useVendorPeaks=<useVendorPeaks>]",
    details: "Predicts MSn spectrum precursor charge based on the isotopic distribution associated with the survey scan(s) of the selected precursor\n  <maxCharge> (default: 8) and <minCharge> (default 1): defines range of possible precursor charge states.\n  <before> (default: 2) and <after> (default 0): number of survey (MS1) scans to check for precursor isotopes, before and after a MS/MS in retention time.\n  <half-width of isolation window> (default: 1.25): half-width of the isolation window (in Th.) from which precursor is derived. Window is centered at target m/z with a total size of +/- the value entered.\n  <defaultMinCharge> (default: 0) and <defaultMaxCharge> (default: 0): in the event that no isotope is found in the isolation window, a range of charges between these two values will be assigned to the spectrum. If both values are left at zero, no charge will be assigned to the spectrum.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });
