// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (StripIonTrapSurveyScans, filterCreator_stripIT) at ed8dc8a (Apache-2.0). See NOTICE.

//! `stripIT`: drop MS1 spectra acquired with an ion trap analyzer.

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{
    CVID_Unknown, MS_ion_trap, MS_mass_analyzer_type, MS_ms_level, Spectrum, SpectrumIdentity,
    SpectrumListPtr, cv_is_a,
};

/// pwiz `StripIonTrapSurveyScans`.
pub struct StripIonTrapSurveyScans;

impl Predicate for StripIonTrapSurveyScans {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None) // need full Spectrum
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let Some(ic) = spectrum
            .scan_list
            .scans
            .first()
            .and_then(|s| s.instrument_configuration_ptr.as_ref())
        else {
            return Ok(None);
        };
        if !spectrum.has_cv_param(MS_ms_level) {
            return Ok(None);
        }
        let mass_analyzer_type = ic
            .component_list
            .analyzer(0)?
            .cv_param_child(MS_mass_analyzer_type)
            .cvid;
        if mass_analyzer_type == CVID_Unknown {
            return Ok(None);
        }
        Ok(Some(
            !(spectrum.cv_param(MS_ms_level).value == "1"
                && cv_is_a(mass_analyzer_type, MS_ion_trap)),
        ))
    }
    fn describe(&self) -> String {
        "stripping ion trap MS1s".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, _arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create_with_progress(ctx.progress(), inner, StripIonTrapSurveyScans)
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "stripIT",
    usage: "",
    details: "This filter rejects ion trap data spectra with MS level 1.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrum_list_filter::test_support::*;
    use rawbridge_msdata::model::*;
    use std::sync::Arc;

    #[test]
    fn strips_ion_trap_ms1() {
        // make the MS1s (orbitrap in the fixture) ion trap for half of them
        let base = create_spectrum_list("");
        let mut sl = SpectrumListSimple::default();
        for i in 0..base.size() {
            let mut s = (*base.spectrum(i, true).unwrap()).clone();
            if i == 3 || i == 9 {
                let mut ic = InstrumentConfiguration::default();
                ic.component_list
                    .push(Component::from_cvid(MS_radial_ejection_linear_ion_trap, 0).unwrap());
                s.scan_list.scans[0].instrument_configuration_ptr = Some(Arc::new(ic));
            }
            sl.spectra.push(Arc::new(s));
        }
        let f = SpectrumListFilter::create(Arc::new(sl), StripIonTrapSurveyScans).unwrap();
        // scan=103 and scan=109 removed; scan=110 (no instrument configuration) is indeterminate and dropped
        assert_eq!(
            ids(&*f),
            vec![
                "scan=100", "scan=101", "scan=102", "scan=104", "scan=105", "scan=106", "scan=107",
                "scan=108"
            ]
        );
    }
}
