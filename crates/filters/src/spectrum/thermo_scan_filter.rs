// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_thermoScanFilterFilter) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_ThermoScanFilter) at ed8dc8a (Apache-2.0). See NOTICE.

//! `thermoScanFilter <exact|contains> <include|exclude> <match string>`:
//! select spectra by the first scan's `filter string`.

use crate::args::{to_upper, trim};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{
    CVID_Unknown, MS_filter_string, Scan, Spectrum, SpectrumIdentity, SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_ThermoScanFilter`.
pub struct ThermoScanFilterPredicate {
    match_string: String,
    match_exact: bool,
    inverse: bool,
}

impl ThermoScanFilterPredicate {
    /// pwiz constructor.
    pub fn new(match_string: impl Into<String>, match_exact: bool, inverse: bool) -> Self {
        ThermoScanFilterPredicate {
            match_string: match_string.into(),
            match_exact,
            inverse,
        }
    }
}

impl Predicate for ThermoScanFilterPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let dummy = Scan::default();
        let scan = spectrum.scan_list.scans.first().unwrap_or(&dummy);
        let param = scan.cv_param(MS_filter_string);
        if param.cvid == CVID_Unknown {
            return Ok(None);
        }
        let mut pass = if self.match_exact {
            param.value == self.match_string
        } else {
            param.value.contains(&self.match_string)
        };
        if self.inverse {
            pass = !pass;
        }
        Ok(Some(pass))
    }
    fn describe(&self) -> String {
        "Thermo scan filter pattern".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let (mut match_exact_arg, mut include_arg, mut match_string_arg) =
        (String::new(), String::new(), String::new());
    parser
        .read_token(&mut match_exact_arg)
        .read_token(&mut include_arg);
    parser.getline(&mut match_string_arg);
    let match_string = trim(&match_string_arg).to_string();

    let match_exact = match to_upper(&match_exact_arg).as_str() {
        "EXACT" => true,
        "CONTAINS" => false,
        _ => {
            return Err(FilterError::user(
                "[SpectrumListFactory::filterCreator_thermoScanFilterFilter()] invalid filter argument for <exact or contains>. Valid options are: exact, contains",
            ));
        }
    };
    let inverse = match to_upper(&include_arg).as_str() {
        "INCLUDE" => false,
        "EXCLUDE" => true,
        _ => {
            return Err(FilterError::user(
                "[SpectrumListFactory::filterCreator_thermoScanFilterFilter()] invalid filter argument for <include or exclude>. Valid options are: include, exclude",
            ));
        }
    };
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        ThermoScanFilterPredicate::new(match_string, match_exact, inverse),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "thermoScanFilter",
    usage: "<exact|contains> <include|exclude> <match string>",
    details: "   Includes or excludes scans based on the scan filter (Thermo instrumentation only).\n   <exact|contains>: If \"exact\" is set, spectra only match the search string if there is an exact match.\n                     If \"contains\" is set, spectra match the search string if the search string is \n                     contained somewhere in the scan filter.\n   <include|exclude>: If \"include\" is set, only spectra that match the filter will be kept.\n                      If \"exclude\" is set, only spectra that do NOT match the filter will be kept.\n                     used the filter drops data points that match the various criteria instead of keeping them.   <match string> specifies the search string to be compared to each scan filter (it may contain spaces)\n",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumList_FilterTest.cpp testThermoFilterFilter and
    // SpectrumListFactoryTest.cpp testWrapThermoScanFilter.
    use super::*;
    use crate::factory::wrap_list;
    use crate::spectrum_list_filter::test_support::*;
    use crate::tests::{edit_tiny_spectrum, tiny};

    #[test]
    fn thermo_filter_filter() {
        let sl = create_spectrum_list("");
        let run = |q: &str, exact, inverse| {
            ids(&*SpectrumListFilter::create(
                sl.clone(),
                ThermoScanFilterPredicate::new(q, exact, inverse),
            )
            .unwrap())
        };
        let q = "395.0000-1005.0000";
        assert_eq!(run(q, false, false), vec!["scan=103", "scan=109"]);
        assert_eq!(
            run(q, false, true),
            vec![
                "scan=100", "scan=101", "scan=102", "scan=104", "scan=105", "scan=106", "scan=107",
                "scan=108"
            ]
        );
        assert_eq!(
            run("ms2", false, true),
            vec!["scan=100", "scan=103", "scan=106", "scan=109"]
        );
        let q = "FTMS + p NSI SIM ms [395.0000-1005.0000]";
        assert_eq!(run(q, true, false), vec!["scan=103", "scan=109"]);
        assert_eq!(run(q, true, true).len(), 8);
    }

    #[test]
    fn wrap_thermo_scan_filter() {
        let mut msd = tiny();
        // intializeTinyWithThermoFilter
        let lines = [
            "FTMS + p NSI SIM ms [595.0000-655.0000]".to_string(),
            "FTMS + c NSI Full ms2 500.0000@etd30.00 [100.0000-2000.0000]".to_string(),
            "ITMS + c NSI Full ms2 600.0000@cid30.00 [100.0000-2000.0000]".to_string(),
            "FTMS + p NSI SIM ms [395.0000-1005.0000]".to_string(),
            "ITMS + c NSI Full ms2 800.0000@hcd30.00 [100.0000-2000.0000]".to_string(),
        ];
        for (i, line) in lines.into_iter().enumerate() {
            edit_tiny_spectrum(&mut msd, i, |s| {
                s.scan_list.scans[0].set_value(MS_filter_string, line)
            });
        }
        let original = msd.run.spectrum_list_ptr.clone().unwrap();
        let run = |f: &str| {
            ids(&*wrap_list(
                original.clone(),
                f,
                &crate::factory::FilterContext::new(&msd),
            )
            .unwrap())
        };
        assert_eq!(
            run("thermoScanFilter contains include 395.0000-1005.0000"),
            vec!["scan=22"]
        );
        assert_eq!(
            run("thermoScanFilter contains exclude 395.0000-1005.0000"),
            vec![
                "scan=19",
                "scan=20",
                "scan=21",
                "sample=1 period=1 cycle=23 experiment=1"
            ]
        );
        assert_eq!(
            run("thermoScanFilter exact include FTMS + p NSI SIM ms [395.0000-1005.0000]"),
            vec!["scan=22"]
        );
        // should not exclude anything
        assert_eq!(
            run("thermoScanFilter exact exclude TMS + p NSI SIM ms [395.0000-1005.0000]").len(),
            5
        );
        assert!(
            wrap_list(
                original.clone(),
                "thermoScanFilter fuzzy include x",
                &crate::factory::FilterContext::new(&msd)
            )
            .unwrap_err()
            .is_user_error()
        );
    }
}
