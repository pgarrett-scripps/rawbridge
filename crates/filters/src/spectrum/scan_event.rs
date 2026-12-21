// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_scanEvent) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_ScanEventSet)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `scanEvent <scan_event_set>`: keep spectra whose first scan's
//! `preset scan configuration` is in an int_set.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{
    CVID_Unknown, LexicalCast, MS_preset_scan_configuration, Scan, Spectrum, SpectrumIdentity,
    SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_ScanEventSet`.
pub struct ScanEventSetPredicate {
    scan_event_set: IntegerSet,
}

impl ScanEventSetPredicate {
    /// pwiz constructor.
    pub fn new(scan_event_set: IntegerSet) -> Self {
        ScanEventSetPredicate { scan_event_set }
    }
}

impl Predicate for ScanEventSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let dummy = Scan::default();
        let scan = spectrum.scan_list.scans.first().unwrap_or(&dummy);
        let param = scan.cv_param(MS_preset_scan_configuration);
        if param.cvid == CVID_Unknown {
            return Ok(None);
        }
        let scan_event = i32::lexical_cast(&param.value).map_err(FilterError::from)?;
        Ok(Some(self.scan_event_set.contains(scan_event)))
    }
    fn describe(&self) -> String {
        "set of scan events".into()
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create(inner, ScanEventSetPredicate::new(IntegerSet::parsed(arg)?))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "scanEvent",
    usage: "<scan_event_set>",
    details: "This filter selects spectra by scan event.  For example, to include all scan events except scan event 5, use filter \"scanEvent 1-4 6-\".  A \"scan event\" is a preset scan configuration: a user-defined scan configuration that specifies the instrumental settings in which a spectrum is acquired. An instrument may cycle through a list of preset scan configurations to acquire data. This is a more generic term for the Thermo \"scan event\", which is defined in the Thermo Xcalibur glossary as: \"a mass spectrometer scan that is defined by choosing the necessary scan parameter settings. Multiple scan events can be defined for each segment of time.\".",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testScanEventSet.
    use super::*;
    use crate::spectrum_list_filter::test_support::*;

    #[test]
    fn scan_event_set() {
        let mut set = IntegerSet::new();
        set.insert_range(0, 0).unwrap();
        set.insert_range(2, 3).unwrap();
        let f =
            SpectrumListFilter::create(create_spectrum_list(""), ScanEventSetPredicate::new(set))
                .unwrap();
        // pwiz asserts size 8 and the first 7 ids; the 8th is the emission spectrum (event 2)
        assert_eq!(
            ids(&*f),
            vec![
                "scan=100", "scan=102", "scan=103", "scan=104", "scan=106", "scan=107", "scan=108",
                "scan=110"
            ]
        );
    }
}
