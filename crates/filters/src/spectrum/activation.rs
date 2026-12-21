// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_ActivationType) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_ActivationType) at ed8dc8a (Apache-2.0). See NOTICE.

//! `activation <type> [mode=include|exclude]`: keep MSn spectra whose first
//! precursor has the activation type. Non-MS and MS1 spectra always pass.
//! `CID` means "none of the other dissociation methods".

use crate::args::{FilterMode, parse_key_value_pair, to_upper};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::spectrum_list_filter::{
    Predicate, SpectrumListFilter, Tribool, is_mass_spectrum, ms_level,
};
use rawbridge_msdata::model::*;
use std::collections::BTreeSet;

/// pwiz `SpectrumList_FilterPredicate_ActivationType`.
pub struct ActivationTypePredicate {
    cv_filter_items: BTreeSet<CVID>,
    has_none_of: bool,
}

impl ActivationTypePredicate {
    /// pwiz constructor: every term must be a dissociation method.
    pub fn new(cv_filter_items: BTreeSet<CVID>, has_none_of: bool) -> Result<Self> {
        for &cvid in &cv_filter_items {
            if !cv_is_a(cvid, MS_dissociation_method) {
                return Err(FilterError::runtime(
                    "first argument not an activation type",
                ));
            }
        }
        Ok(ActivationTypePredicate {
            cv_filter_items,
            has_none_of,
        })
    }
}

impl Predicate for ActivationTypePredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        match is_mass_spectrum(spectrum) {
            None => return Ok(None),
            Some(false) => return Ok(Some(true)), // doesn't affect non-MS spectra
            Some(true) => {}
        }
        match ms_level(spectrum)? {
            None => return Ok(None),
            Some(1) => return Ok(Some(true)), // doesn't affect MS1 spectra
            _ => {}
        }
        let Some(precursor) = spectrum.precursors.first() else {
            return Ok(None);
        };
        if precursor.selected_ions.first().is_none_or(|si| si.empty()) {
            return Ok(None);
        }
        let activation = &precursor.activation;
        let mut res = true;
        for &cvid in &self.cv_filter_items {
            if self.has_none_of {
                res &= !activation.has_cv_param(cvid);
            } else {
                res &= activation.has_cv_param(cvid);
            }
        }
        Ok(Some(res))
    }
    fn describe(&self) -> String {
        "set of activation types".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;
    let mut has_not = mode == FilterMode::Exclude;

    let mut activation_type = String::new();
    IStream::new(&arg).read_token(&mut activation_type);
    let activation_type = to_upper(&activation_type);

    // ETD/SA spectra carry both ETD and CID terms; the filter separates B/Y from C/Z ions
    let mut cvids = BTreeSet::new();
    match activation_type.as_str() {
        "CID" => {
            // HACK: CID means neither of HCD or ETD
            has_not = !has_not;
            cvids.extend([
                MS_higher_energy_beam_type_collision_induced_dissociation,
                MS_HCD,
                MS_BIRD,
                MS_ECD,
                MS_ETD,
                MS_IRMPD,
                MS_PD,
                MS_PSD,
                MS_PQD,
                MS_SID,
                MS_SORI,
            ]);
        }
        "SA" => cvids.extend([MS_ETD, MS_CID]),
        "HECID" => {
            cvids.insert(MS_higher_energy_beam_type_collision_induced_dissociation);
        }
        "HCD" => {
            cvids.insert(MS_HCD);
        }
        "BIRD" => {
            cvids.insert(MS_BIRD);
        }
        "ECD" => {
            cvids.insert(MS_ECD);
        }
        "ETD" => {
            cvids.insert(MS_ETD);
        }
        "IRMPD" => {
            cvids.insert(MS_IRMPD);
        }
        "PD" => {
            cvids.insert(MS_PD);
        }
        "PSD" => {
            cvids.insert(MS_PSD);
        }
        "PQD" => {
            cvids.insert(MS_PQD);
        }
        "SID" => {
            cvids.insert(MS_SID);
        }
        "SORI" => {
            cvids.insert(MS_SORI);
        }
        _ => {
            return Err(FilterError::user(format!(
                "[SpectrumListFactory::filterCreator_ActivationType()] invalid activation type \"{activation_type}\""
            )));
        }
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        ActivationTypePredicate::new(cvids, has_not)?,
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "activation",
    usage: "<precursor_activation_type> [mode=<include|exclude (include)>]",
    details: "Keeps only spectra whose precursors have the specified activation type. It doesn't affect non-MS spectra, and doesn't affect MS1 spectra. Use it to create output files containing only ETD or CID MSn data where both activation modes have been interleaved within a given input vendor data file (eg: Thermo's Decision Tree acquisition mode).\n   <precursor_activation_type> is any one of: ETD CID SA HCD HECID BIRD ECD IRMPD PD PSD PQD SID or SORI.\n   <mode> is optional and must be either \"include\" (the default) or \"exclude\". If \"exclude\" is used, the filter drops spectra that match the activation type instead of keeping them.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testMS2Activation and
    // SpectrumListFactoryTest.cpp testWrapActivation.
    use super::*;
    use crate::factory::wrap;
    use crate::integer_set::IntegerSet;
    use crate::spectrum::ms_level::MsLevelSetPredicate;
    use crate::spectrum_list_filter::test_support::*;
    use crate::tests::tiny;

    #[test]
    fn ms2_activation() {
        let ms2 = SpectrumListFilter::create(
            create_spectrum_list(""),
            MsLevelSetPredicate::new(IntegerSet::single(2)),
        )
        .unwrap();
        let run = |items: &[CVID], none_of: bool| {
            let p = ActivationTypePredicate::new(items.iter().copied().collect(), none_of).unwrap();
            ids(&*SpectrumListFilter::create(ms2.clone(), p).unwrap())
        };
        // CID
        assert_eq!(
            run(&[MS_electron_transfer_dissociation, MS_HCD, MS_IRMPD], true),
            vec!["scan=102"]
        );
        // ETD + SA
        assert_eq!(
            run(
                &[
                    MS_electron_transfer_dissociation,
                    MS_collision_induced_dissociation
                ],
                false
            ),
            vec!["scan=107"]
        );
        // ETD
        assert_eq!(
            run(&[MS_electron_transfer_dissociation], false),
            vec!["scan=101", "scan=105", "scan=107"]
        );
        assert_eq!(run(&[MS_HCD], false), vec!["scan=104"]);
        assert_eq!(run(&[MS_IRMPD], false), vec!["scan=108"]);
        assert!(ActivationTypePredicate::new([MS_ms_level].into_iter().collect(), false).is_err());
    }

    fn after_ms2(f: &str) -> SpectrumListPtr {
        let mut msd = tiny();
        wrap(&mut msd, "msLevel 2-").unwrap();
        wrap(&mut msd, f).unwrap();
        msd.run.spectrum_list_ptr.clone().unwrap()
    }

    #[test]
    fn wrap_activation() {
        let sl = after_ms2("activation CID");
        assert_eq!(sl.size(), 1);
        assert!(
            !sl.spectrum(0, false).unwrap().precursors[0]
                .activation
                .has_cv_param_child(MS_ETD)
        );
        let sl = after_ms2("activation ETD mode=exclude");
        assert_eq!(sl.size(), 1);
        assert!(
            !sl.spectrum(0, false).unwrap().precursors[0]
                .activation
                .has_cv_param_child(MS_ETD)
        );
        let sl = after_ms2("activation ETD");
        assert_eq!(sl.size(), 1);
        assert!(
            sl.spectrum(0, false).unwrap().precursors[0]
                .activation
                .has_cv_param_child(MS_ETD)
        );
        assert_eq!(after_ms2("activation HCD mode=include").size(), 0);
        assert_eq!(after_ms2("activation IRMPD").size(), 0);
        assert_eq!(after_ms2("activation IRMPD mode=exclude").size(), 2);
        let mut msd = tiny();
        let e = wrap(&mut msd, "activation UNEXPECTED_INPUT").unwrap_err();
        assert_eq!(
            e,
            FilterError::user(
                "[SpectrumListFactory::filterCreator_ActivationType()] invalid activation type \"UNEXPECTED_INPUT\""
            )
        );
    }
}
