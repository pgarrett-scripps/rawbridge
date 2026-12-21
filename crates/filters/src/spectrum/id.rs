// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_id)
// and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_IdSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `id <id_set>`: keep spectra whose nativeID is in a `;`-separated list.

use crate::args::trim;
use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{SpectrumIdentity, SpectrumListPtr};
use std::collections::BTreeSet;

/// pwiz `SpectrumList_FilterPredicate_IdSet`.
pub struct IdSetPredicate {
    id_set: BTreeSet<String>,
}

impl IdSetPredicate {
    /// pwiz constructor.
    pub fn new(id_set: BTreeSet<String>) -> Self {
        IdSetPredicate { id_set }
    }
}

impl Predicate for IdSetPredicate {
    fn accept_identity(&mut self, identity: &SpectrumIdentity) -> Result<Tribool> {
        Ok(Some(self.id_set.contains(&identity.id)))
    }
    fn describe(&self) -> String {
        "set of spectrum ids".into()
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let id_set = arg.split(';').map(|id| trim(id).to_string()).collect();
    SpectrumListFilter::create(inner, IdSetPredicate::new(id_set))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "id",
    usage: "<id_set>",
    details: "Selects one or more spectra by native IDs separated by semicolon (;).\n  <id_set> is a semicolon-delimited set of ids.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    use crate::factory::wrap;
    use crate::tests::tiny;

    #[test]
    fn id_set() {
        let mut msd = tiny();
        wrap(
            &mut msd,
            "id scan=21 ; sample=1 period=1 cycle=23 experiment=1;scan=99",
        )
        .unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=21");
        assert_eq!(sl.spectrum_identity(1).unwrap().index, 1);
    }
}
