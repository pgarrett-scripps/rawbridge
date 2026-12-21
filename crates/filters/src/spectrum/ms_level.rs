// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_msLevel)
// and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_MSLevelSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `msLevel <mslevels>`: keep spectra whose MS level is in an int_set
//! (non-MS spectra count as level 0).

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{
    Predicate, SpectrumListFilter, Tribool, is_mass_spectrum, ms_level,
};
use rawbridge_msdata::model::{Spectrum, SpectrumIdentity, SpectrumListPtr};

/// pwiz `SpectrumList_FilterPredicate_MSLevelSet`.
pub struct MsLevelSetPredicate {
    ms_level_set: IntegerSet,
}

impl MsLevelSetPredicate {
    /// pwiz constructor.
    pub fn new(ms_level_set: IntegerSet) -> Self {
        MsLevelSetPredicate { ms_level_set }
    }
}

impl Predicate for MsLevelSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        match is_mass_spectrum(spectrum) {
            None => return Ok(None),
            // non-MS spectra are considered ms level 0
            Some(false) => return Ok(Some(self.ms_level_set.contains(0))),
            Some(true) => {}
        }
        Ok(ms_level(spectrum)?.map(|l| self.ms_level_set.contains(l)))
    }
    fn describe(&self) -> String {
        "set of MS levels".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        MsLevelSetPredicate::new(IntegerSet::parsed(arg)?),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "msLevel",
    usage: "<mslevels>",
    details: "This filter selects only spectra with the indicated <mslevels>, expressed as an int_set.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testMSLevelSet and SpectrumListFactoryTest.cpp testWrapMSLevel.
    use super::*;
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::*;
    use crate::tests::tiny;

    fn filter(set: IntegerSet) -> Vec<String> {
        ids(
            &*SpectrumListFilter::create(create_spectrum_list(""), MsLevelSetPredicate::new(set))
                .unwrap(),
        )
    }

    #[test]
    fn ms_level_set() {
        assert_eq!(
            filter(IntegerSet::single(1)),
            vec!["scan=100", "scan=103", "scan=106", "scan=109"]
        );
        assert_eq!(
            filter(IntegerSet::single(2)),
            vec![
                "scan=101", "scan=102", "scan=104", "scan=105", "scan=107", "scan=108"
            ]
        );
        assert_eq!(filter(IntegerSet::single(0)), vec!["scan=110"]);
    }

    #[test]
    fn wrap_ms_level() {
        let mut msd = tiny();
        assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 5);
        wrap(&mut msd, "msLevel 2").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=20");
        assert_eq!(msd.count_filters_applied(), 1);
    }
}
