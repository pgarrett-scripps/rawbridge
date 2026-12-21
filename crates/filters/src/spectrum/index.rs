// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_index)
// and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_IndexSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `index <index_value_set>`: keep spectra by 0-based index.

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{SpectrumIdentity, SpectrumListPtr};

/// pwiz `SpectrumList_FilterPredicate_IndexSet`.
pub struct IndexSetPredicate {
    index_set: IntegerSet,
    eos: bool,
}

impl IndexSetPredicate {
    /// pwiz constructor.
    pub fn new(index_set: IntegerSet) -> Self {
        IndexSetPredicate {
            index_set,
            eos: false,
        }
    }
}

impl Predicate for IndexSetPredicate {
    fn accept_identity(&mut self, identity: &SpectrumIdentity) -> Result<Tribool> {
        let index = identity.index as i32;
        if self.index_set.has_upper_bound(index) {
            self.eos = true;
        }
        Ok(Some(self.index_set.contains(index)))
    }
    fn done(&self) -> bool {
        self.eos // end of set
    }
    fn describe(&self) -> String {
        "set of spectrum indices".into()
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let index_set = IntegerSet::parsed(arg)?;
    SpectrumListFilter::create(inner, IndexSetPredicate::new(index_set))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "index",
    usage: "<index_value_set>",
    details: "Selects spectra by index - an index value 0-based numerical order in which the spectrum appears in the input.\n  <index_value_set> is an int_set of indexes.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testIndexSet.
    use super::*;
    use crate::spectrum_list_filter::test_support::*;

    #[test]
    fn index_set() {
        let mut set = IntegerSet::new();
        set.insert_range(3, 5).unwrap();
        set.insert(7);
        set.insert(9);
        let f = SpectrumListFilter::create(create_spectrum_list(""), IndexSetPredicate::new(set))
            .unwrap();
        assert_eq!(
            ids(&*f),
            vec!["scan=103", "scan=104", "scan=105", "scan=107", "scan=109"]
        );
    }
}
