// Ported from ProteoWizard pwiz/analysis/demux/SpectrumPeakExtractor.hpp/.cpp at ed8dc8a (Apache-2.0).
// See NOTICE.

//! Bins the intensities of a spectrum into the m/z windows of a reference peak list.
//! pwiz: `SpectrumPeakExtractor`.

use super::matrix::Mat;
use crate::mz_tolerance::MzTolerance;
use rawbridge_msdata::model::{Error, Result, Spectrum};

/// pwiz `SpectrumPeakExtractor`.
#[derive(Clone, Debug)]
pub(super) struct SpectrumPeakExtractor {
    /// pwiz `_ranges`: one m/z window per reference peak.
    ranges: Vec<(f64, f64)>,
    /// pwiz `_maxDelta`.
    max_delta: f64,
    /// pwiz `_minValue`.
    min_value: f64,
    /// pwiz `_maxValue`.
    max_value: f64,
}

/// m/z and intensity arrays of a spectrum, or a runtime error (pwiz dereferences null arrays).
pub(super) fn mz_intensity(spectrum: &Spectrum) -> Result<(Vec<f64>, Vec<f64>)> {
    let mz = spectrum.get_mz_array().ok_or_else(|| {
        Error::runtime(format!(
            "[demultiplex] spectrum \"{}\" has no m/z array",
            spectrum.identity.id
        ))
    })?;
    crate::peak_filter::require_mz_order("demultiplex", spectrum)?;
    let intensity = spectrum.get_intensity_array().ok_or_else(|| {
        Error::runtime(format!(
            "[demultiplex] spectrum \"{}\" has no intensity array",
            spectrum.identity.id
        ))
    })?;
    Ok((mz.data.clone(), intensity.data.clone()))
}

impl SpectrumPeakExtractor {
    /// pwiz `SpectrumPeakExtractor(peakMzList, massError)`: windows of `peak ± (peak - (peak -
    /// massError))`, with overlapping neighbours snapped to the mean of their four edges.
    pub fn new(peak_mz_list: &[f64], mass_error: &MzTolerance) -> Self {
        let mut ranges = Vec::with_capacity(peak_mz_list.len());
        let mut max_delta = 0.0;
        for &peak_mz in peak_mz_list {
            let delta_mz = peak_mz - mass_error.sub_from(peak_mz);
            if delta_mz > max_delta {
                max_delta = delta_mz;
            }
            ranges.push((peak_mz - delta_mz, peak_mz + delta_mz));
        }
        // pwiz reads _ranges[0] even when empty; nothing is binned then, so the bounds do not matter
        let min_value = ranges.first().map_or(0.0, |r| r.0);
        let max_value = ranges.last().map_or(0.0, |r| r.1);
        let range_copy = ranges.clone();
        for i in 0..range_copy.len().saturating_sub(1) {
            if range_copy[i].1 > range_copy[i + 1].0 {
                let center =
                    (range_copy[i].1 + range_copy[i].0 + range_copy[i + 1].1 + range_copy[i + 1].0)
                        / 4.0;
                ranges[i].1 = center;
                ranges[i + 1].0 = center;
            }
        }
        SpectrumPeakExtractor {
            ranges,
            max_delta,
            min_value,
            max_value,
        }
    }

    /// pwiz `numPeaks()`.
    #[cfg(test)]
    pub fn num_peaks(&self) -> usize {
        self.ranges.len()
    }

    /// pwiz `operator()(spectrum, matrix, rowNum, weight)`: sums each peak of `spectrum` into
    /// every window that contains it, then scales the row by `weight`.
    pub fn extract(&self, spectrum: &Spectrum, m: &mut Mat, row: usize, weight: f64) -> Result<()> {
        let (mzs, intensities) = mz_intensity(spectrum)?;
        m.zero_row(row);
        let n = self.ranges.len();
        let mut bin_start = 0usize;
        for (query_index, &query) in mzs.iter().enumerate() {
            if query < self.min_value {
                continue;
            }
            if query > self.max_value {
                break;
            }
            let min_start = query - self.max_delta;
            while bin_start < n {
                if self.ranges[bin_start].0 >= min_start {
                    break;
                }
                bin_start += 1;
            }
            for (bin, &(lo, hi)) in self.ranges.iter().enumerate().skip(bin_start) {
                if lo > query {
                    break;
                }
                if lo <= query && query <= hi {
                    let v = intensities.get(query_index).copied().ok_or_else(|| {
                        Error::runtime(format!(
                            "[demultiplex] spectrum \"{}\" has fewer intensities than m/z values",
                            spectrum.identity.id
                        ))
                    })?;
                    *m.get_mut(row, bin) += v;
                }
            }
        }
        m.scale_row(row, weight);
        Ok(())
    }
}
