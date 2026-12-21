// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_collisionEnergy) and SpectrumList_Filter.cpp
// (SpectrumList_FilterPredicate_CollisionEnergy) at ed8dc8a (Apache-2.0). See NOTICE.

//! `collisionEnergy low= high= [mode=] [acceptNonCID=] [acceptMissingCE=]`:
//! include or exclude CID MSn spectra by collision energy range.

use crate::args::{FilterMode, parse_key_value_pair};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::spectrum_list_filter::{
    Predicate, SpectrumListFilter, Tribool, is_mass_spectrum, ms_level,
};
use rawbridge_msdata::model::{
    MS_collision_energy, MS_collision_induced_dissociation, MS_dissociation_method, Spectrum,
    SpectrumIdentity, SpectrumListPtr, cv_is_a,
};

/// pwiz `SpectrumList_FilterPredicate_CollisionEnergy`.
pub struct CollisionEnergyPredicate {
    ce_low: f64,
    ce_high: f64,
    accept_non_cid: bool,
    accept_missing_ce: bool,
    mode: FilterMode,
}

impl CollisionEnergyPredicate {
    /// pwiz constructor.
    pub fn new(
        low: f64,
        high: f64,
        accept_non_cid: bool,
        accept_missing_ce: bool,
        mode: FilterMode,
    ) -> Self {
        CollisionEnergyPredicate {
            ce_low: low,
            ce_high: high,
            accept_non_cid,
            accept_missing_ce,
            mode,
        }
    }
}

impl Predicate for CollisionEnergyPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        match is_mass_spectrum(spectrum) {
            None => return Ok(None),
            Some(false) => return Ok(Some(true)),
            Some(true) => {}
        }
        match ms_level(spectrum)? {
            None => return Ok(None),
            Some(1) => return Ok(Some(true)),
            _ => {}
        }
        let Some(precursor) = spectrum.precursors.first() else {
            return Ok(None);
        };
        if precursor.selected_ions.first().is_none_or(|si| si.empty()) {
            return Ok(None);
        }
        let activation = &precursor.activation;
        let dissociation_methods = activation.cv_param_children(MS_dissociation_method);
        if dissociation_methods.is_empty() {
            return Ok(None);
        }
        let has_cid = dissociation_methods
            .iter()
            .any(|dm| cv_is_a(dm.cvid, MS_collision_induced_dissociation));
        if !has_cid {
            return Ok(Some(self.accept_non_cid));
        }
        // at this point if CE is missing, assume it won't be present at any DetailLevel
        let ce = activation.cv_param(MS_collision_energy);
        if ce.empty() {
            return Ok(Some(self.accept_missing_ce));
        }
        let value = ce.value_as::<f64>().map_err(FilterError::from)?;
        if value >= self.ce_low && value <= self.ce_high {
            return Ok(Some(self.mode == FilterMode::Include));
        }
        Ok(Some(self.mode == FilterMode::Exclude))
    }
    fn describe(&self) -> String {
        "collision energy".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let low = parse_key_value_pair(&mut arg, "low=", -1.0)?;
    let high = parse_key_value_pair(&mut arg, "high=", -1.0)?;
    if low < 0.0 || high < 0.0 {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_collisionEnergy] low and high CE both must be specified and greater than or equal to 0",
        ));
    }
    let accept_non_cid = parse_key_value_pair(&mut arg, "acceptNonCID=", true)?;
    let accept_missing_ce = parse_key_value_pair(&mut arg, "acceptMissingCE=", false)?;
    let mode = parse_key_value_pair(&mut arg, "mode=", FilterMode::Include)?;
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        CollisionEnergyPredicate::new(
            low.min(high),
            low.max(high),
            accept_non_cid,
            accept_missing_ce,
            mode,
        ),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "collisionEnergy",
    usage: "low=<real> high=<real> [mode=<include|exclude (include)>] [acceptNonCID=<true|false (true)] [acceptMissingCE=<true|false (false)]",
    details: "Includes/excludes MSn spectra with CID collision energy within the specified range [<low>, <high>].\n   Non-MS and MS1 spectra are always included. Non-CID MS2s and MS2s with missing CE are optionally included/excluded.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapCollisionEnergy.
    use crate::factory::wrap;
    use crate::tests::tiny;

    fn after_ms2(f: &str) -> usize {
        let mut msd = tiny();
        wrap(&mut msd, "msLevel 2-").unwrap();
        assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 2);
        wrap(&mut msd, f).unwrap();
        msd.run.spectrum_list_ptr.as_ref().unwrap().size()
    }

    #[test]
    fn wrap_collision_energy() {
        assert_eq!(after_ms2("collisionEnergy low=0 high=100"), 2);
        assert_eq!(after_ms2("collisionEnergy low=34 high=35"), 1);
        assert_eq!(after_ms2("collisionEnergy low=0 high=25"), 0);
        assert_eq!(after_ms2("collisionEnergy low=100 high=0"), 2);
        let mut msd = tiny();
        assert!(
            wrap(&mut msd, "collisionEnergy UNEXPECTED_INPUT")
                .unwrap_err()
                .is_user_error()
        );
        // a bad number is a parseKeyValuePair runtime error
        let e = wrap(&mut msd, "collisionEnergy low=x high=1").unwrap_err();
        assert!(!e.is_user_error());
        assert!(
            e.what()
                .starts_with("[parseKeyValuePair] error parsing \"x")
        );
    }
}
