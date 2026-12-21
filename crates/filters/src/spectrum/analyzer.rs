// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_AnalyzerType) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_AnalyzerType)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `analyzer <analyzer> [<mslevels>]` (and the deprecated `analyzerType`):
//! keep spectra measured with a mass analyzer type; spectra at MS levels not
//! in the set (default `1-`) and non-MS spectra always pass.

use crate::args::to_upper;
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::istream::IStream;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::*;
use std::collections::BTreeSet;

/// pwiz `SpectrumList_FilterPredicate_AnalyzerType`.
pub struct AnalyzerTypePredicate {
    cv_filter_items: BTreeSet<CVID>,
    ms_level_set: IntegerSet,
}

impl AnalyzerTypePredicate {
    /// pwiz constructor: every term must have `mass analyzer type` as a direct is_a parent.
    pub fn new(cv_filter_items: BTreeSet<CVID>, ms_level_set: IntegerSet) -> Result<Self> {
        for &cvid in &cv_filter_items {
            if !cv_term_info(cvid)
                .parents_is_a
                .contains(&MS_mass_analyzer_type)
            {
                return Err(FilterError::runtime("first argument not an analyzer type"));
            }
        }
        Ok(AnalyzerTypePredicate {
            cv_filter_items,
            ms_level_set,
        })
    }
}

impl Predicate for AnalyzerTypePredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        if !spectrum.has_cv_param_child(MS_spectrum_type) {
            return Ok(None);
        }
        if !spectrum.has_cv_param_child(MS_mass_spectrum) {
            return Ok(Some(true));
        }
        // if the filter does not pertain to this ms level, accept
        let ms_level = spectrum.cv_param_value_or_default::<i32>(MS_ms_level, 0)?;
        if ms_level == 0 {
            return Ok(None);
        }
        if !self.ms_level_set.contains(ms_level) {
            return Ok(Some(true));
        }
        let mut mass_analyzer_types = Vec::new();
        if let Some(ic) = spectrum
            .scan_list
            .scans
            .first()
            .and_then(|s| s.instrument_configuration_ptr.as_ref())
        {
            for component in ic.component_list.iter() {
                let t = component.cv_param_child(MS_mass_analyzer_type).cvid;
                if t != CVID_Unknown {
                    mass_analyzer_types.push(t);
                }
            }
        }
        if mass_analyzer_types.is_empty() {
            return Ok(None);
        }
        let res = self
            .cv_filter_items
            .iter()
            .any(|&cvid| mass_analyzer_types.iter().any(|&t| cv_is_a(t, cvid)));
        Ok(Some(res))
    }
    fn describe(&self) -> String {
        "set of analyzer types".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let mut analyzer_type = String::new();
    let mut ms_levels = IntegerSet::range(1, i32::MAX)?;
    parser.read_token(&mut analyzer_type);
    let analyzer_type = to_upper(&analyzer_type);
    if parser.ok() {
        let mut ms_level_sets = String::new();
        parser.getline(&mut ms_level_sets);
        if !ms_level_sets.is_empty() {
            ms_levels = IntegerSet::parsed(&ms_level_sets)?;
        }
    }

    let mut cvids = BTreeSet::new();
    // sometimes people use FT and Orbi interchangeably, which is OK because there are no hybrid FT+Orbi instruments
    if analyzer_type.starts_with("FT") || analyzer_type.starts_with("ORBI") {
        cvids.insert(MS_orbitrap);
        cvids.insert(MS_FT_ICR);
    } else if analyzer_type.starts_with("IT") {
        cvids.insert(MS_ion_trap);
    } else if analyzer_type.starts_with("QUAD") {
        cvids.insert(MS_quadrupole);
    } else if analyzer_type == "TOF" {
        cvids.insert(MS_TOF);
    } else {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_AnalyzerType()] invalid filter argument.",
        ));
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        AnalyzerTypePredicate::new(cvids, ms_levels)?,
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "analyzer",
    usage: "<analyzer>",
    details: "This filter keeps only spectra with the indicated mass analyzer type. \n  <analyzer> is any one of \"quad\" \"orbi\" \"FT\" \"IT\" or \"TOF\".\nSometimes people use the terms FT and Orbi interchangeably, which is OK because there are no hybrid FT+Orbi instruments - so this filter does too.\n",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

/// Name and pwiz help text.
pub const INFO_ANALYZER_TYPE: FilterInfo = FilterInfo {
    name: "analyzerType",
    usage: "<analyzer>",
    details: "This is deprecated syntax for filtering by mass analyzer type.\n  <analyzer> can be \"FTMS\" or \"ITMS\".",
};

/// Registry entry.
pub const ENTRY_ANALYZER_TYPE: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry {
    info: INFO_ANALYZER_TYPE,
    create,
});

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testMassAnalyzerFilter and
    // SpectrumListFactoryTest.cpp testWrapMassAnalyzer.
    use super::*;
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::*;
    use crate::tests::tiny;

    #[test]
    fn mass_analyzer_filter() {
        let sl = create_spectrum_list("");
        let run = |items: &[CVID], levels: IntegerSet| {
            let p = AnalyzerTypePredicate::new(items.iter().copied().collect(), levels).unwrap();
            ids(&*SpectrumListFilter::create(sl.clone(), p).unwrap())
        };
        let orbi = [MS_orbitrap, MS_FT_ICR];
        // all ms levels, orbi/FT
        let r = run(&orbi, IntegerSet::range(1, 100).unwrap());
        assert_eq!((r.len(), r[0].as_str()), (8, "scan=100"));
        // all MS2s and just MS1 orbi/FT (so no spectra filtered out)
        let r = run(&orbi, IntegerSet::single(1));
        assert_eq!((r.len(), r[0].as_str()), (sl.size(), "scan=100"));
        // all MS1s and just MS2 orbi/FT
        let r = run(&orbi, IntegerSet::single(2));
        assert_eq!((r.len(), r[0].as_str()), (8, "scan=100"));
        // just ion trap
        let r = run(&[MS_ion_trap], IntegerSet::range(1, 100).unwrap());
        assert_eq!((r.len(), r[0].as_str()), (4, "scan=102"));
        // all MS1s and just MS2 ion trap
        let r = run(&[MS_ion_trap], IntegerSet::single(2));
        assert_eq!((r.len(), r[0].as_str()), (8, "scan=100"));
        // just MS1 ion trap (only MS1s filtered out)
        assert_eq!(run(&[MS_ion_trap], IntegerSet::single(1)).len(), 7);
        assert!(
            AnalyzerTypePredicate::new([MS_ms_level].into_iter().collect(), IntegerSet::single(1))
                .is_err()
        );
    }

    fn size_after(f: &str) -> usize {
        let mut msd = tiny();
        wrap(&mut msd, f).unwrap();
        msd.run.spectrum_list_ptr.as_ref().unwrap().size()
    }

    #[test]
    fn wrap_mass_analyzer() {
        assert_eq!(size_after("analyzerType ITMS"), 5);
        assert_eq!(size_after("analyzerType it"), 5);
        assert_eq!(size_after("analyzer FTMS"), 0);
        assert_eq!(size_after("analyzer Orbi"), 0);
        assert_eq!(size_after("analyzer TOF"), 0);
        assert_eq!(size_after("analyzer it 2"), 5);
        let mut msd = tiny();
        assert!(
            wrap(&mut msd, "analyzer UNEXPECTED_INPUT")
                .unwrap_err()
                .is_user_error()
        );
    }
}
