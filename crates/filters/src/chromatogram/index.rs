// Ported from ProteoWizard pwiz/analysis/chromatogram_processing/ChromatogramListFactory.cpp
// (filterCreator_index) and ChromatogramList_Filter.cpp (ChromatogramList_FilterPredicate_IndexSet)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `--chromatogramFilter "index <index_value_set>"`: keep chromatograms by 0-based index.

use crate::chromatogram_list_filter::{ChromatogramListFilter, ChromatogramPredicate};
use crate::error::Result;
use crate::factory::{ChromatogramFilterEntry, FilterContext, FilterInfo};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::Tribool;
use rawbridge_msdata::model::{ChromatogramIdentity, ChromatogramListPtr};
use std::sync::Arc;

/// pwiz `ChromatogramList_FilterPredicate_IndexSet`.
pub struct ChromatogramIndexSetPredicate {
    index_set: IntegerSet,
    eos: bool,
}

impl ChromatogramIndexSetPredicate {
    /// pwiz constructor.
    pub fn new(index_set: IntegerSet) -> Self {
        ChromatogramIndexSetPredicate {
            index_set,
            eos: false,
        }
    }
}

impl ChromatogramPredicate for ChromatogramIndexSetPredicate {
    fn accept_identity(&mut self, identity: &ChromatogramIdentity) -> Result<Tribool> {
        let index = identity.index as i32;
        if self.index_set.has_upper_bound(index) {
            self.eos = true;
        }
        Ok(Some(self.index_set.contains(index)))
    }
    fn done(&self) -> bool {
        self.eos
    }
    fn describe(&self) -> String {
        "set of chromatogram indices".into()
    }
}

fn create(
    _ctx: &FilterContext,
    inner: ChromatogramListPtr,
    arg: &str,
) -> Result<ChromatogramListPtr> {
    let mut p = ChromatogramIndexSetPredicate::new(IntegerSet::parsed(arg)?);
    Ok(Arc::new(ChromatogramListFilter::new(inner, &mut p)?))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "index",
    usage: "<index_value_set>",
    details: "Selects chromatograms by index - an index value 0-based numerical order in which the chromatogram appears in the input.\n  <index_value_set> is an int_set of indexes.",
};

/// Registry entry.
pub const ENTRY: Option<ChromatogramFilterEntry> =
    Some(ChromatogramFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/chromatogram_processing/ChromatogramListFactoryTest.cpp testWrap.
    use crate::factory::{wrap_chromatogram, wrap_chromatogram_list};
    use crate::tests::tiny;

    #[test]
    fn wrap() {
        let mut msd = tiny();
        assert_eq!(msd.run.chromatogram_list_ptr.as_ref().unwrap().size(), 2);
        assert_eq!(msd.all_data_processing_ptrs().len(), 2);
        assert_eq!(
            msd.all_data_processing_ptrs()[1].processing_methods.len(),
            1
        );
        // config file lines copied from the command line keep their quotes
        wrap_chromatogram(&mut msd, "'index [1,1]'").unwrap();
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), 1);
        assert_eq!(cl.chromatogram_identity(0).unwrap().id, "sic");
        assert_eq!(cl.chromatogram(0, true).unwrap().identity.index, 0);
        assert_eq!(msd.all_data_processing_ptrs().len(), 2);
        assert_eq!(
            msd.all_data_processing_ptrs()[1].processing_methods.len(),
            1
        );
        // unknown chromatogram filters are ignored, not errors
        assert!(
            wrap_chromatogram_list(cl, "bogus 1", &crate::factory::FilterContext::new(&msd))
                .unwrap()
                .is_none()
        );
        assert!(wrap_chromatogram(&mut msd, "index [x]").is_err());
    }
}
