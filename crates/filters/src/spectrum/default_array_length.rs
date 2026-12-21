// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_defaultArrayLength) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_DefaultArrayLengthSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `defaultArrayLength <peak_count_range>`: keep spectra whose data point count
//! is in an int_set (0 means unknown, so empty spectra are always dropped).

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{Spectrum, SpectrumIdentity, SpectrumListPtr};

/// pwiz `SpectrumList_FilterPredicate_DefaultArrayLengthSet`.
pub struct DefaultArrayLengthSetPredicate {
    default_array_length_set: IntegerSet,
}

impl DefaultArrayLengthSetPredicate {
    /// pwiz constructor.
    pub fn new(default_array_length_set: IntegerSet) -> Self {
        DefaultArrayLengthSetPredicate {
            default_array_length_set,
        }
    }
}

impl Predicate for DefaultArrayLengthSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        if spectrum.default_array_length == 0 {
            return Ok(None);
        }
        Ok(Some(
            self.default_array_length_set
                .contains(spectrum.default_array_length as i32),
        ))
    }
    fn describe(&self) -> String {
        "number of spectrum data points".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        DefaultArrayLengthSetPredicate::new(IntegerSet::parsed(arg)?),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "defaultArrayLength",
    usage: "<peak_count_range>",
    details: "Keeps only spectra with peak counts within <peak_count_range>, expressed as an int_set. (In mzML the peak list length is expressed as \"defaultArrayLength\", hence the name.)  For example, to include only spectra with 100 or more peaks, you would use filter \"defaultArrayLength 100-\" .",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapDefaultArrayLength.
    use crate::factory::wrap;
    use crate::tests::tiny;
    use rawbridge_msdata::model::SpectrumListPtr;

    fn run(f: &str) -> SpectrumListPtr {
        let mut msd = tiny();
        wrap(&mut msd, f).unwrap();
        msd.run.spectrum_list_ptr.clone().unwrap()
    }

    #[test]
    fn wrap_default_array_length() {
        // the minimum length is 1 (0 is the "unset" value)
        let sl = run("defaultArrayLength 0-");
        assert_eq!(sl.size(), 4);
        assert_eq!(sl.find("scan=21"), sl.size());
        // filtering out all spectra
        assert_eq!(run("defaultArrayLength 100-").size(), 0);
        // filtering out empty spectra
        let sl = run("defaultArrayLength 1-");
        assert_eq!(sl.size(), 4);
        assert_eq!(sl.find("scan=21"), sl.size());
        // filtering out spectra with defaultArrayLength > 14
        let sl = run("defaultArrayLength 15-");
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.find("scan=20"), sl.size());
        assert_eq!(sl.find("scan=21"), sl.size());
        // filtering out spectra with 0 < defaultArrayLength < 15
        let sl = run("defaultArrayLength 1-14");
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.find("scan=20"), 0);
    }
}
