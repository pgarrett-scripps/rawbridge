// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_LockmassRefiner.cpp/.hpp and
// SpectrumListFactory.cpp (filterCreator_lockmassRefiner) at ed8dc8a (Apache-2.0). See NOTICE.

//! `lockmassRefiner`: Waters lockmass m/z correction.
//!
//! pwiz applies the correction only when the list below the filter (or below
//! a `peakPicking` filter directly below it) is a Waters raw reader list
//! (`dynamic_cast<detail::SpectrumList_Waters*>`): the vendor library then
//! returns corrected spectra. For every other list it prints a warning, adds
//! no processing method, and returns the inner spectra with binary data and
//! this wrapper's data processing (so mzML spectra gain a
//! `dataProcessingRef`).
//!
//! # Hook for the Waters reader (S4-waters)
//!
//! No Waters raw reader exists in this build yet, so every list takes the
//! non-Waters path, exactly as pwiz does for non-Waters input. The Waters
//! reader plugs in through two pieces defined here:
//!
//! 1. implement [`WatersLockmassSpectrumList`] for its spectrum list type
//!    (pwiz `SpectrumList_Waters::spectrum(index, detailLevel, mzPos, mzNeg,
//!    tolerance, msLevelsToCentroid)`);
//! 2. register a downcast with [`register_waters_lockmass_downcast`] once at
//!    start-up (pwiz's `dynamic_cast`), e.g.
//!    `|l| l.downcast_ref::<SpectrumListWaters>().map(|w| w as _)`.
//!
//! A reader may register the downcast before it implements the correction:
//! the trait's default method fails closed with a precise runtime error
//! instead of emitting uncorrected spectra.

use crate::args;
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::spectrum::peak_picking::SpectrumListPeakPicker;
use rawbridge_msdata::model::{
    DetailLevel, MS_centroid_spectrum, MS_m_z_calibration, MS_profile_spectrum, ProcessingMethod,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
};
use std::sync::{Arc, OnceLock};

/// Lockmass interface of a Waters raw spectrum list (pwiz
/// `detail::SpectrumList_Waters`'s lockmass `spectrum` overload). Implemented
/// by the Waters reader; see the module docs.
pub trait WatersLockmassSpectrumList: Send + Sync {
    /// Spectrum `index` with lockmass correction at `mz_positive_scans` /
    /// `mz_negative_scans` within `tolerance` (Da), vendor-centroided for the
    /// MS levels in `ms_levels_to_centroid` (empty set: no centroiding).
    /// pwiz: `spectrum(index, detailLevel, lockmassMzPosScans,
    /// lockmassMzNegScans, lockmassTolerance, msLevelsToCentroid)`.
    fn lockmass_spectrum(
        &self,
        index: usize,
        detail_level: DetailLevel,
        mz_positive_scans: f64,
        mz_negative_scans: f64,
        tolerance: f64,
        ms_levels_to_centroid: &IntegerSet,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let _ = (
            index,
            detail_level,
            mz_positive_scans,
            mz_negative_scans,
            tolerance,
            ms_levels_to_centroid,
        );
        Err(rawbridge_msdata::model::Error::runtime(
            "[SpectrumList_LockmassRefiner] Waters lockmass correction is not implemented by this Waters reader"
                .to_string(),
        ))
    }
}

/// pwiz's `dynamic_cast<detail::SpectrumList_Waters*>`: returns the lockmass
/// interface if `list` is a Waters raw reader list.
pub type WatersLockmassDowncast =
    for<'a> fn(&'a (dyn SpectrumList + 'static)) -> Option<&'a dyn WatersLockmassSpectrumList>;

static WATERS_DOWNCAST: OnceLock<WatersLockmassDowncast> = OnceLock::new();

/// Registers the Waters reader's downcast. Call once at start-up; returns
/// `false` if a downcast was already registered (the first one stays).
pub fn register_waters_lockmass_downcast(downcast: WatersLockmassDowncast) -> bool {
    WATERS_DOWNCAST.set(downcast).is_ok()
}

fn as_waters<'a>(
    list: &'a (dyn SpectrumList + 'static),
) -> Option<&'a dyn WatersLockmassSpectrumList> {
    WATERS_DOWNCAST.get().and_then(|downcast| downcast(list))
}

/// pwiz: `dynamic_cast<SpectrumList_PeakPicker*>(&*inner)`, then the Waters
/// cast on the peak picker's inner list (or on `inner` itself).
fn waters_below(
    inner: &SpectrumListPtr,
) -> (
    Option<&SpectrumListPeakPicker>,
    Option<&dyn WatersLockmassSpectrumList>,
) {
    let peak_picker = inner.downcast_ref::<SpectrumListPeakPicker>();
    let below = match peak_picker.and_then(|p| p.wrapper()) {
        Some(w) => &w.inner,
        None => inner,
    };
    (peak_picker, as_waters(below.as_ref()))
}

/// pwiz: "the vendor spectrum lists must put 'profile spectrum' if they
/// actually performed centroiding" (`remove_if` + single-element `erase`,
/// exact for the one profile term a spectrum carries).
fn drop_profile_term_if_centroided(s: &mut SpectrumPtr) {
    if s.has_cv_param(MS_centroid_spectrum)
        && let Some(pos) = s
            .cv_params
            .iter()
            .position(|p| p.cvid == MS_profile_spectrum)
    {
        Arc::make_mut(s).cv_params.remove(pos);
    }
}

/// pwiz: `SpectrumList_LockmassRefiner`.
pub struct SpectrumListLockmassRefiner {
    base: SpectrumListWrapper,
    mz_positive_scans: f64,
    mz_negative_scans: f64,
    tolerance: f64,
}

impl SpectrumListLockmassRefiner {
    /// pwiz constructor: records `MS:1001485 m/z calibration` +
    /// `Waters lockmass correction` for Waters lists; otherwise warns.
    pub fn new(
        inner: SpectrumListPtr,
        lockmass_mz_pos_scans: f64,
        lockmass_mz_neg_scans: f64,
        lockmass_tolerance: f64,
    ) -> Self {
        let mut base = SpectrumListWrapper::new(inner);
        let (_, waters) = waters_below(&base.inner);
        if waters.is_some() {
            // add processing methods to the copy of the inner SpectrumList's data processing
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
                "Warning: lockmass refinement for spectrum data was requested, but is unavailable for non-Waters input data. "
            );
        }
        SpectrumListLockmassRefiner {
            base,
            mz_positive_scans: lockmass_mz_pos_scans,
            mz_negative_scans: lockmass_mz_neg_scans,
            tolerance: lockmass_tolerance,
        }
    }

    /// pwiz `accept(inner)`.
    pub fn accept(_inner: &SpectrumListPtr) -> bool {
        true
    }

    /// pwiz overload used by `SpectrumList_PeakPicker` (vendor centroiding of
    /// the given MS levels after lockmass correction).
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &IntegerSet,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let mut s = match as_waters(self.base.inner.as_ref()) {
            Some(waters) => {
                let mut s = waters.lockmass_spectrum(
                    index,
                    detail_level,
                    self.mz_positive_scans,
                    self.mz_negative_scans,
                    self.tolerance,
                    ms_levels_to_centroid,
                )?;
                drop_profile_term_if_centroided(&mut s);
                s
            }
            None => self.base.inner.spectrum(index, true)?,
        };
        Arc::make_mut(&mut s).data_processing_ptr = Some(self.base.dp.clone());
        Ok(s)
    }
}

impl SpectrumList for SpectrumListLockmassRefiner {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.spectrum_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn spectrum_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let (peak_picker, waters) = waters_below(&self.base.inner);
        let mut s = match waters {
            Some(waters) => {
                let ms_levels = peak_picker
                    .map(|p| p.ms_levels().clone())
                    .unwrap_or_default();
                let mut s = waters.lockmass_spectrum(
                    index,
                    detail_level,
                    self.mz_positive_scans,
                    self.mz_negative_scans,
                    self.tolerance,
                    &ms_levels,
                )?;
                if peak_picker.is_some() {
                    drop_profile_term_if_centroided(&mut s);
                }
                s
            }
            None => self.base.inner.spectrum(index, true)?,
        };
        Arc::make_mut(&mut s).data_processing_ptr = Some(self.base.dp.clone());
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// pwiz `filterCreator_lockmassRefiner`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut arg = arg.to_string();
    let lockmass_mz: f64 = args::parse_key_value_pair(&mut arg, "mz=", 0.0)?;
    let mut lockmass_mz_neg_ions: f64 = args::parse_key_value_pair(&mut arg, "mzNegIons=", 0.0)?; // Optional
    let lockmass_tolerance: f64 = args::parse_key_value_pair(&mut arg, "tol=", 1.0)?;
    let rest = args::trim(&arg);
    if !rest.is_empty() {
        return Err(FilterError::runtime(format!(
            "[lockmassRefiner] unhandled text remaining in argument string: \"{rest}\""
        )));
    }

    if (lockmass_mz <= 0.0 && lockmass_mz_neg_ions <= 0.0) || lockmass_tolerance <= 0.0 {
        return Err(FilterError::user(
            "lockmassMz and lockmassTolerance must be positive real numbers",
        ));
    } else if lockmass_mz_neg_ions <= 0.0 {
        lockmass_mz_neg_ions = lockmass_mz;
    }

    Ok(Arc::new(SpectrumListLockmassRefiner::new(
        inner,
        lockmass_mz,
        lockmass_mz_neg_ions,
        lockmass_tolerance,
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "lockmassRefiner",
    usage: "mz=<real> mzNegIons=<real (mz)> tol=<real (1.0 Daltons)>",
    details: "For Waters data, adjusts m/z values according to the specified lockmass m/z and tolerance. Distinct m/z value for negative ions is optional and defaults to the given mz value. For other data, currently does nothing.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
