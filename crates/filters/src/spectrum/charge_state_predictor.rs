// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ChargeStateCalculator.hpp/.cpp
// and SpectrumListFactory.cpp (filterCreator_chargeStatePredictor) at ed8dc8a (Apache-2.0). See NOTICE.

//! `chargeStatePredictor`: predicts MSn precursors as singly or multiply
//! charged from the fraction of intensity below the precursor m/z (or with the
//! `makeMS2` ratio). Multiply charged ETD spectra go through pwiz's embedded
//! SVM models (submodule `etd_svm`, LIBSVM prediction in `libsvm`).
//! Adds no processing method and leaves `dataProcessingPtr` alone (as pwiz).

mod etd_svm;
mod inflate;
mod libsvm;

use crate::args::{LocaleBool, parse_key_value_pair, trim};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::{
    CVParam, MS_ETD, MS_MSn_spectrum, MS_charge_state, MS_dissociation_method, MS_ms_level,
    MS_possible_charge_state, MS_selected_ion_m_z, MS_spectrum_type, MZIntensityPair,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
    cv_is_a,
};
use std::sync::Arc;

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "chargeStatePredictor",
    usage: "[overrideExistingCharge=<true|false (false)>] [maxMultipleCharge=<int (3)>] [minMultipleCharge=<int (2)>] [singleChargeFractionTIC=<real (0.9)>] [maxKnownCharge=<int (0)>] [makeMS2=<true|false (false)>]",
    details: "Predicts MSn spectrum precursors to be singly or multiply charged depending on the ratio of intensity above and below the precursor m/z, or optionally using the \"makeMS2\" algorithm\n  <overrideExistingCharge> : always override existing charge information (default:\"false\")\n  <maxMultipleCharge> (default 3) and <minMultipleCharge> (default 2): range of values to add to the spectrum's existing \"MS_possible_charge_state\" values.If these are the same values, the spectrum's MS_possible_charge_state values are removed and replaced with this single value.\n  <singleChargeFractionTIC> : is a percentage expressed as a value between 0 and 1 (the default is 0.9, or 90 percent). This is the value used as the previously mentioned ratio of intensity above and below the precursor m/z.\n  <maxKnownCharge> (default is 0, meaning no maximum): the maximum charge allowed for \"known\" charges even if override existing charge is false. This allows overriding junk charge calls like +15 peptides.\n  <algorithmMakeMS2> : default is \"false\", when set to \"true\" the \"makeMS2\" algorithm is used instead of the one described above.",
};

/// pwiz `SpectrumList_ChargeStateCalculator`.
pub struct SpectrumListChargeStateCalculator {
    base: SpectrumListWrapper,
    override_: bool,
    max_charge: i32,
    min_charge: i32,
    fraction: f64,
    max_known_charge: i32,
    make_ms2: bool,
}

impl SpectrumListChargeStateCalculator {
    /// pwiz constructor.
    pub fn new(
        inner: SpectrumListPtr,
        override_existing_charge_state: bool,
        max_multiple_charge: i32,
        min_multiple_charge: i32,
        intensity_fraction_below_precursor_for_singly_charged: f64,
        max_known_charge: i32,
        make_ms2: bool,
    ) -> Self {
        SpectrumListChargeStateCalculator {
            base: SpectrumListWrapper::new(inner),
            override_: override_existing_charge_state,
            max_charge: max_multiple_charge,
            min_charge: min_multiple_charge,
            fraction: intensity_fraction_below_precursor_for_singly_charged,
            max_known_charge,
            make_ms2,
        }
    }
}

/// `accumulate(first, last, init, MZIntensityPairIntensitySum())`.
fn intensity_sum(pairs: &[MZIntensityPair], init: f64) -> f64 {
    pairs.iter().fold(init, |acc, p| acc + p.intensity)
}

impl SpectrumList for SpectrumListChargeStateCalculator {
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
        let mut s = self.base.inner.spectrum(index, true)?;

        // return non-MS/MS as-is
        if s.cv_param_child(MS_spectrum_type).cvid != MS_MSn_spectrum {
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

        let mut mz_intensity_pairs = Vec::new();
        s.get_mz_intensity_pairs(&mut mz_intensity_pairs)?;

        let spectrum = Arc::make_mut(&mut s);
        // use the first selected ion in the first precursor
        let precursor = &mut spectrum.precursors[0];

        // get activation types
        let has_etd = precursor
            .activation
            .cv_params
            .iter()
            .any(|p| cv_is_a(p.cvid, MS_dissociation_method) && p.cvid == MS_ETD);

        let selected_ion = &mut precursor.selected_ions[0];

        // if overriding, erase any existing charge-state-related CV params;
        // otherwise keep track of existing "possible charge state" and return
        // as-is if there is a "charge state"
        let mut possible_charge_states: Vec<i32> = Vec::new();
        let mut i = 0;
        while i < selected_ion.cv_params.len() {
            let p = &selected_ion.cv_params[i];
            if p.cvid == MS_charge_state || p.cvid == MS_possible_charge_state {
                // some files may have a bogus "0" charge state
                if self.override_
                    || p.value == "0"
                    || (self.max_known_charge > 0 && self.max_known_charge < p.value_as::<i32>()?)
                {
                    let old = UserParam::new(
                        "old charge state",
                        p.value.clone(),
                        "",
                        rawbridge_msdata::model::CVID_Unknown,
                    );
                    selected_ion.user_params.push(old);
                    selected_ion.cv_params.remove(i);
                    continue;
                } else if p.cvid == MS_possible_charge_state {
                    let z = p.value_as::<i32>()?;
                    if !possible_charge_states.contains(&z) {
                        possible_charge_states.push(z);
                    }
                } else {
                    return Ok(s);
                }
            }
            i += 1;
        }

        let precursor_mz = selected_ion
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()?;

        msvc_sort(&mut mz_intensity_pairs, &mut |l, r| l.mz < r.mz);

        let mut single_charge = true;
        if !self.make_ms2 {
            let tic = intensity_sum(&mz_intensity_pairs, 0.0);
            // accumulate TIC from the right until the cutoff fraction or the precursor m/z is reached
            let mz_itr = mz_intensity_pairs.partition_point(|p| p.mz < precursor_mz);
            let mut fraction_tic = 0.0;
            let inverse_fraction_cutoff = 1.0 - self.fraction;
            if mz_itr != mz_intensity_pairs.len() {
                let mut k = mz_intensity_pairs.len();
                while k > 0 && k - 1 != mz_itr && fraction_tic < inverse_fraction_cutoff {
                    fraction_tic += mz_intensity_pairs[k - 1].intensity / tic;
                    k -= 1;
                }
            }
            fraction_tic = 1.0 - fraction_tic; // invert
            single_charge = fraction_tic >= self.fraction;
        } else {
            // MakeMS2 behavior: sum all intensities where m/z < precursor m/z - 20
            let cutoff = mz_intensity_pairs.partition_point(|p| p.mz <= precursor_mz - 20.0);
            let left_sum = intensity_sum(&mz_intensity_pairs[..cutoff], 0.00001);
            // sum all intensities where m/z >= precursor m/z + 20 (if none, assume +1)
            let cutoff = mz_intensity_pairs.partition_point(|p| p.mz < precursor_mz + 20.0);
            if cutoff != mz_intensity_pairs.len() {
                let right_sum = intensity_sum(&mz_intensity_pairs[cutoff..], 0.00001);
                // compare ratio to threshold
                let high_mass = mz_intensity_pairs.last().expect("non-empty").mz;
                let correction_factor = if precursor_mz * 2.0 < high_mass || precursor_mz <= 0.0 {
                    1.0
                } else {
                    high_mass / precursor_mz - 1.0
                };
                single_charge = right_sum / left_sum < self.fraction * correction_factor;
            }
        }

        let cv_params = &mut selected_ion.cv_params;
        // (pwiz also erases possible charge states here when overriding, but
        // overriding already erased them all, so that code never runs)
        let single_term = |possible: &[i32]| {
            if self.override_ || possible.is_empty() {
                MS_charge_state
            } else {
                MS_possible_charge_state
            }
        };
        if single_charge {
            // set charge state to 1
            cv_params.push(CVParam::with_value(
                single_term(&possible_charge_states),
                1i32,
            ));
        } else {
            // use SVM for multiply charged ETD activated spectra (except with MakeMS2 behavior)
            if !self.make_ms2 && has_etd {
                let predicted =
                    etd_svm::etd_predict_charge(precursor_mz, &mz_intensity_pairs, 0.98)
                        .map_err(rawbridge_msdata::model::Error::runtime)?;
                if !predicted.is_empty() {
                    if predicted.len() == 1 {
                        cv_params.push(CVParam::with_value(MS_charge_state, predicted[0]));
                    } else {
                        for z in predicted {
                            cv_params.push(CVParam::with_value(MS_possible_charge_state, z));
                        }
                    }
                    return Ok(s);
                }
            }

            if self.max_charge - self.min_charge == 0 {
                // set charge state to the single multiply charged state
                cv_params.push(CVParam::with_value(
                    single_term(&possible_charge_states),
                    self.max_charge,
                ));
            } else {
                // add possible charge states in range [minMultipleCharge, maxMultipleCharge]
                for z in self.min_charge..=self.max_charge {
                    if !possible_charge_states.contains(&z) {
                        cv_params.push(CVParam::with_value(MS_possible_charge_state, z));
                    }
                }
            }
        }
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let override_existing_charge =
        parse_key_value_pair(&mut arg, "overrideExistingCharge=", LocaleBool(false))?.0;
    let max_multiple_charge = parse_key_value_pair(&mut arg, "maxMultipleCharge=", 3i32)?;
    let min_multiple_charge = parse_key_value_pair(&mut arg, "minMultipleCharge=", 2i32)?;
    let single_charge_fraction_tic =
        parse_key_value_pair(&mut arg, "singleChargeFractionTIC=", 0.9f64)?;
    let max_known_charge = parse_key_value_pair(&mut arg, "maxKnownCharge=", 0i32)?;
    let make_ms2 = parse_key_value_pair(&mut arg, "makeMS2=", LocaleBool(false))?.0;
    let arg = trim(&arg);
    if !arg.is_empty() {
        return Err(FilterError::runtime(format!(
            "[chargeStatePredictor] unhandled text remaining in argument string: \"{arg}\""
        )));
    }
    Ok(Arc::new(SpectrumListChargeStateCalculator::new(
        inner,
        override_existing_charge,
        max_multiple_charge,
        min_multiple_charge,
        single_charge_fraction_tic,
        max_known_charge,
        make_ms2,
    )))
}

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
