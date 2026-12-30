// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PrecursorRefine.cpp
// and SpectrumListFactory.cpp (filterCreator_precursorRefine) at ed8dc8a (Apache-2.0). See NOTICE.

//! `precursorRefine`: refines each MS2 selected ion m/z to the intensity
//! weighted centroid of the most intense profile point within 30 ppm
//! (orbitrap) or 90 ppm (FT-ICR, TOF) in the preceding MS1 spectrum and the
//! next two MS1 spectra. Instruments without an FT-ICR, orbitrap or
//! time-of-flight analyzer fail with pwiz's runtime error "Mass analyzer not
//! supported".
//!
//! Of an Agilent file pwiz writes the vendor's centroids of MS1 and MS2 spectra
//! instead of their profiles, whatever the other options; the refinement itself
//! uses the profiles. Here they are the centroids stored in the file.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::peak_filter::append_processing_method;
use crate::spectrum::peak_picking::stored::{self, StoredCentroidCoverage, StoredCentroids};
use crate::spectrum::precursor_recalculation::cache::{
    CachedInfo, MsDataCache, target_mass_analyzer_type,
};
use crate::spectrum::precursor_recalculation::math::lower_bound;
use rawbridge_msdata::model::{
    CVID, CVID_Unknown, DetailLevel, MS_FT_ICR, MS_MSn_spectrum, MS_centroid_spectrum, MS_ms_level,
    MS_orbitrap, MS_profile_spectrum, MS_selected_ion_m_z, MS_spectrum_type, MS_time_of_flight,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
    cv_term_info,
};
use rawbridge_msdata::warning::warn;
use std::sync::Arc;

const TARGETS: [CVID; 3] = [MS_FT_ICR, MS_orbitrap, MS_time_of_flight];

/// `list` as an Agilent vendor list (pwiz: a cast to `SpectrumList_Agilent`).
fn agilent<'a>(list: &'a (dyn SpectrumList + 'static)) -> Option<&'a dyn StoredCentroids> {
    let list = stored::detect(list)?(list)?;
    (list.processing_method_name() == "Agilent/MassHunter peak picking").then_some(list)
}

/// pwiz `SpectrumList_PrecursorRefine`.
pub struct SpectrumListPrecursorRefine {
    base: SpectrumListWrapper,
    cache: MsDataCache,
    target_mass_analyzer_type: CVID,
    /// The MS levels whose stored centroids are written of an Agilent file.
    centroided: IntegerSet,
}

impl SpectrumListPrecursorRefine {
    /// pwiz `SpectrumList_PrecursorRefine(msd)`: wraps `inner` (pwiz
    /// `msd.run.spectrumListPtr`) using `msd`'s instrument configurations.
    pub fn new(msd: &rawbridge_msdata::model::MSData, inner: SpectrumListPtr) -> Result<Self> {
        let cache = MsDataCache::new(inner.clone(), 20);
        let target = target_mass_analyzer_type(msd, &TARGETS);
        if !TARGETS.contains(&target) {
            return Err(FilterError::runtime(format!(
                "[SpectrumList_PrecursorRefine] Mass analyzer not supported: {}",
                cv_term_info(target).name
            )));
        }
        let centroided = IntegerSet::range(1, 2)?;
        if let Some(agilent) = agilent(&*inner)
            && agilent.coverage(&centroided) != StoredCentroidCoverage::All
        {
            warn(
                "[SpectrumList_PrecursorRefine] profile spectra without centroids in the file are written as \
                 profiles; msconvert writes centroids of the vendor's library",
            );
        }
        let mut base = SpectrumListWrapper::new(inner);
        append_processing_method(base.dp_mut(), |m| {
            m.user_params.push(UserParam::new(
                "precursor refinement",
                "msPrefix defaults",
                "",
                CVID_Unknown,
            ));
        });
        Ok(SpectrumListPrecursorRefine {
            centroided,
            base,
            cache,
            target_mass_analyzer_type: target,
        })
    }

    /// pwiz `SpectrumList_PrecursorRefine::RefineMassVal(initialEstimate, index)`.
    fn refine_mass_val(
        &self,
        initial_estimate: f64,
        index: usize,
    ) -> rawbridge_msdata::model::Result<f64> {
        let mut parent_index = [index; 3];
        let mut found_parent = [false; 3];
        if initial_estimate == 0.0 {
            return Ok(initial_estimate);
        }
        let empty = || CachedInfo {
            info: Arc::new(rawbridge_msdata::model::SpectrumInfo::default()),
            data: Arc::new(Vec::new()),
        };
        let (mut info1, mut info2, mut info3) = (empty(), empty(), empty());
        // size_t arithmetic: `inner_->size()-2` wraps for fewer than 2 spectra
        let last = self.base.inner.size().wrapping_sub(2);

        loop {
            if !found_parent[0] {
                let old = parent_index[0];
                parent_index[0] = old.wrapping_sub(1);
                if old == 0 {
                    return Ok(initial_estimate);
                }
            }
            if !found_parent[1] {
                let old = parent_index[1];
                parent_index[1] = old.wrapping_add(1);
                if old >= last {
                    return Ok(initial_estimate);
                }
            }
            if !found_parent[2] {
                let old = parent_index[2];
                parent_index[2] = old.wrapping_add(1);
                if old >= last {
                    return Ok(initial_estimate);
                }
            }

            if !found_parent[0] {
                info1 = self.cache.spectrum_info(parent_index[0], false)?;
            }
            if !found_parent[1] {
                info2 = self.cache.spectrum_info(parent_index[1], false)?;
            }
            if found_parent[1] && !found_parent[2] {
                info3 = self.cache.spectrum_info(parent_index[2], false)?;
            }

            if !found_parent[0] && info1.info.ms_level == 1 {
                found_parent[0] = true;
                info1 = self.cache.spectrum_info(parent_index[0], true)?;
            }
            if !found_parent[1] && info2.info.ms_level == 1 {
                info2 = self.cache.spectrum_info(parent_index[1], true)?;
                found_parent[1] = true;
                parent_index[2] = parent_index[1] + 1;
                info3 = self.cache.spectrum_info(parent_index[2], false)?;
            }
            if found_parent[1] && parent_index[2] != index && info3.info.ms_level == 1 {
                info3 = self.cache.spectrum_info(parent_index[2], true)?;
                found_parent[2] = true;
            }

            if found_parent.iter().all(|&f| f) {
                break;
            }
        }

        if info1.data.is_empty() || info2.data.is_empty() || info3.data.is_empty() {
            return Ok(initial_estimate);
        }

        let is_orbitrap = info1.info.mass_analyzer_type == MS_orbitrap;
        let window_factor = if is_orbitrap { 30e-6 } else { 90e-6 };
        let mz_low = initial_estimate - window_factor * initial_estimate;
        let mz_high = initial_estimate + window_factor * initial_estimate;
        let mut new_centroid = 0.0;
        let mut denom = 0.0;
        let intensity_weighting_exponent = if is_orbitrap { 8.0 } else { 4.0 };
        let width: usize = if is_orbitrap { 1 } else { 2 };

        for info in [&info1, &info2, &info3] {
            let output = &info.data;
            let low = lower_bound(output, |p| p.mz < mz_low);
            let high = lower_bound(output, |p| p.mz < mz_high);
            // pwiz scans p = low ..= high, which reads one element past the
            // vector when high == size: the result then depends on heap
            // memory unless no real point would contribute.
            let mut max_index = 0usize;
            let mut intens_max = 0.0;
            let mut ix = 0usize;
            let mut p = low;
            while p <= high && p < output.len() {
                if output[p].intensity > intens_max {
                    intens_max = output[p].intensity;
                    max_index = ix;
                }
                p += 1;
                ix += 1;
            }
            let span = high as isize - low as isize;
            let contributes = max_index >= width && max_index as isize <= span - width as isize;
            if high == output.len() && contributes {
                return Err(rawbridge_msdata::model::Error::runtime(format!(
                    "[SpectrumList_PrecursorRefine] unsupported input in spectrum index {index}: the \
                     refinement window of m/z {initial_estimate} reaches the end of MS1 spectrum \
                     index {} (pwiz reads past the m/z array)",
                    info.info.index
                )));
            }
            if contributes {
                for ii in -(width as isize)..=(width as isize) {
                    let q = &output[(low as isize + max_index as isize + ii) as usize];
                    new_centroid += q.mz * q.intensity.powf(intensity_weighting_exponent);
                    denom += q.intensity.powf(intensity_weighting_exponent);
                }
            }
        }

        if denom > 0.0 {
            new_centroid /= denom;
        } else {
            new_centroid = initial_estimate;
        }
        Ok(new_centroid)
    }
}

impl SpectrumList for SpectrumListPrecursorRefine {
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
        if !TARGETS.contains(&self.target_mass_analyzer_type) {
            return self.base.inner.spectrum(index, get_binary_data);
        }
        let mut original_spectrum = match agilent(&*self.base.inner) {
            Some(list) => {
                let mut s = list.spectrum_with_stored_centroids(
                    index,
                    DetailLevel::FullData,
                    &self.centroided,
                )?;
                if s.params.has_cv_param(MS_centroid_spectrum)
                    && s.params.has_cv_param(MS_profile_spectrum)
                {
                    let params = &mut Arc::make_mut(&mut s).params.cv_params;
                    params.retain(|p| p.cvid != MS_profile_spectrum);
                }
                s
            }
            None => self.base.inner.spectrum(index, get_binary_data)?,
        };

        let spectrum_type = original_spectrum.params.cv_param_child(MS_spectrum_type);
        if spectrum_type.cvid != MS_MSn_spectrum {
            return Ok(original_spectrum);
        }
        let ms_level = original_spectrum.params.cv_param(MS_ms_level);
        if ms_level.value_as::<i32>()? < 2 {
            return Ok(original_spectrum);
        }
        let Some(first_ion) = original_spectrum
            .precursors
            .first()
            .and_then(|p| p.selected_ions.first())
        else {
            return Ok(original_spectrum);
        };
        if first_ion
            .params
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()?
            == 0.0
        {
            return Ok(original_spectrum);
        }

        let n = original_spectrum.precursors[0].selected_ions.len();
        for i in 0..n {
            let mz = original_spectrum.precursors[0].selected_ions[i]
                .params
                .cv_param(MS_selected_ion_m_z)
                .value_as::<f64>()?;
            let refined = self.refine_mass_val(mz, index)?;
            // set() without units: pwiz drops the m/z unit here
            Arc::make_mut(&mut original_spectrum).precursors[0].selected_ions[i]
                .params
                .set_value(MS_selected_ion_m_z, refined);
        }
        Ok(original_spectrum)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, _arg: &str) -> Result<SpectrumListPtr> {
    Ok(Arc::new(SpectrumListPrecursorRefine::new(ctx.msd, inner)?))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "precursorRefine",
    usage: "",
    details: "This filter recalculates the precursor m/z and charge for MS2 spectra. It looks at the prior MS1 scan to better infer the parent mass.  It only works on orbitrap, FT, and TOF data. It does not use any 3rd party (vendor DLL) code.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
