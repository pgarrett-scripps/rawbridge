// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PrecursorRecalculator.cpp,
// PrecursorRecalculatorDefault.cpp, PrecursorRecalculator.hpp and SpectrumListFactory.cpp
// (filterCreator_precursorRecalculation) at ed8dc8a (Apache-2.0). See NOTICE.

//! `precursorRecalculation`: msPrefix precursor recalculation for FT-ICR and
//! orbitrap data.
//!
//! For every spectrum with a selected ion m/z, the nearest earlier MS1
//! spectrum of the target analyzer type is searched for peak families in
//! [m/z - 3, m/z + 1.6] with the FT peak family detector
//! (`ft_detector`, `chemistry`), and the first precursor's selected ions are
//! replaced by the families, closest to the original m/z first. Instruments
//! without an FT-ICR or orbitrap analyzer fail with pwiz's runtime error
//! "Mass analyzer not supported".

pub(crate) mod cache;
mod chemistry;
mod ft_detector;
pub(crate) mod math;
#[cfg(test)]
pub(crate) mod tests;

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::append_processing_method;
use cache::{MsDataCache, target_mass_analyzer_type};
use ft_detector::{CalibrationParameters, DetectError, PeakFamily, PeakFamilyDetectorFt};
use math::lower_bound;
use rawbridge_msdata::model::lexical::lexical_cast_string;
use rawbridge_msdata::model::{
    CVID, MS_FT_ICR, MS_charge_state, MS_orbitrap, MS_peak_intensity, MS_selected_ion_m_z,
    MZIntensityPair, SelectedIon, Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr,
    SpectrumListWrapper, SpectrumPtr, UserParam, cv_term_info,
};
use std::sync::Arc;

/// pwiz `PrecursorRecalculator::PrecursorInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PrecursorInfo {
    pub mz: f64,
    pub intensity: f64,
    pub charge: i32,
    pub score: f64,
}

/// pwiz `PrecursorRecalculatorDefault` (sort by proximity; pwiz throws for the
/// unimplemented score sort, which no caller selects).
pub(crate) struct PrecursorRecalculatorDefault {
    pub peak_family_detector: PeakFamilyDetectorFt,
    pub mz_left_width: f64,
    pub mz_right_width: f64,
}

impl PrecursorRecalculatorDefault {
    /// pwiz `PrecursorRecalculatorDefault::recalculate`.
    pub(crate) fn recalculate(
        &self,
        data: &[MZIntensityPair],
        initial_estimate: &PrecursorInfo,
    ) -> std::result::Result<Vec<PrecursorInfo>, DetectError> {
        let mz_low = initial_estimate.mz - self.mz_left_width;
        let mz_high = initial_estimate.mz + self.mz_right_width;
        let low = lower_bound(data, |p| p.mz < mz_low);
        let high = lower_bound(data, |p| p.mz < mz_high);
        if low > high {
            // pwiz passes begin > end: createFrequencyData builds no data
            return Err(DetectError::Runtime(
                "[PeakFamilyDetectorFT::NoDataException]".into(),
            ));
        }
        let peak_families = self.peak_family_detector.detect(&data[low..high])?;
        let mut result: Vec<PrecursorInfo> = peak_families
            .iter()
            .map(peak_family_to_precursor_info)
            .collect();

        // sort(result, IsCloserTo(initialEstimate.mz)) with MSVC's tie order
        let mz = initial_estimate.mz;
        msvc_sort(&mut result, &mut |a, b| {
            (a.mz - mz).abs() < (b.mz - mz).abs()
        });
        Ok(result)
    }
}

/// pwiz anonymous `peakFamilyToPrecursorInfo`.
fn peak_family_to_precursor_info(peak_family: &PeakFamily) -> PrecursorInfo {
    PrecursorInfo {
        mz: peak_family.mz_monoisotopic,
        charge: peak_family.charge,
        score: peak_family.score,
        intensity: peak_family.peaks.first().map_or(0.0, |p| p.intensity),
    }
}

/// pwiz anonymous `createPrecursorRecalculator_msprefix`.
fn create_precursor_recalculator_msprefix(
    target_mass_analyzer_type: CVID,
) -> Result<PrecursorRecalculatorDefault> {
    let cp = if target_mass_analyzer_type == MS_FT_ICR {
        CalibrationParameters::thermo_ft()
    } else if target_mass_analyzer_type == MS_orbitrap {
        CalibrationParameters::thermo_orbitrap()
    } else {
        return Err(FilterError::runtime(
            "[SpectrumList_PrecursorRecalculator] This isn't happening",
        ));
    };
    let peak_family_detector = PeakFamilyDetectorFt::new(cp).map_err(detect_error_to_filter)?;
    Ok(PrecursorRecalculatorDefault {
        peak_family_detector,
        mz_left_width: 3.0,
        mz_right_width: 1.6,
    })
}

fn detect_error_to_filter(e: DetectError) -> FilterError {
    match e {
        DetectError::Runtime(m) => FilterError::runtime(m),
        DetectError::Unsupported(m) => FilterError::runtime(format!(
            "[SpectrumList_PrecursorRecalculator] unsupported input: {m}"
        )),
    }
}

/// pwiz `SpectrumList_PrecursorRecalculator`.
pub struct SpectrumListPrecursorRecalculator {
    base: SpectrumListWrapper,
    precursor_recalculator: PrecursorRecalculatorDefault,
    cache: MsDataCache,
    target_mass_analyzer_type: CVID,
}

impl SpectrumListPrecursorRecalculator {
    /// pwiz `SpectrumList_PrecursorRecalculator(msd)`: wraps `inner`
    /// (pwiz `msd.run.spectrumListPtr`) using `msd`'s instrument configurations.
    pub fn new(msd: &rawbridge_msdata::model::MSData, inner: SpectrumListPtr) -> Result<Self> {
        let cache = MsDataCache::new(inner.clone(), 1);
        let target = target_mass_analyzer_type(msd, &[MS_FT_ICR, MS_orbitrap]);
        if target != MS_FT_ICR && target != MS_orbitrap {
            return Err(FilterError::runtime(format!(
                "[SpectrumList_PrecursorRecalculator] Mass analyzer not supported: {}",
                cv_term_info(target).name
            )));
        }
        let precursor_recalculator = create_precursor_recalculator_msprefix(target)?;
        let mut base = SpectrumListWrapper::new(inner);
        append_processing_method(base.dp_mut(), |m| {
            m.user_params.push(UserParam::new(
                "precursor recalculation",
                "msPrefix defaults",
                "",
                rawbridge_msdata::model::CVID_Unknown,
            ));
        });
        Ok(SpectrumListPrecursorRecalculator {
            base,
            precursor_recalculator,
            cache,
            target_mass_analyzer_type: target,
        })
    }
}

/// pwiz anonymous `getInitialEstimate`.
fn get_initial_estimate(spectrum: &Spectrum) -> rawbridge_msdata::model::Result<PrecursorInfo> {
    let mut result = PrecursorInfo::default();
    let Some(precursor) = spectrum.precursors.first() else {
        return Ok(result);
    };
    let Some(selected_ion) = precursor.selected_ions.first() else {
        return Ok(result);
    };
    result.mz = selected_ion
        .params
        .cv_param(MS_selected_ion_m_z)
        .value_as::<f64>()?;
    result.charge = selected_ion
        .params
        .cv_param(MS_charge_state)
        .value_as::<i32>()?;
    Ok(result)
}

/// pwiz anonymous `encodePrecursorInfo`.
fn encode_precursor_info(spectrum: &mut Spectrum, precursor_infos: &[PrecursorInfo]) {
    if spectrum.precursors.is_empty() || precursor_infos.is_empty() {
        return;
    }
    let precursor = &mut spectrum.precursors[0];
    precursor.selected_ions.clear();
    for info in precursor_infos {
        let mut selected_ion = SelectedIon::default();
        selected_ion.params.set_value(MS_selected_ion_m_z, info.mz);
        selected_ion
            .params
            .set_value(MS_peak_intensity, info.intensity);
        selected_ion.params.set_value(MS_charge_state, info.charge);
        selected_ion.params.user_params.push(UserParam::new(
            "msprefix score",
            lexical_cast_string(&info.score),
            "xsd:float",
            rawbridge_msdata::model::CVID_Unknown,
        ));
        precursor.selected_ions.push(selected_ion);
    }
}

impl SpectrumList for SpectrumListPrecursorRecalculator {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<SpectrumIdentity> {
        self.base.inner.make_spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let original_spectrum = self.base.inner.spectrum(index, get_binary_data)?;

        // find parent MS1 of the target analyzer type
        let mut parent_index = index;
        loop {
            if parent_index == 0 {
                return Ok(original_spectrum);
            }
            parent_index -= 1;
            let info = self.cache.spectrum_info(parent_index, false)?;
            if info.info.ms_level == 1
                && info.info.mass_analyzer_type == self.target_mass_analyzer_type
            {
                break;
            }
        }

        let parent = self.cache.spectrum_info(parent_index, true)?;
        if parent.data.is_empty() {
            return Ok(original_spectrum);
        }

        let initial_estimate = get_initial_estimate(&original_spectrum)?;
        if initial_estimate.mz == 0.0 {
            return Ok(original_spectrum);
        }

        let result = match self
            .precursor_recalculator
            .recalculate(&parent.data, &initial_estimate)
        {
            Ok(r) => r,
            Err(DetectError::Runtime(what)) => {
                eprintln!(
                    "{what}\n[SpectrumList_PrecursorRecalculator] Caught exception in spectrum index {} ({},)",
                    original_spectrum.identity.index, original_spectrum.identity.id
                );
                return Ok(original_spectrum);
            }
            Err(DetectError::Unsupported(what)) => {
                return Err(rawbridge_msdata::model::Error::runtime(format!(
                    "[SpectrumList_PrecursorRecalculator] unsupported input in spectrum index {} ({}): {what}",
                    original_spectrum.identity.index, original_spectrum.identity.id
                )));
            }
        };

        let mut new_spectrum = original_spectrum;
        encode_precursor_info(Arc::make_mut(&mut new_spectrum), &result);
        Ok(new_spectrum)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, _arg: &str) -> Result<SpectrumListPtr> {
    Ok(Arc::new(SpectrumListPrecursorRecalculator::new(
        ctx.msd, inner,
    )?))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "precursorRecalculation",
    usage: "",
    details: "This filter recalculates the precursor m/z and charge for MS2 spectra. It looks at the prior MS1 scan to better infer the parent mass.  However, it only works on orbitrap and FT data,although it does not use any 3rd party (vendor DLL) code.  Since the time the code was written, Thermo has since fixed up its own estimation in response, so it's less critical than it used to be (though can still be useful).",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });
