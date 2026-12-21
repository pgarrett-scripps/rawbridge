// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_isolationWindows) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_IsolationWindowSet) at ed8dc8a (Apache-2.0). See NOTICE.

//! `isolationWindows [low,high] ... [mzTol=] [mode=]`: keep spectra whose
//! first complete precursor isolation window matches a listed window
//! (`[0,0]` matches MS1).

use crate::args::{FilterMode, parse_key_value_pair, parse_key_value_pair_n};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool, ms_level};
use rawbridge_msdata::model::{
    MS_isolation_window_lower_offset, MS_isolation_window_target_m_z,
    MS_isolation_window_upper_offset, Spectrum, SpectrumIdentity, SpectrumListPtr,
};

type Window = (f64, f64);

/// `std::pair<double,double>::operator<` (kept literal so NaN behaves as in pwiz).
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn pair_less(a: &Window, b: &Window) -> bool {
    a.0 < b.0 || (!(b.0 < a.0) && a.1 < b.1)
}

/// pwiz `SpectrumList_FilterPredicate_IsolationWindowSet`.
pub struct IsolationWindowSetPredicate {
    isolation_window_set: Vec<Window>,
    tolerance: MzTolerance,
    mode: FilterMode,
}

impl IsolationWindowSetPredicate {
    /// pwiz constructor.
    pub fn new(windows: Vec<Window>, tolerance: MzTolerance, mode: FilterMode) -> Self {
        let mut set = windows;
        set.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        set.dedup_by(|a, b| *a == *b);
        IsolationWindowSetPredicate {
            isolation_window_set: set,
            tolerance,
            mode,
        }
    }

    /// pwiz `getIsolationWindow`: (target - |lower offset|, target + upper offset)
    /// of the first precursor with all three terms, else (0, 0).
    fn get_isolation_window(spectrum: &Spectrum) -> Result<Window> {
        for precursor in &spectrum.precursors {
            let w = &precursor.isolation_window;
            let upper = w.cv_param(MS_isolation_window_upper_offset);
            let lower = w.cv_param(MS_isolation_window_lower_offset);
            let target = w.cv_param(MS_isolation_window_target_m_z);
            if upper.empty() || lower.empty() || target.empty() {
                continue;
            }
            let mz = target.value_as::<f64>()?;
            return Ok((
                mz - lower.value_as::<f64>()?.abs(),
                mz + upper.value_as::<f64>()?,
            ));
        }
        Ok((0.0, 0.0))
    }
}

impl Predicate for IsolationWindowSetPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let window = Self::get_isolation_window(spectrum)?;
        if window.0 + window.1 == 0.0 {
            match ms_level(spectrum)? {
                None => return Ok(None),
                Some(l) if l != 1 => return Ok(None),
                _ => {}
            }
        }
        let t = &self.tolerance;
        let lower = (t.sub_from(window.0), t.sub_from(window.1));
        let upper = (t.add_to(window.0), t.add_to(window.1));
        let set = &self.isolation_window_set;
        let lb = set.partition_point(|e| pair_less(e, &lower));
        let ub = set.partition_point(|e| pair_less(e, &upper));
        let found = lb != ub
            || (lb < set.len() && set[lb] == window)
            || (ub < set.len() && set[ub] == window);
        Ok(Some(match self.mode {
            FilterMode::Include => found,
            FilterMode::Exclude => !found,
        }))
    }
    fn describe(&self) -> String {
        "set of precursor isolation windows".into()
    }
}

const EXPECTED: &str = "[SpectrumListFactory::filterCreator_isolationWindows()] expected a list of isolation windows formatted like \"[123.4,234.5] [345.6,456.7]\"";

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let mz_tol =
        parse_key_value_pair_n(&mut arg, "mzTol=", MzTolerance::new(10.0, MzUnits::Ppm), 2)?;
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;

    let (mut open, mut comma, mut close) = (0u8, 0u8, 0u8);
    let mut window: Window = (0.0, 0.0);
    let mut set_mz = Vec::new();
    let mut iss = IStream::new(&arg);
    while iss.ok() {
        iss.read_char(&mut open);
        if open != b'[' {
            break;
        }
        iss.read_f64(&mut window.0)
            .read_char(&mut comma)
            .read_f64(&mut window.1)
            .read_char(&mut close);
        if open != b'[' || comma != b',' || close != b']' {
            return Err(FilterError::user(EXPECTED));
        }
        set_mz.push(window);
    }
    if set_mz.is_empty() {
        return Err(FilterError::user(EXPECTED));
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        IsolationWindowSetPredicate::new(set_mz, mz_tol, mode),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "isolationWindows",
    usage: "<isolation_window_list> [mzTol=<mzTol (10 ppm)>] [mode=<include|exclude (include)>]",
    details: "Filters spectra based on precursor isolation windows found in the <isolation_window_list>, with <mzTol> m/z tolerance. To retain only spectra with isolation windows [123.4,153.4] and [567.8,617.8], use --filter \"isolationWindows [123.4,153.4] [567.8,617.8]\". Note that this filter will drop MS1 scans unless you include [0,0] in the list of isolation windows.   <mzTol> is optional and must be specified as a number and units (PPM or MZ). For example, \"5 PPM\" or \"2.1 MZ\".\n   <mode> is optional and must be either \"include\" (the default) or \"exclude\".  If \"exclude\" is used, the filter drops spectra that match the various criteria instead of keeping them.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapIsolationWindowSet.
    use super::EXPECTED;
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
    fn wrap_isolation_window_set() {
        // default tolerance does not match to 1.0 (-0.5, 0.5)
        assert!(run("isolationWindows [444,446]").is_empty());
        assert_eq!(run("isolationWindows [444,446] mzTol=1mz"), vec!["scan=20"]);
        assert_eq!(
            run("isolationWindows [444,446] mzTol=1 mz"),
            vec!["scan=20"]
        );
        assert_eq!(
            run("isolationWindows [444.8,445.8] mode=exclude"),
            vec!["scan=19", "scan=21", "scan=22", S23]
        );
        assert_eq!(
            run("isolationWindows [0,0] [445, 446] mzTol=1mz"),
            vec!["scan=19", "scan=20", "scan=21", S23]
        );
        let mut msd = tiny();
        for bad in [
            "isolationWindows mode=include",
            "isolationWindows (123)",
            "isolationWindows [123]",
            "isolationWindows [123;124]",
            "isolationWindows [123-124]",
        ] {
            assert_eq!(
                wrap(&mut msd, bad).unwrap_err(),
                FilterError::user(EXPECTED),
                "{bad}"
            );
        }
    }
}
