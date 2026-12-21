// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_thresholdFilter)
// and pwiz/analysis/spectrum_processing/ThresholdFilter.hpp/.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `threshold <type> <threshold> <orientation> [<mslevels>]`: keep the data
//! points of each spectrum that meet a threshold criterion.
//! pwiz: `ThresholdFilter` run through `SpectrumList_PeakFilter`.
//!
//! Faithful to pwiz, including two behaviours that look like defects:
//! - extra arrays (arrays other than the first m/z and intensity arrays with the
//!   same length) are rewritten by `setXYPlusPairs`, whose inner statement
//!   `(*bdExtra[i] = pair.extra[i])++` increments the stored value instead of the
//!   pointer: element 0 ends up holding the last kept point's value plus 1 and
//!   every other element is 0;
//! - the extra array to write is looked up by its array-type term, so two extra
//!   arrays with the same type both write the first one.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::istream::IStream;
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::{SpectrumDataFilter, SpectrumListPeakFilter};
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{
    BinaryDataArrayPtr, CVID, CVID_Unknown, MS_binary_data_array, MS_intensity_array, MS_m_z_array,
    MS_ms_level, MS_wavelength_array, ProcessingMethod, Spectrum, SpectrumListPtr, UserParam,
};
use std::sync::Arc;

/// Method of thresholding and meaning of the threshold value.
/// pwiz: `ThresholdFilter::ThresholdingBy_Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThresholdingByType {
    /// Keep the `<threshold>` most/least intense points; ties at the threshold
    /// are all removed. The threshold is rounded to an integer.
    Count,
    /// Like [`Count`](Self::Count), but ties at the threshold are all kept.
    CountAfterTies,
    /// Keep points more/less intense than `<threshold>`.
    AbsoluteIntensity,
    /// Keep points whose fraction of the base peak intensity is more/less than `<threshold>`.
    FractionOfBasePeakIntensity,
    /// Keep points whose fraction of the TIC is more/less than `<threshold>`.
    FractionOfTotalIntensity,
    /// Keep the most/least intense points up to `<threshold>` of the TIC (ties kept).
    FractionOfTotalIntensityCutoff,
}

impl ThresholdingByType {
    /// The factory keywords (`count`, `count-after-ties`, `absolute`,
    /// `bpi-relative`, `tic-relative`, `tic-cutoff`).
    pub fn from_keyword(s: &str) -> Option<Self> {
        Some(match s {
            "count" => Self::Count,
            "count-after-ties" => Self::CountAfterTies,
            "absolute" => Self::AbsoluteIntensity,
            "bpi-relative" => Self::FractionOfBasePeakIntensity,
            "tic-relative" => Self::FractionOfTotalIntensity,
            "tic-cutoff" => Self::FractionOfTotalIntensityCutoff,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Orientation of the thresholding. pwiz: `ThresholdFilter::ThresholdingOrientation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThresholdingOrientation {
    /// Removes the least intense points (`most-intense`).
    MostIntense,
    /// Removes the most intense points (`least-intense`).
    LeastIntense,
}

impl ThresholdingOrientation {
    /// The factory keywords (`most-intense`, `least-intense`).
    pub fn from_keyword(s: &str) -> Option<Self> {
        match s {
            "most-intense" => Some(Self::MostIntense),
            "least-intense" => Some(Self::LeastIntense),
            _ => None,
        }
    }
}

/// pwiz `ThresholdFilter::byTypeMostIntenseName`.
const BY_TYPE_MOST_INTENSE_NAME: [&str; 6] = [
    "most intense count (excluding ties at the threshold)",
    "most intense count (including ties at the threshold)",
    "absolute intensity greater than",
    "with greater intensity relative to BPI",
    "with greater intensity relative to TIC",
    "most intense TIC cutoff",
];

/// pwiz `ThresholdFilter::byTypeLeastIntenseName`.
const BY_TYPE_LEAST_INTENSE_NAME: [&str; 6] = [
    "least intense count (excluding ties at the threshold)",
    "least intense count (including ties at the threshold)",
    "absolute intensity less than",
    "with less intensity relative to BPI",
    "with less intensity relative to TIC",
    "least intense TIC cutoff",
];

/// Intensity thresholding of one spectrum's data points. pwiz: `ThresholdFilter`.
#[derive(Clone, Debug)]
pub struct ThresholdFilter {
    /// pwiz `byType`.
    pub by_type: ThresholdingByType,
    /// pwiz `threshold` (rounded for the count types).
    pub threshold: f64,
    /// pwiz `orientation`.
    pub orientation: ThresholdingOrientation,
    /// pwiz `msLevelsToThreshold`.
    pub ms_levels_to_threshold: IntegerSet,
}

impl ThresholdFilter {
    /// pwiz constructor: the count types round the threshold (C `round`).
    pub fn new(
        by_type: ThresholdingByType,
        threshold: f64,
        orientation: ThresholdingOrientation,
        ms_levels_to_threshold: IntegerSet,
    ) -> Self {
        let threshold = match by_type {
            ThresholdingByType::Count | ThresholdingByType::CountAfterTies => threshold.round(),
            _ => threshold,
        };
        ThresholdFilter {
            by_type,
            threshold,
            orientation,
            ms_levels_to_threshold,
        }
    }

    /// pwiz constructor with the default `msLevelsToThreshold` (`1-`).
    pub fn with_all_levels(
        by_type: ThresholdingByType,
        threshold: f64,
        orientation: ThresholdingOrientation,
    ) -> Self {
        Self::new(by_type, threshold, orientation, IntegerSet::positive())
    }
}

fn runtime(msg: &str) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::runtime(msg)
}

/// Index of the first m/z (or wavelength) array: pwiz `getMZArray()`.
fn mz_index(arrays: &[BinaryDataArrayPtr]) -> Option<usize> {
    arrays
        .iter()
        .position(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array))
}

/// Index of the first intensity array: pwiz `getIntensityArray()`.
fn intensity_index(arrays: &[BinaryDataArrayPtr]) -> Option<usize> {
    arrays
        .iter()
        .position(|a| a.has_cv_param(MS_intensity_array))
}

/// pwiz anonymous `getExtraArrays`: every array other than the m/z and
/// intensity arrays whose length equals the m/z array's.
fn extra_arrays(arrays: &[BinaryDataArrayPtr], mz: usize, intensity: usize) -> Vec<usize> {
    let n = arrays[mz].data.len();
    (0..arrays.len())
        .filter(|&i| i != mz && i != intensity && arrays[i].data.len() == n)
        .collect()
}

/// Removes every data point (the `threshold == 0` and `tic == 0` branches).
fn clear_all(s: &mut Spectrum, mz: usize, intensity: usize) {
    for e in extra_arrays(&s.binary_data_array_ptrs, mz, intensity) {
        Arc::make_mut(&mut s.binary_data_array_ptrs[e]).data.clear();
    }
    Arc::make_mut(&mut s.binary_data_array_ptrs[mz])
        .data
        .clear();
    Arc::make_mut(&mut s.binary_data_array_ptrs[intensity])
        .data
        .clear();
    s.default_array_length = 0;
}

/// `std::lower_bound(first, last, value, comp)` over `perm`: the first element
/// for which `comp(element, value)` is false.
fn lower_bound(perm: &[usize], comp: impl Fn(usize) -> bool) -> usize {
    perm.partition_point(|&e| comp(e))
}

impl ThresholdFilter {
    /// pwiz `ThresholdFilter::operator()`.
    fn threshold_spectrum(&self, s: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        let ms_level: i32 = s.cv_param(MS_ms_level).value_as()?;
        if !self.ms_levels_to_threshold.contains(ms_level) {
            return Ok(());
        }

        // do nothing to empty spectra
        if s.default_array_length == 0 {
            return Ok(());
        }

        // pwiz dereferences both arrays unchecked; fail closed instead
        let mz = mz_index(&s.binary_data_array_ptrs)
            .ok_or_else(|| runtime("[ThresholdFilter] spectrum has no m/z array"))?;
        let intensity = intensity_index(&s.binary_data_array_ptrs)
            .ok_or_else(|| runtime("[ThresholdFilter] spectrum has no intensity array"))?;

        let count_type = matches!(
            self.by_type,
            ThresholdingByType::Count | ThresholdingByType::CountAfterTies
        );
        if count_type {
            // if count threshold is greater than number of data points, return as is
            if s.default_array_length as f64 <= self.threshold {
                return Ok(());
            } else if self.threshold == 0.0 {
                clear_all(s, mz, intensity);
                return Ok(());
            }
        }

        // getXYPlusPairs: the pairs are kept as columns plus a permutation
        let arrays = &s.binary_data_array_ptrs;
        if arrays[mz].data.len() != arrays[intensity].data.len() {
            return Err(runtime("[getXYPlusPairs()] Sizes do not match."));
        }
        let x: Vec<f64> = arrays[mz].data.clone();
        let y: Vec<f64> = arrays[intensity].data.clone();
        let extras = extra_arrays(arrays, mz, intensity);
        let extra_values: Vec<Vec<f64>> = extras.iter().map(|&e| arrays[e].data.clone()).collect();
        let n = x.len();
        let mut perm: Vec<usize> = (0..n).collect();

        match self.orientation {
            ThresholdingOrientation::MostIntense => msvc_sort(&mut perm, &mut |a, b| y[*a] > y[*b]),
            ThresholdingOrientation::LeastIntense => {
                msvc_sort(&mut perm, &mut |a, b| y[*a] < y[*b])
            }
        }

        let tic = perm.iter().fold(0.0, |sum, &i| sum + y[i]);
        if tic == 0.0 {
            clear_all(s, mz, intensity);
            return Ok(());
        }

        let most = self.orientation == ThresholdingOrientation::MostIntense;
        let bpi = if most { y[perm[0]] } else { y[perm[n - 1]] };
        let threshold = self.threshold;

        // number of points kept: pwiz's thresholdItr - begin
        let keep = match self.by_type {
            ThresholdingByType::Count => {
                // pwiz indexes begin + (size_t) threshold without a bounds check
                // when defaultArrayLength disagrees with the data; fail closed
                if threshold < 0.0 || threshold >= n as f64 {
                    return Err(runtime(
                        "[ThresholdFilter] count threshold outside the spectrum's data points",
                    ));
                }
                let mut k = threshold as usize;
                // iterate backward until a non-tie is found
                while k > 0 && y[perm[k - 1]] == y[perm[k]] {
                    k -= 1;
                }
                k
            }
            ThresholdingByType::CountAfterTies => {
                if threshold < 1.0 || threshold > n as f64 {
                    return Err(runtime(
                        "[ThresholdFilter] count threshold outside the spectrum's data points",
                    ));
                }
                let mut k = threshold as usize - 1;
                // iterate forward until a non-tie is found
                loop {
                    let i = y[perm[k]];
                    k += 1;
                    if k == n || i != y[perm[k]] {
                        break;
                    }
                }
                k
            }
            ThresholdingByType::AbsoluteIntensity => {
                if most {
                    lower_bound(&perm, |e| y[e] > threshold)
                } else {
                    lower_bound(&perm, |e| y[e] < threshold)
                }
            }
            ThresholdingByType::FractionOfBasePeakIntensity => {
                let value = threshold * bpi;
                if most {
                    lower_bound(&perm, |e| y[e] / bpi > value / bpi)
                } else {
                    lower_bound(&perm, |e| y[e] / bpi < value / bpi)
                }
            }
            ThresholdingByType::FractionOfTotalIntensity => {
                let value = threshold * tic;
                if most {
                    lower_bound(&perm, |e| y[e] / tic > value / tic)
                } else {
                    lower_bound(&perm, |e| y[e] / tic < value / tic)
                }
            }
            ThresholdingByType::FractionOfTotalIntensityCutoff => {
                // starting at the (most/least intense point)/TIC fraction, calculate the running sum
                let mut cumulative = y[perm[0]] / tic;
                let mut i = 1;
                while cumulative < threshold - 1e-6 && i < n {
                    cumulative += y[perm[i]] / tic;
                    i += 1;
                }
                let mut k = i - 1;
                // iterate forward until a non-tie is found
                while k != n {
                    let v = y[perm[k]];
                    k += 1;
                    if k == n || v != y[perm[k]] {
                        break;
                    }
                }
                k
            }
        };

        msvc_sort(&mut perm[..keep], &mut |a, b| x[*a] < x[*b]);

        let extra_types: Vec<CVID> = extras
            .iter()
            .map(|&e| {
                s.binary_data_array_ptrs[e]
                    .cv_param_child(MS_binary_data_array)
                    .cvid
            })
            .collect();
        let y_units = s.binary_data_array_ptrs[intensity]
            .cv_param_child(MS_intensity_array)
            .units;
        set_xy_plus_pairs(
            s,
            &perm[..keep],
            &x,
            &y,
            &extra_values,
            y_units,
            &extra_types,
        )
    }
}

/// pwiz anonymous `setXYPlusPairs`, including its extra-array defect (see the
/// module docs).
fn set_xy_plus_pairs(
    s: &mut Spectrum,
    kept: &[usize],
    x: &[f64],
    y: &[f64],
    extra_values: &[Vec<f64>],
    y_units: CVID,
    extra_types: &[CVID],
) -> rawbridge_msdata::model::Result<()> {
    s.set_mz_intensity_arrays(&[], &[], y_units)?;

    let size = kept.len();
    if size == 0 {
        return Ok(());
    }

    // the arrays written: the first array having each extra array's type
    let mut targets = Vec::with_capacity(extra_types.len());
    for &t in extra_types {
        let target = if t == CVID_Unknown {
            None
        } else {
            s.binary_data_array_ptrs
                .iter()
                .position(|a| a.has_cv_param(t))
        };
        let target = target.ok_or_else(|| {
            runtime("[setXYPlusPairs] array of given unit type not found in spectrum")
        })?;
        Arc::make_mut(&mut s.binary_data_array_ptrs[target])
            .data
            .clear();
        targets.push(target);
    }

    let (mz, intensity) = (
        mz_index(&s.binary_data_array_ptrs).expect("set above"),
        intensity_index(&s.binary_data_array_ptrs).expect("set above"),
    );
    Arc::make_mut(&mut s.binary_data_array_ptrs[mz]).data = kept.iter().map(|&i| x[i]).collect();
    Arc::make_mut(&mut s.binary_data_array_ptrs[intensity]).data =
        kept.iter().map(|&i| y[i]).collect();
    for &t in &targets {
        Arc::make_mut(&mut s.binary_data_array_ptrs[t])
            .data
            .resize(size, 0.0);
    }
    // `(*bdExtra[i] = pair.extra[i])++` assigns element 0 and increments the value
    for &p in kept {
        for (i, &t) in targets.iter().enumerate() {
            Arc::make_mut(&mut s.binary_data_array_ptrs[t]).data[0] = extra_values[i][p] + 1.0;
        }
    }

    s.default_array_length = size;
    Ok(())
}

impl SpectrumDataFilter for ThresholdFilter {
    fn apply(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        self.threshold_spectrum(spectrum)
    }

    fn describe(&self, method: &mut ProcessingMethod) {
        let names = match self.orientation {
            ThresholdingOrientation::MostIntense => &BY_TYPE_MOST_INTENSE_NAME,
            ThresholdingOrientation::LeastIntense => &BY_TYPE_LEAST_INTENSE_NAME,
        };
        method.user_params.push(UserParam::new(
            names[self.by_type.index()],
            self.threshold.lexical_string(),
            "",
            CVID_Unknown,
        ));
    }
}

/// pwiz `filterCreator_thresholdFilter`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let mut by_type_arg = String::new();
    let mut orientation_arg = String::new();
    let mut threshold = 0.0;
    let mut ms_levels = IntegerSet::positive();

    parser
        .read_token(&mut by_type_arg)
        .read_f64(&mut threshold)
        .read_token(&mut orientation_arg);

    if parser.ok() {
        let mut ms_level_sets = String::new();
        parser.getline(&mut ms_level_sets);
        if !ms_level_sets.is_empty() {
            ms_levels = IntegerSet::parsed(&ms_level_sets)?;
        }
    }

    let by_type = ThresholdingByType::from_keyword(&by_type_arg)
        .ok_or_else(|| FilterError::user(format!("unknown ThresholdFilter type {by_type_arg}")))?;
    let orientation = ThresholdingOrientation::from_keyword(&orientation_arg).ok_or_else(|| {
        FilterError::user(format!(
            "unknown ThresholdFilter orientation {orientation_arg}"
        ))
    })?;

    let filter = ThresholdFilter::new(by_type, threshold, orientation, ms_levels);
    Ok(Arc::new(SpectrumListPeakFilter::new(
        inner,
        Box::new(filter),
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "threshold",
    usage: "<type> <threshold> <orientation> [<mslevels>]",
    details: "This filter keeps data whose values meet various threshold criteria.\n   <type> must be one of:\n      count - keep the n=<threshold> [most|least] intense data points, where n is an integer.  Any data points with the same intensity as the nth [most|least] intense data point are removed.\n      count-after-ties - like \"count\", except that any data points with the same intensity as the nth [most|least] data point are retained.\n      absolute - keep data whose absolute intensity is [more|less] than <threshold>\n      bpi-relative - keep data whose intensity is [more|less] than <threshold> percent of the base peak intensity.  Percentage is expressed as a number between 0 and 1, for example 75 percent is \"0.75\".\n      tic-relative - keep data whose individual intensities are [more|less] than <threshold> percent of the total ion current for the scan. Again, precentage is expressed as a number between 0 and 1.\n      tic-cutoff - keep the [most|least] intense data points up to <threshold> percent of the total ion current.  That is, the TIC of the retained points is <threshold> percent (expressed as a number between 0 and 1) of the original TIC.\n   <orientation> must be one of:\n      most-intense (keep m/z-intensity pairs above the threshold)\n      least-intense (keep m/z-intensity pairs below the threshold)\n   <mslevels> is an optional int_set of MS levels - if provided, only scans with those MS levels will be filtered, and others left untouched.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
