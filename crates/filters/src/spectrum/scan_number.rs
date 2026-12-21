// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_scanNumber) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_ScanNumberSet)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `scanNumber <scan_numbers>`: keep spectra whose nativeID `scan=` (or
//! `index=`) value is in an int_set; other ids count as scan number 0.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{SpectrumIdentity, SpectrumListPtr, id};

/// pwiz `SpectrumList_FilterPredicate_ScanNumberSet`.
pub struct ScanNumberSetPredicate {
    scan_number_set: IntegerSet,
    eos: bool,
}

impl ScanNumberSetPredicate {
    /// pwiz constructor.
    pub fn new(scan_number_set: IntegerSet) -> Self {
        ScanNumberSetPredicate {
            scan_number_set,
            eos: false,
        }
    }
}

impl Predicate for ScanNumberSetPredicate {
    fn accept_identity(&mut self, identity: &SpectrumIdentity) -> Result<Tribool> {
        let mut scan_number = 0;
        if identity.id.contains("scan=") {
            scan_number = id::value_as::<i32>(&identity.id, "scan").map_err(FilterError::from)?;
        } else if identity.id.starts_with("index=") {
            scan_number = id::value_as::<i32>(&identity.id, "index").map_err(FilterError::from)?;
        }
        if self.scan_number_set.has_upper_bound(scan_number) {
            self.eos = true;
        }
        Ok(Some(self.scan_number_set.contains(scan_number)))
    }
    fn done(&self) -> bool {
        self.eos // end of set
    }
    fn describe(&self) -> String {
        "set of scan numbers".into()
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create(inner, ScanNumberSetPredicate::new(IntegerSet::parsed(arg)?))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "scanNumber",
    usage: "<scan_numbers>",
    details: "This filter selects spectra by scan number.  Depending on the input data type, scan number and spectrum index are not always the same thing - scan numbers are not always contiguous, and are usually 1-based.\n<scan_numbers> is an int_set of scan numbers to be kept.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testScanNumberSet.
    use super::*;
    use crate::spectrum_list_filter::test_support::*;

    #[test]
    fn scan_number_set() {
        let mut set = IntegerSet::new();
        set.insert_range(102, 104).unwrap();
        set.insert(107);
        let f = SpectrumListFilter::create(
            create_spectrum_list("controllerType=0 controllerNumber=1 "),
            ScanNumberSetPredicate::new(set),
        )
        .unwrap();
        assert_eq!(
            ids(&*f),
            vec![
                "controllerType=0 controllerNumber=1 scan=102",
                "controllerType=0 controllerNumber=1 scan=103",
                "controllerType=0 controllerNumber=1 scan=104",
                "controllerType=0 controllerNumber=1 scan=107",
            ]
        );
    }
}
