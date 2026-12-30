// Ported from ProteoWizard pwiz/analysis/spectrum_processing/PrecursorMassFilter.hpp/.cpp,
// SpectrumListFactory.cpp (filterCreator_ETDFilter), pwiz/utility/chemistry/Ion.hpp, Chemistry.hpp
// (Proton, Electron, Neutron), Chemistry.cpp (Formula monoisotopic mass) and ChemistryData.cpp
// (H, C, N, O, S monoisotopic masses) at ed8dc8a (Apache-2.0). See NOTICE.

//! `ETDFilter [<removePrecursor> [<removeChargeReduced> [<removeNeutralLoss> [<blanketRemoval> [<matchingTolerance>]]]]]`:
//! removes unreacted precursors, charge-reduced precursors and neutral losses
//! from ETD MSn spectra. pwiz: `PrecursorMassFilter` in a `SpectrumList_PeakFilter`.

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::msvc_sort::msvc_sort;
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::peak_filter::{
    SpectrumDataFilter, SpectrumListPeakFilter, keep_peaks, other_peak_arrays, require_mz_order,
};
use crate::spectrum::ms2_denoise::mz_intensity_indices;
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{
    CVID_Unknown, MS_ETD, MS_MSn_spectrum, MS_charge_state, MS_data_filtering,
    MS_highest_observed_m_z, MS_m_z, MS_ms_level, MS_selected_ion_m_z, ProcessingMethod, Spectrum,
    SpectrumListPtr, UserParam,
};
use std::sync::Arc;

/// pwiz `chemistry::Proton`.
const PROTON: f64 = 1.00727646688;
/// pwiz `chemistry::Neutron`.
const NEUTRON: f64 = 1.00866491560;
/// pwiz `chemistry::Electron`.
const ELECTRON: f64 = 0.00054857991;

/// Charge-scaled neutral loss window below charge-reduced precursors (pwiz `leftWindow`).
const LEFT_WINDOW: f64 = 60.0;

/// pwiz `defaultNeutralLossFormulae` (all entries are PUB 1 Table 1 except where noted).
pub const DEFAULT_NEUTRAL_LOSS_FORMULAE: [&str; 25] = [
    "H1",       // ubiquitous neutral loss (PUB 2)
    "N1H2",     // ubiquitous neutral loss (PUB 2)
    "N1H3",     //
    "H2O1",     //
    "C1O1",     //
    "C1H4O1",   //
    "N2H6",     // 2 * NH3
    "H5N1O1",   // Typo in PUB 1 Table 1 NH3 + H2O
    "H4O2",     // 2 * H2O
    "C1H3N2",   // PUB 2 Table 1
    "C1H4N2",   //
    "C1H3N1O1", //
    "C1H2O2",   //
    "C2H6O1",   //
    "C2H5N1O1", //
    "C1H5N3",   //
    "C2H4O2",   // PUB 2 Table 1
    "C4H11N1",  // PUB 3
    "C3H6S1",   // PUB 3
    "C4H6N2",   // PUB 3
    "C3H8N3",   // PUB 3
    "C4H9N3",   // PUB 3
    "C4H11N3",  // PUB 3
    "C7H8O1",   // PUB 3
    "C9H9N1",   // PUB 3
];

/// Monoisotopic mass of a formula of H, C, N, O and S with explicit counts,
/// summed in formula order like pwiz `Formula(const string&)`.
fn formula_monoisotopic_mass(formula: &str) -> f64 {
    let mut mass = 0.0;
    let b = formula.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let element = b[i];
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let count: i32 = formula[start..i].parse().unwrap_or(1);
        let m = match element {
            b'H' => 1.0078250321,
            b'C' => 12.0,
            b'N' => 14.0030740052,
            b'O' => 15.9949146221,
            b'S' => 31.97207069,
            _ => unreachable!("neutral loss formulae use H, C, N, O, S only"),
        };
        mass += m * count as f64;
    }
    mass
}

/// pwiz `Ion::neutralMass(mz, protonDelta)`.
fn ion_neutral_mass(mz: f64, proton_delta: i32) -> f64 {
    let charge = proton_delta;
    mz * charge as f64 - ((PROTON * proton_delta as f64) + (ELECTRON * 0.0) + (NEUTRON * 0.0))
}

/// pwiz `Ion::mz(neutralMass, protonDelta, electronDelta)`.
fn ion_mz(neutral_mass: f64, proton_delta: i32, electron_delta: i32) -> f64 {
    let z = proton_delta - electron_delta;
    let m = neutral_mass
        + (PROTON * proton_delta as f64)
        + (ELECTRON * electron_delta as f64)
        + (NEUTRON * 0.0);
    m / z as f64
}

/// pwiz `PrecursorMassFilter::Config`.
#[derive(Clone, Debug, PartialEq)]
pub struct PrecursorMassFilterConfig {
    /// pwiz `matchingTolerance`.
    pub matching_tolerance: MzTolerance,
    /// pwiz `removePrecursor`.
    pub remove_precursor: bool,
    /// pwiz `removeReducedChargePrecursors`.
    pub remove_reduced_charge_precursors: bool,
    /// pwiz `useBlanketFiltering`.
    pub use_blanket_filtering: bool,
    /// Monoisotopic masses of pwiz `neutralLossSpecies`.
    pub neutral_loss_species: Vec<f64>,
}

impl PrecursorMassFilterConfig {
    /// pwiz `Config(tolerance, removePrecursor, removeReducedChargePrecursors,
    /// useBlanketFiltering, numNeutralLossSpecies)` with the default formulae:
    /// neutral losses are only used without blanket filtering.
    pub fn new(
        tolerance: MzTolerance,
        remove_precursor: bool,
        remove_reduced_charge_precursors: bool,
        use_blanket_filtering: bool,
        num_neutral_loss_species: usize,
    ) -> Self {
        let neutral_loss_species = if use_blanket_filtering {
            Vec::new()
        } else {
            DEFAULT_NEUTRAL_LOSS_FORMULAE[..num_neutral_loss_species]
                .iter()
                .map(|f| formula_monoisotopic_mass(f))
                .collect()
        };
        PrecursorMassFilterConfig {
            matching_tolerance: tolerance,
            remove_precursor,
            remove_reduced_charge_precursors,
            use_blanket_filtering,
            neutral_loss_species,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReferenceMassType {
    Precursor,
    ChargeReducedPrecursor,
    NeutralLoss,
}

/// pwiz anonymous `PrecursorReferenceMass`.
#[derive(Clone, Copy, Debug)]
struct PrecursorReferenceMass {
    mass_type: ReferenceMassType,
    mass: f64,
    charge: i32,
}

/// pwiz `PrecursorMassFilter`.
pub struct PrecursorMassFilter {
    /// Parameters.
    pub params: PrecursorMassFilterConfig,
}

/// MSVC `std::lower_bound(first, last, value, MassLessThan(tol))`:
/// first element `e` with `!(e < value - tol)`.
fn lower_bound_tol(v: &[f64], value: f64, tol: &MzTolerance) -> usize {
    let (mut first, mut count) = (0, v.len());
    while count > 0 {
        let half = count / 2;
        let mid = first + half;
        if MzTolerance::less_than_tolerance(v[mid], value, tol) {
            first = mid + 1;
            count -= half + 1;
        } else {
            count = half;
        }
    }
    first
}

/// MSVC `std::upper_bound(first, last, value, MassLessThan(tol))`:
/// first element `e` with `value < e - tol`.
fn upper_bound_tol(v: &[f64], value: f64, tol: &MzTolerance) -> usize {
    let (mut first, mut count) = (0, v.len());
    while count > 0 {
        let half = count / 2;
        let mid = first + half;
        if !MzTolerance::less_than_tolerance(value, v[mid], tol) {
            first = mid + 1;
            count -= half + 1;
        } else {
            count = half;
        }
    }
    first
}

impl PrecursorMassFilter {
    /// pwiz `PrecursorMassFilter::Impl::filter`.
    fn filter(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        let params = &self.params;
        let (mi, ii) = mz_intensity_indices(spectrum)?;

        let mut upper_mass_range = 10000.0;
        if spectrum.has_cv_param(MS_highest_observed_m_z) {
            upper_mass_range = spectrum
                .cv_param(MS_highest_observed_m_z)
                .value_as::<f64>()?;
        }

        let mut max_precursor_mass: f64 = 0.0;
        let mut filter_mass_list: Vec<PrecursorReferenceMass> = Vec::new();
        let mut charge_states: Vec<i32> = Vec::new();

        for precursor in &spectrum.precursors {
            for selected_ion in &precursor.selected_ions {
                let mut precursor_mz = selected_ion
                    .cv_param(MS_selected_ion_m_z)
                    .value_as::<f64>()?;
                if precursor_mz == 0.0 {
                    // support legacy data
                    precursor_mz = selected_ion.cv_param(MS_m_z).value_as::<f64>()?;
                    if precursor_mz == 0.0 {
                        continue;
                    }
                }

                if params.remove_precursor {
                    filter_mass_list.push(PrecursorReferenceMass {
                        mass_type: ReferenceMassType::Precursor,
                        mass: precursor_mz,
                        charge: 0,
                    });
                }

                let precursor_charge = selected_ion.cv_param(MS_charge_state).value_as::<i32>()?;
                if precursor_charge != 0 {
                    let charge = precursor_charge;
                    charge_states.push(charge);
                    max_precursor_mass =
                        ion_neutral_mass(precursor_mz, charge).max(max_precursor_mass);

                    if params.remove_reduced_charge_precursors {
                        let neutral_mass = ion_neutral_mass(precursor_mz, charge);
                        let mut reduced_charge = charge - 1;
                        while reduced_charge > 0 {
                            let electron_delta = charge - reduced_charge;
                            let reduced_charge_mz = ion_mz(neutral_mass, charge, electron_delta);
                            if reduced_charge_mz < upper_mass_range {
                                filter_mass_list.push(PrecursorReferenceMass {
                                    mass_type: ReferenceMassType::ChargeReducedPrecursor,
                                    mass: reduced_charge_mz,
                                    charge: reduced_charge,
                                });
                            }
                            for &neutral_loss in &params.neutral_loss_species {
                                let neutral_loss_mz =
                                    ion_mz(neutral_mass - neutral_loss, charge, electron_delta);
                                if neutral_loss_mz < upper_mass_range {
                                    filter_mass_list.push(PrecursorReferenceMass {
                                        mass_type: ReferenceMassType::NeutralLoss,
                                        mass: neutral_loss_mz,
                                        charge: reduced_charge,
                                    });
                                }
                            }
                            reduced_charge -= 1;
                        }
                    }
                }
            }
        }

        if filter_mass_list.is_empty() || charge_states.len() >= 2 {
            return Ok(());
        }
        require_mz_order("ETDFilter", spectrum)?;
        let others = other_peak_arrays(spectrum, mi, ii);
        let mut kept: Vec<usize> = (0..spectrum.binary_data_array_ptrs[mi].data.len()).collect();

        let mut mass_list =
            std::mem::take(&mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mi]).data);
        let mut intensities =
            std::mem::take(&mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[ii]).data);
        let restore = |spectrum: &mut Spectrum, mass_list: Vec<f64>, intensities: Vec<f64>| {
            spectrum.default_array_length = mass_list.len();
            Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mi]).data = mass_list;
            Arc::make_mut(&mut spectrum.binary_data_array_ptrs[ii]).data = intensities;
        };
        if intensities.len() != mass_list.len() {
            restore(spectrum, mass_list, intensities);
            // pwiz would erase past the end of the shorter array
            return Err(rawbridge_msdata::model::Error::runtime(format!(
                "[PrecursorMassFilter] spectrum \"{}\": m/z and intensity arrays differ in length",
                spectrum.id()
            )));
        }

        msvc_sort(&mut filter_mass_list, &mut |a, b| a.mass < b.mass);

        for mass in &filter_mass_list {
            let matching_tolerance_right = params.matching_tolerance;
            let mut matching_tolerance_left = params.matching_tolerance;
            if params.use_blanket_filtering
                && mass.mass_type == ReferenceMassType::ChargeReducedPrecursor
            {
                matching_tolerance_left =
                    MzTolerance::new(LEFT_WINDOW / mass.charge as f64, MzUnits::Mz);
            }
            let lower = lower_bound_tol(&mass_list, mass.mass, &matching_tolerance_left);
            let upper = upper_bound_tol(&mass_list, mass.mass, &matching_tolerance_right);
            if lower < upper {
                mass_list.drain(lower..upper);
                intensities.drain(lower..upper);
                kept.drain(lower..upper);
            } else if lower > upper {
                restore(spectrum, mass_list, intensities);
                // std::vector::erase with first > last is undefined behaviour
                return Err(rawbridge_msdata::model::Error::runtime(
                    "[PrecursorMassFilter] inverted removal window".to_string(),
                ));
            }
        }

        if max_precursor_mass != 0.0 {
            // we don't expect any fragments above precursor mass - 60, so we remove all
            // masses above this value (the highest precursor mass if there are several)
            let lower = lower_bound_tol(
                &mass_list,
                max_precursor_mass - 60.0,
                &params.matching_tolerance,
            );
            mass_list.truncate(lower);
            intensities.truncate(lower);
            kept.truncate(lower);
        }
        restore(spectrum, mass_list, intensities);
        keep_peaks(spectrum, &others, &kept);
        Ok(())
    }
}

impl SpectrumDataFilter for PrecursorMassFilter {
    fn apply(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        if spectrum.default_array_length > 0
            && spectrum.cv_param(MS_ms_level).value_as::<i32>()? > 1
            && spectrum.has_cv_param(MS_MSn_spectrum)
            && spectrum.precursors.first().is_some_and(|p| {
                p.selected_ions.first().is_some_and(|si| !si.empty())
                    && p.activation.has_cv_param(MS_ETD)
            })
        {
            self.filter(spectrum)?;
        }
        Ok(())
    }

    fn describe(&self, method: &mut ProcessingMethod) {
        let p = &self.params;
        method.set_cv(MS_data_filtering);
        let mut push = |name: &str, value: String| {
            method
                .user_params
                .push(UserParam::new(name, value, "", CVID_Unknown));
        };
        push("remove precursor", p.remove_precursor.lexical_string());
        push(
            "filter charge reduced precursors",
            p.remove_reduced_charge_precursors.lexical_string(),
        );
        push(
            "remove neutral loss masses",
            (!p.neutral_loss_species.is_empty()).lexical_string(),
        );
        push(
            "blanket removal of neutral loss masses",
            p.use_blanket_filtering.lexical_string(),
        );
        // lexical_cast<string>(MZTolerance): operator<< at the default precision 6
        push("matching tolerance", p.matching_tolerance.to_string());
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    // `parser >> token`; anything but "false" or "0" (including nothing) is true
    fn flag(parser: &mut IStream) -> bool {
        let mut token = String::new();
        parser.read_token(&mut token);
        !(token == "false" || token == "0")
    }
    let remove_precursor = flag(&mut parser);
    let remove_charge_reduced = flag(&mut parser);
    let remove_neutral_loss = flag(&mut parser);
    let use_blanket_filtering = flag(&mut parser);

    let mut mzt = MzTolerance::new(3.1, MzUnits::Mz);
    if parser.good() {
        // operator>>(istream&, MZTolerance&) reads the rest of the line
        let mut rest = String::new();
        parser.getline(&mut rest);
        mzt = MzTolerance::parse(&rest)?;
    }

    let config = PrecursorMassFilterConfig::new(
        mzt,
        remove_precursor,
        remove_charge_reduced,
        use_blanket_filtering,
        if remove_neutral_loss {
            DEFAULT_NEUTRAL_LOSS_FORMULAE.len()
        } else {
            0
        },
    );
    Ok(Arc::new(SpectrumListPeakFilter::new(
        inner,
        Box::new(PrecursorMassFilter { params: config }),
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "ETDFilter",
    usage: "[<removePrecursor> [<removeChargeReduced> [<removeNeutralLoss> [<blanketRemoval> [<matchingTolerance> ]]]]]",
    details: "Filters ETD MSn spectrum data points, removing unreacted precursors, charge-reduced precursors, and neutral losses.\n  <removePrecursor> - if \"true\", remove unreacted precursor (default is \"true\")\n  <removeChargeReduced> - if \"true\", remove charge reduced precursor (default is \"true\")\n  <removeNeutralLoss> - if \"true\", remove neutral loss species from charge reduced precursor (default is \"true\")\n  <blanketRemoval> - if \"true\", remove neutral losses in a charge-scaled 60 Da swath rather than only around known loss species (default is \"true\")\n  <matchingTolerance> - specify matching tolerance in m/z or ppm (examples: \"3.1 mz\" (the default) or \"2.2 ppm\")",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
