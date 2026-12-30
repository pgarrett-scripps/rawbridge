// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ZeroSamplesFilter.hpp/.cpp,
// SpectrumListFactory.cpp (filterCreator_ZeroSamples), pwiz/analysis/common/ZeroSampleFiller.cpp and
// pwiz/analysis/common/ExtraZeroSamplesFilter.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `zeroSamples removeExtra|addMissing[=<flankingZeroCount>] [<MS_levels>]`:
//! removes runs of zero-intensity samples, or inserts missing zero samples.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::istream::IStream;
use crate::peak_filter::{
    append_processing_method, keep_peaks, other_peak_arrays, require_mz_order,
};
use rawbridge_msdata::model::{
    MS_centroid_spectrum, MS_intensity_array, MS_m_z_array, MS_ms_level, MS_wavelength_array,
    Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr,
    UserParam,
};
use std::sync::Arc;

/// pwiz `ZeroSampleFiller::fill`: inserts up to `zero_sample_count` flanking
/// zero samples around runs of non-zero samples, inferring the local sample
/// rate. Like pwiz, the count is used as `(int) zeroSampleCount`, so
/// `usize::MAX` (pwiz's "-1" default) inserts nothing.
///
/// Where pwiz would read outside the arrays (a single non-zero sample, or a
/// non-zero last sample left by the forward pass) this fails instead.
pub fn zero_sample_fill(
    x: &[f64],
    y: &[f64],
    zero_sample_count: usize,
) -> std::result::Result<(Vec<f64>, Vec<f64>), String> {
    if x.len() != y.len() {
        return Err("[ZeroSampleFiller::fill()] x and y arrays must be the same size".into());
    }
    let count = zero_sample_count as i32 as i64;
    let oob_read =
        || "[ZeroSampleFiller::fill()] sample rate cannot be inferred at the array end".to_string();

    // start with the original data
    let mut xf = x.to_vec();
    let mut yf = y.to_vec();
    let n0 = y.len() as i64;
    let at = |v: &[f64], i: i64| -> std::result::Result<f64, String> {
        usize::try_from(i)
            .ok()
            .and_then(|i| v.get(i).copied())
            .ok_or_else(oob_read)
    };

    // insert flanking zeros around non-zero data points
    let mut was_in_data = false;
    for i in (0..n0).rev() {
        let now_in_data = yf[i as usize] > 0.0;
        if now_in_data && !was_in_data && count >= 1 {
            // step forward to check for missing samples

            // at i==0, fudge the first order delta
            let first_order_delta = if i < 1 {
                at(&xf, i + 1)? - at(&xf, i)?
            } else {
                at(&xf, i)? - at(&xf, i - 1)?
            };
            // at i==1 or when possibly between signals, assume no second order delta
            let second_order_delta = if i < 2 || at(&yf, i - 1)? == 0.0 {
                0.0
            } else {
                first_order_delta - (at(&xf, i - 1)? - at(&xf, i - 2)?)
            };
            let mut total_delta = 0.0;
            for j in 1..=count {
                total_delta += second_order_delta;
                let new_x = at(&xf, i + j - 1)? + first_order_delta + total_delta;
                let oob = i + j >= n0;
                // sampleDelta should never be less than negative firstOrderDelta
                let sample_delta = if oob { 0.0 } else { at(&xf, i + j)? - new_x };
                if sample_delta < -first_order_delta {
                    break;
                }
                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta > first_order_delta {
                    xf.insert((i + j) as usize, new_x);
                    yf.insert((i + j) as usize, 0.0);
                }
            }
        }
        was_in_data = now_in_data;
    }

    let mut was_in_data = false;
    let mut i: i64 = 0;
    while i < yf.len() as i64 {
        let end = yf.len() as i64;
        let now_in_data = yf[i as usize] > 0.0;
        if now_in_data && !was_in_data && count >= 1 {
            // step backward to check for missing samples

            // at i==end-1, fudge the first order delta
            let first_order_delta = if i == end - 1 {
                at(&xf, i)? - at(&xf, i - 1)?
            } else {
                at(&xf, i + 1)? - at(&xf, i)?
            };
            // at i==end-2 or when possibly between signals, assume no second order delta
            let second_order_delta = if i == end - 2 || at(&yf, i + 1)? == 0.0 {
                0.0
            } else {
                (at(&xf, i + 2)? - at(&xf, i + 1)?) - first_order_delta
            };
            let mut total_delta = 0.0;
            for j in 1..=count {
                total_delta += second_order_delta;
                let new_x = (at(&xf, i - j + 1)? - first_order_delta) - total_delta;
                let oob = i - j < 0;
                // sampleDelta should never be greater than firstOrderDelta
                let sample_delta = if oob { 0.0 } else { at(&xf, i - j)? - new_x };
                if sample_delta > first_order_delta {
                    break;
                }
                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta <= -first_order_delta {
                    xf.insert((i - j + 1) as usize, new_x);
                    yf.insert((i - j + 1) as usize, 0.0);
                    i += 1;
                }
            }
        }
        was_in_data = now_in_data;
        i += 1;
    }
    Ok((xf, yf))
}

/// pwiz `ExtraZeroSamplesFilter::remove_zeros`: drops zero samples, keeping
/// those that flank non-zero samples if `preserve_flanking_zeros`.
pub fn remove_extra_zeros(
    x: &[f64],
    y: &[f64],
    preserve_flanking_zeros: bool,
) -> std::result::Result<(Vec<f64>, Vec<f64>), String> {
    if x.len() != y.len() {
        return Err(
            "[ExtraZeroSamplesFilter::remove_zeros()] x and y arrays must be the same size".into(),
        );
    }
    let kept = kept_samples(y, preserve_flanking_zeros);
    Ok((
        kept.iter().map(|&i| x[i]).collect(),
        kept.iter().map(|&i| y[i]).collect(),
    ))
}

/// Positions of the samples that [`remove_extra_zeros`] keeps.
fn kept_samples(y: &[f64], preserve_flanking_zeros: bool) -> Vec<usize> {
    let nz = |i: usize| y.get(i).is_some_and(|v| *v != 0.0);
    // pwiz leaves three samples or fewer as they are
    let short = preserve_flanking_zeros && y.len() <= 3;
    (0..y.len())
        .filter(|&i| {
            let flanks = nz(i + 1) || (i > 0 && nz(i - 1));
            short || nz(i) || (preserve_flanking_zeros && flanks)
        })
        .collect()
}

/// pwiz `SpectrumList_ZeroSamplesFilter::Mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZeroSamplesMode {
    /// pwiz `Mode_RemoveExtraZeros`.
    RemoveExtraZeros,
    /// pwiz `Mode_AddMissingZeros`.
    AddMissingZeros,
}

/// pwiz `SpectrumList_ZeroSamplesFilter`.
pub struct SpectrumListZeroSamplesFilter {
    base: SpectrumListWrapper,
    mode: ZeroSamplesMode,
    flanking_zero_count: usize,
    ms_levels_to_filter: IntegerSet,
}

impl SpectrumListZeroSamplesFilter {
    /// pwiz constructor: appends the processing method.
    pub fn new(
        inner: SpectrumListPtr,
        ms_levels_to_filter: IntegerSet,
        mode: ZeroSamplesMode,
        flanking_zero_count: usize,
    ) -> Self {
        let mut base = SpectrumListWrapper::new(inner);
        append_processing_method(base.dp_mut(), |m| {
            let name = match mode {
                ZeroSamplesMode::RemoveExtraZeros => "removed extra zero samples",
                ZeroSamplesMode::AddMissingZeros => "added missing zero samples",
            };
            m.user_params.push(UserParam::named(name));
        });
        SpectrumListZeroSamplesFilter {
            base,
            mode,
            flanking_zero_count,
            ms_levels_to_filter,
        }
    }

    fn filter(&self, s: &mut Spectrum) -> std::result::Result<(), String> {
        let mz_index = s
            .binary_data_array_ptrs
            .iter()
            .position(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array));
        let intensity_index = s
            .binary_data_array_ptrs
            .iter()
            .position(|a| a.has_cv_param(MS_intensity_array));
        // pwiz dereferences the null array pointer here
        let (Some(mi), Some(ii)) = (mz_index, intensity_index) else {
            return Err("spectrum has no m/z or no intensity array".into());
        };
        if mi == ii {
            return Err("m/z and intensity are the same array".into());
        }
        let mz = &s.binary_data_array_ptrs[mi].data;
        let intensity = &s.binary_data_array_ptrs[ii].data;
        let others = other_peak_arrays(s, mi, ii);
        let (xs, ys) = match self.mode {
            ZeroSamplesMode::AddMissingZeros => {
                require_mz_order("zeroSamples", s).map_err(|e| e.to_string())?;
                let filled = zero_sample_fill(mz, intensity, self.flanking_zero_count)?;
                if !others.is_empty() && filled.0.len() != mz.len() {
                    return Err("addMissing cannot give the added points a value in the other arrays that have one per peak, such as ion mobility".into());
                }
                filled
            }
            // preserve flanking zeros if not centroided
            ZeroSamplesMode::RemoveExtraZeros => {
                let preserve = !s.has_cv_param(MS_centroid_spectrum);
                let samples = remove_extra_zeros(mz, intensity, preserve)?;
                let kept = kept_samples(intensity, preserve);
                keep_peaks(s, &others, &kept);
                samples
            }
        };
        s.default_array_length = xs.len();
        Arc::make_mut(&mut s.binary_data_array_ptrs[mi]).data = xs;
        Arc::make_mut(&mut s.binary_data_array_ptrs[ii]).data = ys;
        Ok(())
    }
}

impl SpectrumList for SpectrumListZeroSamplesFilter {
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
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let mut s = self.base.inner.spectrum(index, true)?;
        if !self
            .ms_levels_to_filter
            .contains(s.cv_param(MS_ms_level).value_as::<i32>()?)
        {
            return Ok(s);
        }
        let spectrum = Arc::make_mut(&mut s);
        self.filter(spectrum).map_err(|e| {
            rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumList_ZeroSamplesFilter] Error filtering intensity data: {e}"
            ))
        })?;
        spectrum.data_processing_ptr = Some(self.base.dp.clone());
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// C `atoi` (saturating where MSVC's `strtol`-based atoi saturates).
fn atoi(s: &str) -> i32 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && crate::istream::is_space(b[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        negative = b[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        v = (v * 10 + (b[i] - b'0') as i64).min(i64::from(i32::MAX) + 1);
        i += 1;
    }
    let v = if negative { -v } else { v };
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let mut action = String::new();
    parser.read_token(&mut action);
    let remover = action == "removeExtra";
    let mut flanking_zero_count: i32 = -1;
    if let Some(eq) = action.rfind('=') {
        flanking_zero_count = atoi(&action[eq + 1..]);
        action.truncate(eq);
    }
    if !remover && action != "addMissing" {
        return Err(FilterError::user(format!(
            "[SpectrumListFactory::filterCreator_ZeroSamples()] unknown mode \"{action}\""
        )));
    }
    let mut ms_level_sets = String::new();
    parser.getline(&mut ms_level_sets);
    if ms_level_sets.is_empty() {
        ms_level_sets = "1-".into(); // default is all msLevels
    }
    let ms_levels_to_filter = IntegerSet::parsed(&ms_level_sets)?;
    Ok(Arc::new(SpectrumListZeroSamplesFilter::new(
        inner,
        ms_levels_to_filter,
        if remover {
            ZeroSamplesMode::RemoveExtraZeros
        } else {
            ZeroSamplesMode::AddMissingZeros
        },
        // int -> size_t
        flanking_zero_count as isize as usize,
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "zeroSamples",
    usage: "<mode> [<MS_levels>]",
    details: "This filter deals with zero values in spectra - either removing them, or adding them where they are missing.\n  <mode> is either removeExtra or addMissing[=<flankingZeroCount>] .\n  <MS_levels> is optional, when provided (as an int_set) the filter is applied only to spectra with those MS levels.\nWhen <mode> is \"removeExtra\", consecutive zero intensity peaks are removed from spectra.  For example, a peak list\n  \"100.1,1000 100.2,0 100.3,0 100.4,0 100.5,0 100.6,1030\"\nwould become \n  \"100.1,1000 100.2,0 100.5,0 100.6,1030\"\nand a peak list \n  \"100.1,0 100.2,0 100.3,0 100.4,0 100.5,0 100.6,1030 100.7,0 100.8,1020 100.9,0 101.0,0\"\nwould become \n  \"100.5,0 100.6,1030 100.7,0 100.8,1020 100.9,0\"\nWhen <mode> is \"addMissing\", each spectrum's sample rate is automatically determined (the rate can change but only gradually) and flanking zeros are inserted around non-zero data points.  The optional [=<flankingZeroCount>] value can be used to limit the number of flanking zeros, otherwise the spectrum is completely populated between nonzero points. For example, to make sure spectra have at least 5 flanking zeros around runs on nonzero points, use filter \"addMissing=5\".",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
