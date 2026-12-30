// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_chargeState) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_ChargeStateSet)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `chargeState <charge_states>`: keep spectra whose precursor charge state
//! (known or possible) is in an int_set; 0 selects spectra without one.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum_list_filter::{
    Predicate, SpectrumListFilter, Tribool, is_mass_spectrum, ms_level,
};
use rawbridge_msdata::model::{
    DetailLevel, MS_charge_state, MS_possible_charge_state, Spectrum, SpectrumIdentity,
    SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_ChargeStateSet`.
pub struct ChargeStateSetPredicate {
    charge_state_set: IntegerSet,
}

impl ChargeStateSetPredicate {
    /// pwiz constructor.
    pub fn new(charge_state_set: IntegerSet) -> Self {
        ChargeStateSetPredicate { charge_state_set }
    }
}

impl Predicate for ChargeStateSetPredicate {
    /// Vendor lists give the precursors, and Thermo their charge, only here. pwiz starts with
    /// `InstantMetadata`, takes a precursor that is not there yet for one without a charge, and
    /// loses the spectrum.
    fn suggested_detail_level(&self) -> DetailLevel {
        DetailLevel::FullMetadata
    }
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        match is_mass_spectrum(spectrum) {
            None => return Ok(None),
            Some(false) => return Ok(Some(true)), // doesn't affect non-MS spectra
            Some(true) => {}
        }
        let Some(level) = ms_level(spectrum)? else {
            return Ok(None);
        };
        // MS1s don't have charge state; can't do much without a precursor
        if level == 1 || spectrum.precursors.is_empty() {
            return Ok(Some(false));
        }
        for precursor in &spectrum.precursors {
            for si in &precursor.selected_ions {
                for p in &si.cv_params {
                    if p.cvid == MS_charge_state || p.cvid == MS_possible_charge_state {
                        let z = p.value_as::<i32>().map_err(FilterError::from)?;
                        if self.charge_state_set.contains(z) {
                            return Ok(Some(true));
                        }
                    }
                }
            }
        }
        // the charge state could not be determined; include 0 to keep these
        Ok(Some(self.charge_state_set.contains(0)))
    }
    fn describe(&self) -> String {
        "set of charge states".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        ChargeStateSetPredicate::new(IntegerSet::parsed(arg)?),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "chargeState",
    usage: "<charge_states>",
    details: "This filter keeps spectra that match the listed charge state(s), expressed as an int_set.  Both known/single and possible/multiple charge states are tested.  Use 0 to include spectra with no charge state at all.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapChargeState.
    use crate::factory::wrap;
    use crate::tests::tiny;

    #[test]
    fn wrap_charge_state() {
        let mut msd = tiny();
        wrap(&mut msd, "chargeState 2").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=20");
        wrap(&mut msd, "chargeState 1").unwrap();
        assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 0);

        let mut msd = tiny();
        wrap(&mut msd, "chargeState 0-2").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 2);
        assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=20");
    }
}
