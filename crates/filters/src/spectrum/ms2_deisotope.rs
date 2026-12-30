// Ported from ProteoWizard pwiz/analysis/spectrum_processing/MS2Deisotoper.hpp/.cpp and
// SpectrumListFactory.cpp (filterCreator_MS2Deisotope) at ed8dc8a (Apache-2.0). See NOTICE.

//! `MS2Deisotope [hi_res [mzTol=]] [Poisson [minCharge=] [maxCharge=]]`:
//! deisotopes MS2 spectra with the Markey method or a Poisson isotope model.
//!
//! As in pwiz, the tolerance is built before `hi_res` is parsed, so its default
//! is 0.5 in every mode (the help text's 0.01 for `hi_res` is never applied).

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::{
    SpectrumDataFilter, SpectrumListPeakFilter, keep_peaks, other_peak_arrays, require_mz_order,
};
use rawbridge_msdata::model::{
    LexicalCast, MS_MSn_spectrum, MS_intensity_array, MS_m_z_array, MS_ms_level,
    MS_wavelength_array, ProcessingMethod, Spectrum, SpectrumListPtr,
};
use std::sync::Arc;

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "MS2Deisotope",
    usage: "[hi_res [mzTol=<mzTol>]] [Poisson [minCharge=<minCharge>] [maxCharge=<maxCharge>]]",
    details: "Deisotopes ms2 spectra using the Markey method or a Poisson model.\n  For the Markey method, hi_res sets high resolution mode to \"false\" (the default) or \"true\".\n  <mzTol> sets the mz tolerance.  It defaults to .01 in high resoltion mode, otherwise it defaults to 0.5.\n  Poisson activates a Poisson model based on the relative intensity distribution.\n  <minCharge> (default: 1) and <maxCharge> (default: 3) define the charge search range within the Poisson deisotoper. (default: 1)",
};

/// pwiz `MS2Deisotoper::Config`. Only the tolerance's value is used, so the
/// `MZTolerance` (always m/z units here) is kept as its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// pwiz `matchingTolerance.value`.
    pub matching_tolerance: f64,
    /// pwiz `hires`.
    pub hires: bool,
    /// pwiz `poisson`.
    pub poisson: bool,
    /// pwiz `maxCharge`.
    pub max_charge: i32,
    /// pwiz `minCharge`.
    pub min_charge: i32,
}

impl Default for Config {
    /// pwiz `Config(MZTolerance(0.5), false, false, 3, 1)`.
    fn default() -> Self {
        Config {
            matching_tolerance: 0.5,
            hires: false,
            poisson: false,
            max_charge: 3,
            min_charge: 1,
        }
    }
}

/// pwiz `MS2Deisotoper` (a `SpectrumDataFilter`).
pub struct MS2Deisotoper {
    /// pwiz `params`.
    pub params: Config,
}

impl MS2Deisotoper {
    /// pwiz `MS2Deisotoper(Config)`.
    pub fn new(params: Config) -> Self {
        MS2Deisotoper { params }
    }
}

/// pwiz `isoChain`.
#[derive(Clone, Debug)]
struct IsoChain {
    charge: i32,
    index_list: Vec<usize>,
}

/// Markey deisotoping. pwiz: `FilterSpectrum::DeIsotopeLowRes`.
fn deisotope_low_res(
    params: &Config,
    mass_list: &mut Vec<f64>,
    intensities: &mut Vec<f64>,
    kept: &mut Vec<usize>,
) {
    #[derive(Clone, Copy)]
    struct IndexValuePair {
        val: f64,
        index: usize,
    }
    let mut pairs: Vec<IndexValuePair> = intensities
        .iter()
        .enumerate()
        .map(|(index, &val)| IndexValuePair { val, index })
        .collect();
    // pwiz overrides operator< with ">" to sort in descending order (std::sort)
    msvc_sort(&mut pairs, &mut |l, r| l.val > r.val);

    let tol = params.matching_tolerance;
    for (cur, ix) in pairs.iter().enumerate() {
        let cur_ix_val_pair = cur + 1;
        if intensities[ix.index] >= 0.0 {
            if params.hires {
                let mut i = ix.index + 1;
                while i < mass_list.len() && mass_list[i] - mass_list[ix.index] < (2.0 + tol) {
                    if intensities[i] < intensities[ix.index] {
                        intensities[i] = -1.0;
                    }
                    i += 1;
                }
            } else {
                for p in &pairs[cur_ix_val_pair..] {
                    let mass_diff = mass_list[p.index] - mass_list[ix.index];
                    if -mass_diff < tol && mass_diff < (2.0 + tol) {
                        intensities[p.index] = -1.0;
                    }
                }
            }
        }
    }

    // transform(intensities, massList -> massList, PropogateNulls)
    for (m, &i) in mass_list.iter_mut().zip(intensities.iter()) {
        if i < 0.0 {
            *m = i;
        }
    }
    let mut marks = intensities.iter();
    kept.retain(|_| marks.next().is_none_or(|&v| v >= 0.0 || v.is_nan()));
    // remove_if(less<double>(_, 0)): NaN is kept
    intensities.retain(|&v| v >= 0.0 || v.is_nan());
    mass_list.retain(|&v| v >= 0.0 || v.is_nan());
}

/// Poisson deisotoping (Breen et al. 2000; Bellew et al. 2006).
/// pwiz: `FilterSpectrum::DeIsotopePoisson`.
fn deisotope_poisson(
    params: &Config,
    mass_list: &mut Vec<f64>,
    intensities: &mut Vec<f64>,
    kept: &mut Vec<usize>,
) -> Result<()> {
    let n_peaks = mass_list.len();
    let mass_neutron = 1.00335; // massC13 - massC12
    let mz_tol_ppm = 100.0;
    let mz_tol_parts = mz_tol_ppm / 1000000.0;
    let (max_charge, min_charge) = (params.max_charge, params.min_charge);
    let max_isotope_peaks = 5;

    let mut chains: Vec<IsoChain> = Vec::new();

    // build chains of potential isotopes
    for j in 0..n_peaks {
        for k in (j + 1)..n_peaks {
            let mz_diff = mass_list[k] - mass_list[j];
            let mz_tol = mz_tol_parts * mass_list[k];
            if mz_diff > mass_neutron + mz_tol {
                break; // subsequent peaks are spaced too widely
            }

            let recip = mass_neutron / mz_diff;
            let possible_charge = (recip + 0.50) as i32;
            if possible_charge > max_charge || possible_charge < min_charge {
                continue;
            }

            if (mass_neutron / f64::from(possible_charge) - mz_diff).abs() < mz_tol {
                // connect to previous chains (only those existing before this hit)
                let wend = chains.len();
                for w in 0..wend {
                    if possible_charge != chains[w].charge {
                        continue;
                    }
                    if chains[w].index_list.len() >= max_isotope_peaks {
                        continue;
                    }
                    let final_index = *chains[w].index_list.last().expect("chains have 2+ peaks");
                    if j == final_index {
                        let copy = chains[w].clone();
                        chains.push(copy); // keep the previous chain
                        chains[w].index_list.push(k);
                    }
                }

                // also create a new chain of length 2
                chains.push(IsoChain {
                    charge: possible_charge,
                    index_list: vec![j, k],
                });
            }
        }
    }

    let kl_cutoffs = [0.025, 0.05, 0.1, 0.2, 0.3];
    let sse_cutoffs = [0.00005, 0.0001, 0.0003, 0.0006, 0.001];

    // score chains, store indices that we want to remove
    let mut remove_peak = vec![false; n_peaks];
    for chain in &chains {
        let kl_score = get_kl_score(mass_list, intensities, chain)?;
        let length = chain.index_list.len();
        let charge = f64::from(chain.charge);

        // average monoisotopic m/z based on the chain's m/z positions
        let mut average = 0.0;
        for (k, &idx) in chain.index_list.iter().enumerate() {
            average += mass_list[idx] - k as f64 * mass_neutron / charge;
        }
        average /= length as f64;

        // summed square error of the m/z positions relative to the average
        let mut sse = 0.0;
        for (k, &idx) in chain.index_list.iter().enumerate() {
            sse += (average - (mass_list[idx] - k as f64 * mass_neutron / charge)).powf(2.0);
        }

        let reduced_length = if length <= 6 { length - 2 } else { 4 };
        let this_kl_cutoff = kl_cutoffs[reduced_length];
        let this_sse_cutoff = sse_cutoffs[reduced_length];
        let mono_intensity = intensities[chain.index_list[0]];

        if kl_score < this_kl_cutoff && sse < this_sse_cutoff && mono_intensity > 5.0 {
            for &idx in &chain.index_list[1..] {
                remove_peak[idx] = true; // do not remove the first peak
            }
        }
    }

    // remove peaks
    for i in (0..n_peaks).rev() {
        if remove_peak[i] {
            mass_list.remove(i);
            intensities.remove(i);
            kept.remove(i);
        }
    }
    Ok(())
}

/// pwiz `FilterSpectrum::getKLscore` (without the debug printing).
fn get_kl_score(mass_list: &[f64], intensities: &[f64], chain: &IsoChain) -> Result<f64> {
    if mass_list.len() != intensities.len() {
        return Err(FilterError::runtime(
            "[MS2Deisotope FilterSpectrum::getKLscore] m/z and intensity vectors must be equal in size.",
        ));
    }

    // convert from the ion's molecular weight to Mstar, a linear mapping
    let lambda = 1.0 / 1800.0; // parameter for the poisson model
    let m_star = lambda * mass_list[chain.index_list[0]] * f64::from(chain.charge);
    let m_exp = (-m_star).exp();

    let mut poisson_sum = 0.0;
    let mut observed_intensity_sum = 0.0;
    let mut kl_score = 0.0;
    let mut poisson_vals = vec![0.0; chain.index_list.len()];

    for (k, &idx) in chain.index_list.iter().enumerate() {
        // probability of seeing the isotope with k additional neutrons
        let mut poisson = m_exp * m_star.powf(k as f64);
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

impl SpectrumDataFilter for MS2Deisotoper {
    fn apply(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        let applies = spectrum.cv_param(MS_ms_level).value_as::<i32>()? > 1
            && !spectrum.cv_param(MS_MSn_spectrum).empty()
            && !spectrum.precursors.is_empty()
            && !spectrum.precursors[0].empty()
            && !spectrum.precursors[0].selected_ions.is_empty()
            && !spectrum.precursors[0].selected_ions[0].empty();
        if !applies {
            return Ok(());
        }
        filter_spectrum(&self.params, spectrum)
    }

    /// pwiz's `describe` is empty (all lines commented out).
    fn describe(&self, _method: &mut ProcessingMethod) {}
}

/// pwiz `FilterSpectrum` constructor: binds the m/z and intensity arrays and
/// runs the chosen algorithm.
fn filter_spectrum(
    params: &Config,
    spectrum: &mut Spectrum,
) -> rawbridge_msdata::model::Result<()> {
    let arrays = &spectrum.binary_data_array_ptrs;
    let mz_index = arrays
        .iter()
        .position(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array));
    let intensity_index = arrays
        .iter()
        .position(|a| a.has_cv_param(MS_intensity_array));
    let (Some(mz_index), Some(intensity_index)) = (mz_index, intensity_index) else {
        // pwiz dereferences a null array pointer here; fail closed instead
        return Err(rawbridge_msdata::model::Error::runtime(
            "[MS2Deisotoper] MS2 spectrum has no m/z or intensity array",
        ));
    };
    let others = other_peak_arrays(spectrum, mz_index, intensity_index);
    let mut kept: Vec<usize> = (0..spectrum.binary_data_array_ptrs[mz_index].data.len()).collect();
    if params.hires || params.poisson {
        require_mz_order("MS2Deisotope", spectrum)?;
    }
    let mut mass_list =
        std::mem::take(&mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mz_index]).data);
    let mut intensities = std::mem::take(
        &mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[intensity_index]).data,
    );

    let mut result = Ok(());
    // pwiz returns early for an empty spectrum, and DeIsotopePoisson for < 2 peaks,
    // before defaultArrayLength is updated
    if !mass_list.is_empty() {
        if params.poisson {
            if mass_list.len() >= 2 {
                result = deisotope_poisson(params, &mut mass_list, &mut intensities, &mut kept)
                    .map_err(|e| rawbridge_msdata::model::Error::runtime(e.what()));
                if result.is_ok() {
                    spectrum.default_array_length = mass_list.len();
                }
            }
        } else if mass_list.len() != intensities.len() {
            // pwiz indexes past the shorter array here; fail closed instead
            result = Err(rawbridge_msdata::model::Error::runtime(
                "[MS2Deisotoper] m/z and intensity arrays differ in size",
            ));
        } else {
            deisotope_low_res(params, &mut mass_list, &mut intensities, &mut kept);
            spectrum.default_array_length = mass_list.len();
        }
    }
    Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mz_index]).data = mass_list;
    Arc::make_mut(&mut spectrum.binary_data_array_ptrs[intensity_index]).data = intensities;
    keep_peaks(spectrum, &others, &kept);
    result
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    const E: &str = "[filterCreator_MS2Deisotope]";
    let mut parser = IStream::new(arg);

    let mut hires = false;
    let mut buf = String::new();
    parser.read_token(&mut buf);

    // built before hi_res is parsed, so always 0.5 (pwiz: MZTolerance mzt(hires? 0.01 : 0.5))
    let mut mzt = if hires { 0.01 } else { 0.5 };

    let mut poisson = false;
    let (mut max_charge, mut min_charge) = (3i32, 1i32);

    if !buf.is_empty() {
        if buf.eq_ignore_ascii_case("Poisson") {
            poisson = true;
        } else if buf.eq_ignore_ascii_case("hi_res") {
            hires = true;
        } else {
            return Err(FilterError::user(format!(
                "{E} Invalid keyword entered: {buf}"
            )));
        }

        let mut while_loop_cnt = 0;
        loop {
            buf.clear();
            if parser.read_token(&mut buf).failed() {
                break;
            }

            // legacy syntax: hi_res followed by a bare tolerance
            if hires
                && while_loop_cnt == 0
                && let Ok(v) = f64::lexical_cast(&buf)
            {
                mzt = v;
                break;
            }

            let Some(eq) = buf.rfind('=') else {
                return Err(FilterError::user(format!(
                    "{E} = sign required after keyword argument: {buf}"
                )));
            };
            let keyword = &buf[..eq];
            let param_val = &buf[eq + 1..];

            if keyword.eq_ignore_ascii_case("minCharge") {
                min_charge = i32::lexical_cast(param_val).map_err(|_| {
                    FilterError::user(format!(
                        "{E} An integer must follow the minCharge argument."
                    ))
                })?;
                if min_charge < 0 {
                    return Err(FilterError::user(format!(
                        "{E} minCharge must be a positive integer."
                    )));
                }
            } else if keyword.eq_ignore_ascii_case("maxCharge") {
                max_charge = i32::lexical_cast(param_val).map_err(|_| {
                    FilterError::user(format!(
                        "{E} An integer must follow the maxCharge argument."
                    ))
                })?;
                if max_charge < 0 {
                    return Err(FilterError::user(format!(
                        "{E} maxCharge must be a positive integer."
                    )));
                }
            } else if keyword.eq_ignore_ascii_case("mzTol") {
                let v = f64::lexical_cast(param_val).map_err(|_| {
                    FilterError::user(format!(
                        "{E} A numeric value must follow the mzTol keyword."
                    ))
                })?;
                if v < 0.0 {
                    return Err(FilterError::user(format!("{E} mzTol must be a positive.")));
                }
                mzt = v;
            } else {
                return Err(FilterError::user(format!(
                    "{E} Invalid keyword entered: {keyword}"
                )));
            }

            while_loop_cnt += 1;
        }

        // sanity check
        if min_charge > max_charge {
            return Err(FilterError::user(format!(
                "{E} minCharge must be less than maxCharge."
            )));
        }
    }

    let filter = MS2Deisotoper::new(Config {
        matching_tolerance: mzt,
        hires,
        poisson,
        max_charge,
        min_charge,
    });
    Ok(Arc::new(SpectrumListPeakFilter::new(
        inner,
        Box::new(filter),
    )))
}

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
