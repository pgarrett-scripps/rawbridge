// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_isolationWidth) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_IsolationWidthSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `isolationWidth [w,...] [mzTol=] [mode=]`: keep spectra whose first
//! precursor isolation width (upper + |lower| offset) matches a listed width
//! (0 matches MS1).

use crate::args::{FilterMode, parse_key_value_pair, parse_key_value_pair_n};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::spectrum::mz_precursors::{lower_bound, parse_bracket_list, to_set};
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool, ms_level};
use rawbridge_msdata::model::{
    MS_isolation_window_lower_offset, MS_isolation_window_upper_offset, Spectrum, SpectrumIdentity,
    SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_IsolationWidthSet`.
pub struct IsolationWidthSetPredicate {
    isolation_width_set: Vec<f64>,
    tolerance: MzTolerance,
    mode: FilterMode,
}

impl IsolationWidthSetPredicate {
    /// pwiz constructor.
    pub fn new(widths: Vec<f64>, tolerance: MzTolerance, mode: FilterMode) -> Self {
        IsolationWidthSetPredicate {
            isolation_width_set: to_set(widths),
            tolerance,
            mode,
        }
    }

    /// pwiz `getIsolationWidth`.
    fn get_isolation_width(spectrum: &Spectrum) -> Result<f64> {
        for precursor in &spectrum.precursors {
            let w = &precursor.isolation_window;
            let upper = w.cv_param(MS_isolation_window_upper_offset);
            let lower = w.cv_param(MS_isolation_window_lower_offset);
            if upper.empty() || lower.empty() {
                continue;
            }
            return Ok(upper.value_as::<f64>()? + lower.value_as::<f64>()?.abs());
        }
        Ok(0.0)
    }
}

impl Predicate for IsolationWidthSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let width = Self::get_isolation_width(spectrum)?;
        if width == 0.0 {
            match ms_level(spectrum)? {
                None => return Ok(None),
                Some(l) if l != 1 => return Ok(None),
                _ => {}
            }
        }
        let set = &self.isolation_width_set;
        let lb = lower_bound(set, self.tolerance.sub_from(width));
        let ub = lower_bound(set, self.tolerance.add_to(width));
        let found = lb != ub || (lb < set.len() && set[lb] == width);
        Ok(Some(match self.mode {
            FilterMode::Include => found,
            FilterMode::Exclude => !found,
        }))
    }
    fn describe(&self) -> String {
        "set of precursor isolation window widths".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let mz_tol =
        parse_key_value_pair_n(&mut arg, "mzTol=", MzTolerance::new(10.0, MzUnits::Ppm), 2)?;
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;
    let (open, close, set_mz) = parse_bracket_list(&arg);
    if open != b'[' || close != b']' {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_isolationWidth()] expected a list of m/z values formatted like \"[1.23,5.67,7.89]\"",
        ));
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        IsolationWidthSetPredicate::new(set_mz, mz_tol, mode),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "isolationWidth",
    usage: "<isolation_width_list> [mzTol=<mzTol (10 ppm)>] [mode=<include|exclude (include)>]",
    details: "Filters spectra based on precursor isolation width values found in the <isolation_width_list>, with <mzTol> m/z tolerance. To retain only spectra with isolation width values of 1.5 and 2.3, use --filter \"isolationWidth [1.5,2.3]\". Note that this filter will drop MS1 scans unless you include 0.0 in the list of isolation width values.   <mzTol> is optional and must be specified as a number and units (PPM or MZ). For example, \"5 PPM\" or \"2.1 MZ\".\n   <mode> is optional and must be either \"include\" (the default) or \"exclude\".  If \"exclude\" is used, the filter drops spectra that match the various criteria instead of keeping them.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapIsolationWidthSet.
    use crate::error::FilterError;
    use crate::factory::wrap;
    use crate::spectrum_list_filter::test_support::ids;
    use crate::tests::tiny;

    fn run(f: &str) -> Vec<String> {
        let mut msd = tiny();
        wrap(&mut msd, f).unwrap();
        ids(&**msd.run.spectrum_list_ptr.as_ref().unwrap())
    }

    const ALL: [&str; 5] = [
        "scan=19",
        "scan=20",
        "scan=21",
        "scan=22",
        "sample=1 period=1 cycle=23 experiment=1",
    ];

    #[test]
    fn wrap_isolation_width_set() {
        // default tolerance does not match to 1.0 (-0.5, 0.5)
        assert!(run("isolationWidth [0.9]").is_empty());
        let r = run("isolationWidth [0.9] mzTol=0.2mz");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], "scan=20");
        let r = run("isolationWidth [0.9] mzTol=0.2 mz");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], "scan=20");
        assert_eq!(run("isolationWidth [0.9] mode=exclude"), ALL);
        assert_eq!(run("isolationWidth [0,1.0]"), ALL);
        let mut msd = tiny();
        assert_eq!(
            wrap(&mut msd, "isolationWidth mode=include").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_isolationWidth()] expected a list of m/z values formatted like \"[1.23,5.67,7.89]\""
            )
        );
    }
}
