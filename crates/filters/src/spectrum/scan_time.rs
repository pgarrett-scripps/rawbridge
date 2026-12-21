// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_scanTime) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_ScanTimeRange)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `scanTime [<low>,<high>] [<assumeSorted>]`: keep spectra whose first scan
//! start time (in seconds) is in the closed range. With `assumeSorted` (the
//! default) the scan stops at the first spectrum later than `high`.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{
    CVID_Unknown, MS_scan_start_time, Scan, Spectrum, SpectrumIdentity, SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_ScanTimeRange`.
pub struct ScanTimeRangePredicate {
    scan_time_low: f64,
    scan_time_high: f64,
    eos: bool,
    assume_sorted: bool,
}

impl ScanTimeRangePredicate {
    /// pwiz constructor.
    pub fn new(scan_time_low: f64, scan_time_high: f64, assume_sorted: bool) -> Self {
        ScanTimeRangePredicate {
            scan_time_low,
            scan_time_high,
            eos: false,
            assume_sorted,
        }
    }
}

impl Predicate for ScanTimeRangePredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let dummy = Scan::default();
        let scan = spectrum.scan_list.scans.first().unwrap_or(&dummy);
        let param = scan.cv_param(MS_scan_start_time);
        if param.cvid == CVID_Unknown {
            return Ok(None);
        }
        let time = param.time_in_seconds().map_err(FilterError::from)?;
        self.eos = self.assume_sorted && time > self.scan_time_high;
        Ok(Some(
            time >= self.scan_time_low && time <= self.scan_time_high,
        ))
    }
    fn done(&self) -> bool {
        self.eos // end of set
    }
    fn describe(&self) -> String {
        "scan time range".into()
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let (mut low, mut high) = (0.0, 0.0);
    let mut assume_sorted = true; // LocaleBool default
    let (mut open, mut comma, mut close) = (0u8, 0u8, 0u8);
    let mut iss = IStream::new(arg);
    iss.read_char(&mut open)
        .read_f64(&mut low)
        .read_char(&mut comma)
        .read_f64(&mut high)
        .read_char(&mut close);
    if iss.good() {
        iss.read_bool_alpha(&mut assume_sorted);
    }
    if open != b'[' || comma != b',' || close != b']' {
        return Err(FilterError::user(
            "scanTime filter argument does not have form \"[\"<startTime>,<endTime>\"]\", ignored.",
        ));
    }
    SpectrumListFilter::create(inner, ScanTimeRangePredicate::new(low, high, assume_sorted))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "scanTime",
    usage: "<scan_time_range>",
    details: "This filter selects only spectra within a given time range.\n  <scan_time_range> is a time range, specified in seconds.  For example, to select only spectra within the second minute of the run, use \"scanTime [60,119.99]\".",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testScanTimeRange and
    // SpectrumListFactoryTest.cpp testWrapScanTimeRange.
    use super::*;
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::*;
    use crate::tests::tiny;

    #[test]
    fn scan_time_range() {
        let f = SpectrumListFilter::create(
            create_spectrum_list(""),
            ScanTimeRangePredicate::new(422.5, 427.5, true),
        )
        .unwrap();
        assert_eq!(
            ids(&*f),
            vec!["scan=103", "scan=104", "scan=105", "scan=106", "scan=107"]
        );
    }

    #[test]
    fn wrap_scan_time_range() {
        let time_high = 5.9 * 60.0; // between first and second scan
        let mut msd = tiny();
        wrap(&mut msd, &format!("scanTime [0,{time_high}]")).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(ids(&*sl), vec!["scan=19"]);

        let mut msd = tiny();
        wrap(&mut msd, &format!("scanTime [0,{time_high}] false")).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        // not in scan time order (42 seconds)
        assert_eq!(
            ids(&*sl),
            vec!["scan=19", "sample=1 period=1 cycle=23 experiment=1"]
        );

        let mut msd = tiny();
        let e = wrap(&mut msd, "scanTime 0,100").unwrap_err();
        assert!(e.is_user_error());
    }
}
