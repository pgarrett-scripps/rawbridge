// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_sortScanTime) and SpectrumList_Sorter.cpp (SpectrumList_SorterPredicate_ScanStartTime)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `sortByScanTime`: reorder spectra by ascending first-scan start time.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::spectrum_list_filter::Tribool;
use crate::spectrum_list_sorter::{SorterPredicate, SpectrumListSorter};
use rawbridge_msdata::model::{MS_scan_start_time, Spectrum, SpectrumListPtr};
use std::sync::Arc;

/// pwiz `SpectrumList_SorterPredicate_ScanStartTime`. The key is the first
/// scan's start time in seconds, `None` when the scan list or time is missing.
pub struct ScanStartTimePredicate;

impl SorterPredicate for ScanStartTimePredicate {
    type Key = Option<f64>;

    fn key(&self, spectrum: &Spectrum) -> Result<Option<f64>> {
        if spectrum.scan_list.empty() {
            return Ok(None);
        }
        let Some(scan) = spectrum.scan_list.scans.first() else {
            // pwiz indexes scans[0] of a non-empty scanList; a list with only
            // params and no scans is treated as missing here
            return Ok(None);
        };
        let time = scan.cv_param(MS_scan_start_time);
        if time.empty() {
            return Ok(None);
        }
        Ok(Some(time.time_in_seconds().map_err(FilterError::from)?))
    }

    fn less(&self, lhs: &Option<f64>, rhs: &Option<f64>) -> Tribool {
        match (lhs, rhs) {
            (Some(l), Some(r)) => Some(l < r),
            _ => None,
        }
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, _arg: &str) -> Result<SpectrumListPtr> {
    Ok(Arc::new(SpectrumListSorter::new(
        inner,
        &ScanStartTimePredicate,
        false, // pwiz default: unstable std::sort
    )?))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "sortByScanTime",
    usage: "",
    details: "This filter reorders spectra, sorting them by ascending scan start time.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapSortScanTime.
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::ids;
    use crate::tests::{edit_tiny_spectrum, tiny};
    use rawbridge_msdata::model::*;

    #[test]
    fn wrap_sort_scan_time() {
        let mut msd = tiny();
        assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 5);
        edit_tiny_spectrum(&mut msd, 0, |s| {
            s.scan_list.scans[0].set(MS_scan_start_time, 35, UO_second)
        });
        edit_tiny_spectrum(&mut msd, 2, |s| {
            s.scan_list.scans[0].set(MS_scan_start_time, 0.5, UO_minute)
        });
        wrap(&mut msd, "sortByScanTime").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 5);
        let ids = ids(&*sl);
        assert_eq!(ids[0], "scan=21");
        assert_eq!(ids[1], "scan=19");
        assert_eq!(ids[2], "sample=1 period=1 cycle=23 experiment=1");
        // spectra are re-indexed
        assert_eq!(sl.spectrum(1, false).unwrap().identity.index, 1);
        assert_eq!(sl.spectrum(1, false).unwrap().identity.id, "scan=19");
    }

    /// Ties are ordered like MSVC `std::sort` (expected order from the verbatim
    /// MSVC code, tests/fixtures/msvc_sort.txt case `ties5_300`).
    #[test]
    fn ties_follow_msvc_std_sort() {
        let fixture = include_str!("../../tests/fixtures/msvc_sort.txt");
        let case = fixture
            .lines()
            .find(|l| l.starts_with("case ties5_300 "))
            .unwrap();
        let keys: Vec<f64> = case
            .split_whitespace()
            .skip(3)
            .map(|k| k.parse().unwrap())
            .collect();
        let expected: Vec<String> = fixture
            .lines()
            .find(|l| l.starts_with("ties5_300 "))
            .unwrap()
            .split_whitespace()
            .skip(1)
            .map(|i| format!("scan={i}"))
            .collect();
        let mut sl = SpectrumListSimple::default();
        for (i, k) in keys.iter().enumerate() {
            let mut s = Spectrum::default();
            s.identity.index = i;
            s.identity.id = format!("scan={i}");
            s.scan_list.scans.push(Scan::default());
            s.scan_list.scans[0].set(MS_scan_start_time, *k, UO_minute);
            sl.spectra.push(std::sync::Arc::new(s));
        }
        let mut msd = MSData::new();
        msd.run.spectrum_list_ptr = Some(std::sync::Arc::new(sl));
        wrap(&mut msd, "sortByScanTime").unwrap();
        let got = ids(&**msd.run.spectrum_list_ptr.as_ref().unwrap());
        assert_eq!(got, expected);
        // and that differs from a stable sort, so the test has teeth
        let mut stable: Vec<usize> = (0..keys.len()).collect();
        stable.sort_by(|a, b| keys[*a].total_cmp(&keys[*b]));
        assert_ne!(
            got,
            stable
                .iter()
                .map(|i| format!("scan={i}"))
                .collect::<Vec<_>>()
        );
    }
}
