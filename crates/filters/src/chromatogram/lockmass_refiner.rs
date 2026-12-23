// Ported from ProteoWizard pwiz/analysis/chromatogram_processing/ChromatogramList_LockmassRefiner.cpp/.hpp
// and ChromatogramListFactory.cpp (filterCreator_lockmassRefiner) at ed8dc8a (Apache-2.0). See NOTICE.

//! Chromatogram `lockmassRefiner`: records a Waters lockmass correction, changes no data.
//!
//! pwiz passes the lockmass m/z and tolerance to `ChromatogramList_Waters::chromatogram`, which
//! never reads them: it makes no MassLynx lockmass call, and the chromatograms equal the
//! unfiltered ones (checked against pwiz 3.0.26121, docs/differences/filters-lockmass.md). So
//! this filter needs no lockmass correction from the reader and nothing here fails closed. Its
//! whole effect is the data processing: every chromatogram refers to the wrapper's, which for a
//! Waters raw list also records `m/z calibration` / `Waters lockmass correction`. For any other
//! list it prints a warning instead.

use crate::args;
use crate::error::{FilterError, Result};
use crate::factory::{ChromatogramFilterEntry, FilterContext, FilterInfo};
use rawbridge_msdata::model::{
    ChromatogramIdentity, ChromatogramList, ChromatogramListPtr, ChromatogramListWrapper,
    ChromatogramPtr, DetailLevel, MS_m_z_calibration, ProcessingMethod, UserParam,
};
use std::sync::{Arc, OnceLock};

/// pwiz's `dynamic_cast<detail::ChromatogramList_Waters*>`: whether `list` is a Waters raw
/// reader list.
pub type WatersChromatogramListTest = fn(&(dyn ChromatogramList + 'static)) -> bool;

static IS_WATERS: OnceLock<WatersChromatogramListTest> = OnceLock::new();

/// Registers the Waters reader's test for its chromatogram list. Call once at start-up; returns
/// `false` if one was already registered (the first one stays).
pub fn register_waters_chromatogram_list(is_waters: WatersChromatogramListTest) -> bool {
    IS_WATERS.set(is_waters).is_ok()
}

/// pwiz: `ChromatogramList_LockmassRefiner`. The lockmass m/z values and tolerance are not kept,
/// because `ChromatogramList_Waters` ignores them (module docs).
pub struct ChromatogramListLockmassRefiner {
    base: ChromatogramListWrapper,
}

impl ChromatogramListLockmassRefiner {
    /// pwiz constructor: records `MS:1001485 m/z calibration` + `Waters lockmass correction` for
    /// Waters lists; otherwise warns.
    pub fn new(inner: ChromatogramListPtr) -> Self {
        let mut base = ChromatogramListWrapper::new(inner);
        if IS_WATERS.get().is_some_and(|f| f(base.inner.as_ref())) {
            // add processing methods to the copy of the inner ChromatogramList's data processing
            let dp = base.dp_mut();
            let mut method = ProcessingMethod {
                order: dp.processing_methods.len() as i32,
                ..Default::default()
            };
            method.set_cv(MS_m_z_calibration);
            if let Some(first) = dp.processing_methods.first() {
                method.software_ptr = first.software_ptr.clone();
            }
            method
                .user_params
                .push(UserParam::named("Waters lockmass correction"));
            dp.processing_methods.push(method);
        } else {
            // pwiz's WIN32 text (the oracle is the Windows build)
            eprintln!(
                "Warning: lockmass refinement for chromatogram data was requested, but is unavailable for non-Waters input data. "
            );
        }
        ChromatogramListLockmassRefiner { base }
    }
}

impl ChromatogramList for ChromatogramListLockmassRefiner {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn chromatogram_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&ChromatogramIdentity> {
        self.base.inner.chromatogram_identity(index)
    }

    fn chromatogram(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        self.chromatogram_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        let mut c = self
            .base
            .inner
            .chromatogram_with_detail(index, detail_level)?;
        Arc::make_mut(&mut c).data_processing_ptr = Some(self.base.dp.clone());
        Ok(c)
    }

    fn wrapper(&self) -> Option<&ChromatogramListWrapper> {
        Some(&self.base)
    }
}

/// pwiz `filterCreator_lockmassRefiner`. Unlike the spectrum filter, `mzNegIons` defaults to `mz`
/// before validation, so `mzNegIons` alone is an error. On invalid values pwiz returns a null
/// list, which `ChromatogramListFactory::wrap` reports as below.
fn create(
    _ctx: &FilterContext,
    inner: ChromatogramListPtr,
    carg: &str,
) -> Result<ChromatogramListPtr> {
    let mut arg = carg.to_string();
    let mz: f64 = args::parse_key_value_pair_chromatogram(&mut arg, "mz=", 0.0)?;
    let mz_neg_ions: f64 = args::parse_key_value_pair_chromatogram(&mut arg, "mzNegIons=", mz)?;
    let tolerance: f64 = args::parse_key_value_pair_chromatogram(&mut arg, "tol=", 1.0)?;
    let rest = args::trim(&arg);
    if !rest.is_empty() {
        return Err(FilterError::runtime(format!(
            "[lockmassRefiner] unhandled text remaining in argument string: \"{rest}\""
        )));
    }
    if mz <= 0.0 || tolerance <= 0.0 || mz_neg_ions <= 0.0 {
        // "postive" is pwiz's spelling
        eprintln!("lockmassMz and lockmassTolerance must be postive real numbers");
        eprintln!("command: {}\narg: {carg}", INFO.name);
        return Err(FilterError::runtime(
            "[ChromatogramListFactory::wrap()] Error creating filter.",
        ));
    }
    Ok(Arc::new(ChromatogramListLockmassRefiner::new(inner)))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "lockmassRefiner",
    usage: "mz=<real> mzNegIons=<real (mz)> tol=<real (1.0 Daltons)>",
    details: "For Waters data, adjusts m/z values according to the specified lockmass m/z and tolerance. Distinct m/z value for negative ions is optional and defaults to the given mz value. For other data, currently does nothing.",
};

/// Registry entry.
pub const ENTRY: Option<ChromatogramFilterEntry> =
    Some(ChromatogramFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
