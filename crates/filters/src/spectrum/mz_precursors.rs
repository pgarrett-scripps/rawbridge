// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_mzPrecursors) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_PrecursorMzSet)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `mzPrecursors [mz,...] [mzTol=] [target=selected|isolated] [mode=include|exclude]`:
//! keep spectra whose first precursor m/z matches a listed value (0 matches MS1).

use crate::args::{FilterMode, parse_key_value_pair, parse_key_value_pair_n};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool, ms_level};
use rawbridge_msdata::model::{
    CVID_Unknown, LexicalCast, MS_isolation_window_target_m_z, MS_selected_ion_m_z, Spectrum,
    SpectrumIdentity, SpectrumListPtr,
};

/// Which precursor m/z is compared. pwiz: `TargetMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetMode {
    /// pwiz `TargetMode_Selected`: the first selected ion m/z.
    Selected,
    /// pwiz `TargetMode_Isolated`: the isolation window target m/z.
    Isolated,
}

/// Sorted, deduplicated values: a `std::set<double>`.
pub(crate) fn to_set(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    v.dedup();
    v
}

/// `std::set::lower_bound`.
pub(crate) fn lower_bound(set: &[f64], x: f64) -> usize {
    set.partition_point(|&e| e < x)
}

/// pwiz `SpectrumList_FilterPredicate_PrecursorMzSet`.
pub struct PrecursorMzSetPredicate {
    precursor_mz_set: Vec<f64>,
    tolerance: MzTolerance,
    mode: FilterMode,
    target: TargetMode,
}

impl PrecursorMzSetPredicate {
    /// pwiz constructor.
    pub fn new(
        precursor_mz_set: Vec<f64>,
        tolerance: MzTolerance,
        mode: FilterMode,
        target: TargetMode,
    ) -> Self {
        PrecursorMzSetPredicate {
            precursor_mz_set: to_set(precursor_mz_set),
            tolerance,
            mode,
            target,
        }
    }

    fn get_precursor_mz(&self, spectrum: &Spectrum) -> Result<f64> {
        for precursor in &spectrum.precursors {
            match self.target {
                TargetMode::Selected => {
                    for si in &precursor.selected_ions {
                        let param = si.cv_param(MS_selected_ion_m_z);
                        if param.cvid != CVID_Unknown {
                            return Ok(f64::lexical_cast(&param.value)?);
                        }
                    }
                }
                TargetMode::Isolated => {
                    let param = precursor
                        .isolation_window
                        .cv_param(MS_isolation_window_target_m_z);
                    if param.cvid != CVID_Unknown {
                        return Ok(f64::lexical_cast(&param.value)?);
                    }
                }
            }
        }
        Ok(0.0)
    }
}

impl Predicate for PrecursorMzSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let precursor_mz = self.get_precursor_mz(spectrum)?;
        if precursor_mz == 0.0 {
            match ms_level(spectrum)? {
                None => return Ok(None),
                // if not level 1, it should have a precursor, so request more metadata
                Some(l) if l != 1 => return Ok(None),
                _ => {}
            }
        }
        let set = &self.precursor_mz_set;
        let lb = lower_bound(set, self.tolerance.sub_from(precursor_mz));
        let ub = lower_bound(set, self.tolerance.add_to(precursor_mz));
        let found = lb != ub || (lb < set.len() && set[lb] == precursor_mz);
        Ok(Some(match self.mode {
            FilterMode::Include => found,
            FilterMode::Exclude => !found,
        }))
    }
    fn describe(&self) -> String {
        "set of precursor M/Zs".into()
    }
}

/// Reads `[v1,v2,...]` the way pwiz does (`isdigit(peek())` loop); returns
/// (open, close, values).
pub(crate) fn parse_bracket_list(arg: &str) -> (u8, u8, Vec<f64>) {
    let (mut open, mut comma, mut close) = (0u8, 0u8, 0u8);
    let mut values = Vec::new();
    let mut iss = IStream::new(arg);
    iss.read_char(&mut open);
    while iss.peek().is_some_and(|c| c.is_ascii_digit()) {
        let mut mz = 0.0;
        iss.read_f64(&mut mz);
        values.push(mz);
        if iss.peek() == Some(b',') {
            iss.read_char(&mut comma);
        }
    }
    iss.read_char(&mut close);
    (open, close, values)
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let mz_tol =
        parse_key_value_pair_n(&mut arg, "mzTol=", MzTolerance::new(10.0, MzUnits::Ppm), 2)?;
    let target_str = parse_key_value_pair(&mut arg, "target=", String::from("selected"))?;
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;

    let target = if target_str == "isolated" {
        TargetMode::Isolated
    } else if target_str == "selected" {
        TargetMode::Selected
    } else {
        return Err(FilterError::user(format!(
            "[SpectrumListFactory::filterCreator_mzPrecursors()] invalid value for 'target' parameter: {target_str}"
        )));
    };

    let (open, close, set_mz) = parse_bracket_list(&arg);
    if open != b'[' || close != b']' {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_mzPrecursors()] expected a list of m/z values formatted like \"[123.4,567.8,789.0]\"",
        ));
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        PrecursorMzSetPredicate::new(set_mz, mz_tol, mode, target),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "mzPrecursors",
    usage: "<precursor_mz_list> [mzTol=<mzTol (10 ppm)>] [target=<selected|isolated> (selected)] [mode=<include|exclude (include)>]",
    details: "Filters spectra based on precursor m/z values found in the <precursor_mz_list>, with <mzTol> m/z tolerance. To retain only spectra with precursor m/z values of 123.4 and 567.8, use --filter \"mzPrecursors [123.4,567.8]\". Note that this filter will drop MS1 scans unless you include 0.0 in the list of precursor values.   <mzTol> is optional and must be specified as a number and units (PPM or MZ). For example, \"5 PPM\" or \"2.1 MZ\".\n   <target> is optional and must be either \"selected\" (the default) or \"isolated\". It determines whether the isolated m/z or the selected m/z is used for the \"precursor m/z\"\n   <mode> is optional and must be either \"include\" (the default) or \"exclude\".  If \"exclude\" is used, the filter drops spectra that match the various criteria instead of keeping them.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapPrecursorMzSet.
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
    fn wrap_precursor_mz_set() {
        // default tolerance does not match to 445.34
        assert!(run("mzPrecursors [445]").is_empty());
        assert_eq!(run("mzPrecursors [445] mzTol=1mz"), vec!["scan=20"]);
        // mzTol should still parse correctly with a space
        assert_eq!(run("mzPrecursors [445] mzTol=1.0 mz"), vec!["scan=20"]);
        // only 1 MS2 left, but MS1s aren't excluded now
        assert_eq!(
            run("mzPrecursors [445.34] mode=exclude"),
            vec!["scan=19", "scan=21", "scan=22", S23]
        );
        // bring back the MS1s explicitly
        assert_eq!(
            run("mzPrecursors [0,445.34]"),
            vec!["scan=19", "scan=20", "scan=21", S23]
        );
        assert_eq!(
            run("mzPrecursors [0,445.34] target=selected"),
            vec!["scan=19", "scan=20", "scan=21", S23]
        );
        assert_eq!(run("mzPrecursors [445.3] target=isolated"), vec!["scan=20"]);
        // tolerance too tight to match to 445.3
        assert!(run("mzPrecursors [445.34] target=isolated").is_empty());

        let mut msd = tiny();
        assert_eq!(
            wrap(&mut msd, "mzPrecursors mode=include").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_mzPrecursors()] expected a list of m/z values formatted like \"[123.4,567.8,789.0]\""
            )
        );
        assert_eq!(
            wrap(&mut msd, "mzPrecursors [0,445.34] target=42").unwrap_err(),
            FilterError::user(
                "[SpectrumListFactory::filterCreator_mzPrecursors()] invalid value for 'target' parameter: 42"
            )
        );
    }
}
