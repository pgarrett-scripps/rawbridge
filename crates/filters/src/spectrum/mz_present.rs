// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_mzPresent)
// and SpectrumList_Filter.hpp/.cpp (SpectrumList_FilterPredicate_MzPresent) at ed8dc8a (Apache-2.0). See NOTICE.

//! `mzPresent [mz,...] [mzTol=] [type=] [threshold=] [orientation=] [mode=]`:
//! keep (or drop) spectra that have a data point within tolerance of a listed
//! m/z among the points surviving a `threshold` filter.
//!
//! pwiz thresholds a shallow copy of the spectrum, so with an in-memory inner
//! list its arrays are edited in place; here the copy is copy-on-write and the
//! inner list is never modified. File-backed lists re-read each spectrum, so
//! output is the same.

use super::mz_precursors::{parse_bracket_list, to_set};
use super::threshold::{ThresholdFilter, ThresholdingByType, ThresholdingOrientation};
use crate::args::{FilterMode, parse_key_value_pair, parse_key_value_pair_n, trim};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::peak_filter::SpectrumDataFilter;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{DetailLevel, Spectrum, SpectrumIdentity, SpectrumListPtr};

/// pwiz `SpectrumList_FilterPredicate_MzPresent`.
pub struct MzPresentPredicate {
    mzt: MzTolerance,
    mz_set: Vec<f64>,
    tf: ThresholdFilter,
    mode: FilterMode,
}

impl MzPresentPredicate {
    /// pwiz constructor (`mz_set` becomes a `std::set<double>`).
    pub fn new(mzt: MzTolerance, mz_set: Vec<f64>, tf: ThresholdFilter, mode: FilterMode) -> Self {
        MzPresentPredicate {
            mzt,
            mz_set: to_set(mz_set),
            tf,
            mode,
        }
    }
}

impl Predicate for MzPresentPredicate {
    fn suggested_detail_level(&self) -> DetailLevel {
        DetailLevel::FullData
    }

    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }

    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        if spectrum.get_mz_array().is_none() || spectrum.get_intensity_array().is_none() {
            return Ok(None);
        }

        // threshold spectrum
        let mut thresholded = spectrum.clone();
        self.tf.apply(&mut thresholded)?;

        let mz_array = thresholded
            .get_mz_array()
            .expect("thresholding keeps the m/z array");
        for &mz in &mz_array.data {
            for &set_mz in &self.mz_set {
                if MzTolerance::is_within_tolerance(set_mz, mz, &self.mzt) {
                    return Ok(Some(self.mode == FilterMode::Include));
                }
            }
        }
        Ok(Some(self.mode == FilterMode::Exclude))
    }

    fn describe(&self) -> String {
        "set of M/Zs in spectrum".into()
    }
}

/// pwiz `filterCreator_mzPresent`.
fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();

    let mz_tol = parse_key_value_pair_n(&mut arg, "mzTol=", MzTolerance::new(0.5, MzUnits::Mz), 2)?;
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;
    let by_type_arg = parse_key_value_pair(&mut arg, "type=", String::from("count"))?;
    let threshold = parse_key_value_pair(&mut arg, "threshold=", 10000.0)?;
    let orientation_arg =
        parse_key_value_pair(&mut arg, "orientation=", String::from("most-intense"))?;

    let by_type = ThresholdingByType::from_keyword(&by_type_arg).ok_or_else(|| {
        FilterError::user(
            "[SpectrumListFactory::filterCreator_mzPresent()] invalid 'type' parameter (expected 'count', 'count-after-ties', 'absolute', 'tic-relative', 'bpi-relative', or 'tic-cutoff')",
        )
    })?;
    let orientation = ThresholdingOrientation::from_keyword(&orientation_arg).ok_or_else(|| {
        FilterError::user(
            "[SpectrumListFactory::filterCreator_mzPresent()] invalid 'orientation' parameter (expected \"most-intense\" or \"least-intense\")",
        )
    })?;

    let (open, close, set_mz) = parse_bracket_list(trim(&arg));
    if open != b'[' || close != b']' {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_mzPresent()] mzPresent filter expected a list of mz values like \"[100,200,300.4]\"",
        ));
    }

    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        MzPresentPredicate::new(
            mz_tol,
            set_mz,
            ThresholdFilter::with_all_levels(by_type, threshold, orientation),
            mode,
        ),
    )
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "mzPresent",
    usage: "<mz_list> [mzTol=<tolerance> (0.5 mz)] [type=<type> (count)] [threshold=<threshold> (10000)] [orientation=<orientation> (most-intense)] [mode=<include|exclude (include)>]",
    details: "This filter includes or excludes spectra depending on whether the specified peaks are present.\n   <mz_list> is a list of mz values of the form [mz1,mz2, ... mzn] (for example, \"[100, 300, 405.6]\"). Spectra which contain peaks within <tolerance> of any of these values will be kept.\n   <tolerance> is specified as a number and units (PPM or MZ). For example, \"5 PPM\" or \"2.1 MZ\".\n   <type>, <threshold>, and <orientation> operate as in the \"threshold\" filter (see above).\n   <include|exclude> is optional and has value \"include\" (the default) or \"exclude\".  If \"exclude\" is used the filter drops spectra that match the various criteria instead of keeping them.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz SpectrumListFactoryTest.cpp (testWrapMZPresent) at ed8dc8a;
    // the error and no-processing-method cases are ours.
    use crate::error::FilterError;
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::ids;
    use crate::tests::tiny;

    fn run(f: &str) -> Vec<String> {
        let mut msd = tiny();
        wrap(&mut msd, f).unwrap();
        ids(&**msd.run.spectrum_list_ptr.as_ref().unwrap())
    }

    const S23: &str = "sample=1 period=1 cycle=23 experiment=1";

    #[test]
    fn wrap_mz_present() {
        // tiny spectra have simple m/z lists:
        // s19: 0,1,2,...,15     15,14,13,...,0
        // s20: 0,2,4,6,...,20   20,18,16,...,0
        // s21: no data points
        // s22: 0,2,4,6,...,20   20,18,16,...,0
        // s23: 0,1,2,...,15     15,14,13,...,0
        assert_eq!(
            run("mzPresent [1.6] type=count threshold=100 orientation=most-intense"),
            vec!["scan=19", "scan=20", "scan=22", S23]
        );
        // mzTol should still parse correctly with a space; with this tight tolerance no spectra will match
        assert!(run("mzPresent [1.6] mzTol=1 ppm").is_empty());
        assert_eq!(run("mzPresent [0]").len(), 4);
        assert_eq!(
            run("mzPresent [0] type=absolute threshold=17 orientation=most-intense mode=include"),
            vec!["scan=20", "scan=22"]
        );
        assert_eq!(
            run("mzPresent [0] type=absolute threshold=17 orientation=most-intense mode=exclude"),
            vec!["scan=19", "scan=21", S23]
        );
    }

    #[test]
    fn inner_list_is_not_modified_and_no_processing_method() {
        let mut msd = tiny();
        let inner = msd.run.spectrum_list_ptr.clone().unwrap();
        let methods = inner
            .data_processing_ptr()
            .unwrap()
            .processing_methods
            .len();
        wrap(&mut msd, "mzPresent [0] type=count threshold=1").unwrap();
        assert_eq!(inner.spectrum(0, true).unwrap().default_array_length, 15);
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.spectrum(0, true).unwrap().default_array_length, 15);
        assert_eq!(
            sl.data_processing_ptr().unwrap().processing_methods.len(),
            methods
        );
    }

    #[test]
    fn bad_arguments() {
        let mut msd = tiny();
        assert_eq!(
            wrap(&mut msd, "mzPresent [100] type=bogus").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_mzPresent()] invalid 'type' parameter (expected 'count', 'count-after-ties', 'absolute', 'tic-relative', 'bpi-relative', or 'tic-cutoff')"
            )
        );
        assert_eq!(
            wrap(&mut msd, "mzPresent [100] orientation=up").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_mzPresent()] invalid 'orientation' parameter (expected \"most-intense\" or \"least-intense\")"
            )
        );
        assert_eq!(
            wrap(&mut msd, "mzPresent 100").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_mzPresent()] mzPresent filter expected a list of mz values like \"[100,200,300.4]\""
            )
        );
        let e = wrap(&mut msd, "mzPresent [100] threshold=abc").unwrap_err();
        assert!(!e.is_user_error(), "{e:?}");
        let e = wrap(&mut msd, "mzPresent [100] mzTol=5 furlongs").unwrap_err();
        assert!(!e.is_user_error(), "{e:?}");
    }
}
