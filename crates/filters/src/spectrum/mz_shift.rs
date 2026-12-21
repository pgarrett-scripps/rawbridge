// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_mzShift)
// and pwiz/analysis/spectrum_processing/MzShiftFilter.hpp/.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `mzShift <shift> [msLevels=<int_set>]`: shift the m/z array and every
//! cvParam with m/z units. pwiz: `MzShiftFilter` run through
//! `SpectrumList_PeakFilter`.
//!
//! As in pwiz's code (not its help text): the spectrum's own cvParams, its
//! scans' cvParams (not their scan windows) and the m/z array are shifted when
//! the spectrum's MS level is in the set; each precursor's cvParams, activation,
//! isolation window (including the offsets, which carry m/z units) and
//! selected ions are shifted when MS level - 1 is in the set. Products are
//! never shifted.

use crate::args::{parse_key_value_pair, trim};
use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::mz_tolerance::MzTolerance;
use crate::peak_filter::{SpectrumDataFilter, SpectrumListPeakFilter};
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{
    CVID_Unknown, MS_data_filtering, MS_m_z, MS_m_z_array, MS_ms_level, MS_wavelength_array,
    ParamContainer, ProcessingMethod, Spectrum, SpectrumListPtr, UserParam,
};
use std::sync::Arc;

/// pwiz `MzShiftFilter`.
#[derive(Clone, Debug)]
pub struct MzShiftFilter {
    mz_shift: MzTolerance,
    ms_level_set: IntegerSet,
}

impl MzShiftFilter {
    /// pwiz constructor.
    pub fn new(mz_shift: MzTolerance, ms_level_set: IntegerSet) -> Self {
        MzShiftFilter {
            mz_shift,
            ms_level_set,
        }
    }

    /// The lambda `doMzShift`: every cvParam with m/z units gets
    /// `lexical_cast<string>(valueAs<double>() + mzShift)`.
    fn do_mz_shift(&self, p: &mut ParamContainer) -> rawbridge_msdata::model::Result<()> {
        for cv_param in &mut p.cv_params {
            if cv_param.units == MS_m_z {
                let value: f64 = cv_param.value_as()?;
                cv_param.value = self.mz_shift.add_to(value).lexical_string();
            }
        }
        Ok(())
    }
}

impl SpectrumDataFilter for MzShiftFilter {
    fn apply(&self, s: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        let ms_level: i32 = s.cv_param_value_or_default(MS_ms_level, 0)?;
        let shift_current = self.ms_level_set.contains(ms_level);
        let shift_precursors = self.ms_level_set.contains(ms_level - 1);
        if !shift_current && !shift_precursors {
            return Ok(());
        }

        // shift current ms level if specified in msLevelSet
        if shift_current {
            // pwiz dereferences getMZArray() unchecked; fail closed instead
            let index = s
                .binary_data_array_ptrs
                .iter()
                .position(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array))
                .ok_or_else(|| {
                    rawbridge_msdata::model::Error::runtime(
                        "[MzShiftFilter] spectrum has no m/z array",
                    )
                })?;
            let mz_array = Arc::make_mut(&mut s.binary_data_array_ptrs[index]);
            for mz in &mut mz_array.data {
                *mz = self.mz_shift.add_to(*mz);
            }
            self.do_mz_shift(&mut s.params)?;
            for scan in &mut s.scan_list.scans {
                self.do_mz_shift(&mut scan.params)?;
            }
        }

        // shift precursor ms level if specified in msLevelSet
        if shift_precursors {
            for precursor in &mut s.precursors {
                self.do_mz_shift(&mut precursor.params)?;
                self.do_mz_shift(&mut precursor.activation.params)?;
                self.do_mz_shift(&mut precursor.isolation_window.params)?;
                for si in &mut precursor.selected_ions {
                    self.do_mz_shift(&mut si.params)?;
                }
            }
        }
        Ok(())
    }

    fn describe(&self, method: &mut ProcessingMethod) {
        method.set_cv(MS_data_filtering);
        method.user_params.push(UserParam::new(
            "m/z shift",
            self.mz_shift.to_string(),
            "",
            CVID_Unknown,
        ));
        method.user_params.push(UserParam::new(
            "ms levels",
            self.ms_level_set.to_string(),
            "",
            CVID_Unknown,
        ));
    }
}

/// pwiz `filterCreator_mzShift`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let ms_levels = parse_key_value_pair(&mut arg, "msLevels=", String::new())?;
    let arg = trim(&arg);

    let mz_shift = MzTolerance::parse(arg)?;
    let ms_level_set = if !ms_levels.is_empty() {
        IntegerSet::parsed(&ms_levels)?
    } else {
        IntegerSet::positive()
    };

    let filter = MzShiftFilter::new(mz_shift, ms_level_set);
    Ok(Arc::new(SpectrumListPeakFilter::new(
        inner,
        Box::new(filter),
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "mzShift",
    usage: "<m/z shift as number and units (e.g. 10ppm or 1Da)> [msLevels=int_set (1-)]",
    details: "Shifts all m/z values by the specified amount if a spectrum's ms level is in the msLevels set.\nBoth metadata (e.g. scan window, base peak m/z) and binary data (m/z array) are shifted.\nPrecursor metadata is only shifted if the spectrum's precursor ms level (ms level - 1) is in the msLevels set.\nThis allows applying different shifts for different ms levels.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz SpectrumList_PeakFilterTest.cpp (testMzShiftFilter) at ed8dc8a;
    // the factory cases are ours.
    use super::*;
    use crate::error::FilterError;
    use crate::factory::wrap;
    use crate::mz_tolerance::MzUnits;
    use crate::tests::tiny;
    use rawbridge_msdata::model::*;

    #[test]
    fn mz_shift_filter() {
        let msd = tiny();
        let inner = msd.run.spectrum_list_ptr.clone().unwrap();
        let mz_shift = MzTolerance::new(10.0, MzUnits::Ppm);
        let filter = MzShiftFilter::new(mz_shift, IntegerSet::range(1, 2).unwrap());
        let filtered_list = SpectrumListPeakFilter::new(inner.clone(), Box::new(filter));

        fn test_mz_shift(p1: &ParamContainer, p2: &ParamContainer, shift: &MzTolerance) {
            for cv_param in &p1.cv_params {
                if cv_param.units == MS_m_z {
                    let mz1 = shift.add_to(cv_param.value_as::<f64>().unwrap());
                    let mz2: f64 = p2.cv_param(cv_param.cvid).value_as().unwrap();
                    assert_eq!(mz1, mz2);
                }
            }
        }

        for i in 0..filtered_list.size() {
            let original = inner.spectrum(i, false).unwrap();
            let filtered = filtered_list.spectrum(i, false).unwrap();
            test_mz_shift(&original.params, &filtered.params, &mz_shift);
            assert_eq!(
                original.scan_list.scans.len(),
                filtered.scan_list.scans.len()
            );
            for (a, b) in original
                .scan_list
                .scans
                .iter()
                .zip(&filtered.scan_list.scans)
            {
                test_mz_shift(&a.params, &b.params, &mz_shift);
            }
            assert_eq!(original.precursors.len(), filtered.precursors.len());
            for (a, b) in original.precursors.iter().zip(&filtered.precursors) {
                test_mz_shift(&a.params, &b.params, &mz_shift);
                test_mz_shift(&a.activation.params, &b.activation.params, &mz_shift);
                test_mz_shift(
                    &a.isolation_window.params,
                    &b.isolation_window.params,
                    &mz_shift,
                );
                assert_eq!(a.selected_ions.len(), b.selected_ions.len());
                for (x, y) in a.selected_ions.iter().zip(&b.selected_ions) {
                    test_mz_shift(&x.params, &y.params, &mz_shift);
                }
            }
            // pwiz fetches with getBinaryData=false, which the peak filter upgrades to full data
            let original = inner.spectrum(i, true).unwrap();
            let original_data = &original.get_mz_array().unwrap().data;
            let filtered_data = &filtered.get_mz_array().unwrap().data;
            assert_eq!(original_data.len(), filtered_data.len());
            for (a, b) in original_data.iter().zip(filtered_data) {
                assert_eq!(mz_shift.add_to(*a), *b);
            }
        }
    }

    #[test]
    fn ms_levels_select_current_and_precursor_shift() {
        // msLevels=1: MS1 spectra shift data; MS2 spectra shift only precursors
        let mut msd = tiny();
        let inner = msd.run.spectrum_list_ptr.clone().unwrap();
        wrap(&mut msd, "mzShift 1Da msLevels=1").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();

        let (o19, f19) = (
            inner.spectrum(0, true).unwrap(),
            sl.spectrum(0, true).unwrap(),
        );
        let shifted: Vec<f64> = o19
            .get_mz_array()
            .unwrap()
            .data
            .iter()
            .map(|v| v + 1.0)
            .collect();
        assert_eq!(f19.get_mz_array().unwrap().data, shifted);

        let (o20, f20) = (
            inner.spectrum(1, true).unwrap(),
            sl.spectrum(1, true).unwrap(),
        );
        assert_eq!(
            o20.get_mz_array().unwrap().data,
            f20.get_mz_array().unwrap().data
        );
        assert_eq!(o20.params, f20.params);
        let si = |s: &Spectrum| -> f64 {
            s.precursors[0].selected_ions[0]
                .cv_param(MS_selected_ion_m_z)
                .value_as()
                .unwrap()
        };
        assert_eq!(si(&f20), si(&o20) + 1.0);
        // scan windows are not shifted (pwiz shifts scan cvParams only)
        let windows = |s: &Spectrum| -> Vec<Vec<CVParam>> {
            s.scan_list.scans[0]
                .scan_windows
                .iter()
                .map(|w| w.cv_params.clone())
                .collect()
        };
        assert_eq!(windows(&o20), windows(&f20));
    }

    #[test]
    fn processing_method() {
        let mut msd = tiny();
        wrap(&mut msd, "mzShift -5.5 ppm msLevels=2-3").unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        let m = dp.processing_methods.last().unwrap();
        assert!(m.has_cv_param(MS_data_filtering));
        assert_eq!(m.user_params.len(), 2);
        assert_eq!(m.user_params[0].name, "m/z shift");
        assert_eq!(m.user_params[0].value, "-5.5ppm");
        assert_eq!(m.user_params[1].name, "ms levels");
        assert_eq!(m.user_params[1].value, "[2,3]");

        let mut msd = tiny();
        wrap(&mut msd, "mzShift 0.01mz").unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        let m = dp.processing_methods.last().unwrap();
        assert_eq!(m.user_params[0].value, "0.01mz");
        assert_eq!(m.user_params[1].value, "1-");
    }

    #[test]
    fn bad_arguments_are_runtime_errors() {
        for arg in [
            "mzShift",
            "mzShift 10",
            "mzShift 10 furlongs",
            "mzShift 10ppm msLevels=x",
        ] {
            let mut msd = tiny();
            let e = wrap(&mut msd, arg).unwrap_err();
            assert!(matches!(e, FilterError::Runtime(_)), "{arg}: {e:?}");
        }
    }
}
