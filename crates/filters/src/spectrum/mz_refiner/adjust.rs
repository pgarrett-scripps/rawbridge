// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_MZRefiner.cpp
// (ShiftData, AdjustmentObject, AdjustSimpleGlobal, BinnedAdjustmentObject, AdjustByScanTime,
// AdjustByMassToCharge, median) at ed8dc8a (Apache-2.0). See NOTICE.

//! The mass measurement error models mzRefiner chooses from: a global shift
//! (median ppm error) and two binned dependent shifts (scan time, m/z).

use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::lexical::{format_g_msvc, lexical_cast_string};

/// pwiz `ShiftData`: one measurement error data point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ShiftData {
    /// In seconds.
    pub scan_time: f64,
    pub mass_error: f64,
    pub ppm_error: f64,
    pub calc_mz: f64,
    pub exper_mz: f64,
}

/// pwiz `median(vector<double>&)`: sorts `list` and returns the true median
/// (mean of the two centre values for an even count; 0 for an empty list).
pub(crate) fn median(list: &mut [f64]) -> f64 {
    msvc_sort(list, &mut |a, b| a < b);
    if list.is_empty() {
        return 0.0;
    }
    if list.len() % 2 == 1 {
        list[list.len() / 2]
    } else {
        let l_shift = list[list.len() / 2 - 1];
        let r_shift = list[list.len() / 2];
        (l_shift + r_shift) / 2.0
    }
}

/// Which concrete pwiz `AdjustmentObject` subclass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdjustmentKind {
    /// `AdjustSimpleGlobal`.
    SimpleGlobal,
    /// `AdjustByScanTime`.
    ByScanTime,
    /// `AdjustByMassToCharge`.
    ByMassToCharge,
}

/// pwiz `AdjustmentObject` hierarchy, flattened: the global shift fields plus
/// the binned-shift fields (unused for the global shift).
#[derive(Clone, Debug)]
pub(crate) struct Adjustment {
    pub kind: AdjustmentKind,
    pub pretty_adjustment: String,
    pub stdev: f64,
    pub mad: f64,
    pub percent_improvement: f64,
    pub global_shift: f64,
    pub global_st_dev: f64,
    pub global_mad: f64,
    // AdjustSimpleGlobal
    shift_error: f64,
    freq_hist_bins: Vec<i32>,
    freq_hist_bin_size: f64,
    freq_hist_bin_count: i32,
    mode_error: f64,
    // BinnedAdjustmentObject
    shifts: Vec<f64>,
    is_valid_bin: Vec<bool>,
    counts: Vec<u32>,
    bin_size: f64,
    sort_bins: Vec<Vec<f64>>,
    bins: usize,
    highest_count_bin: usize,
    lowest_valid_bin: usize,
    highest_valid_bin: usize,
}

impl Adjustment {
    fn base(kind: AdjustmentKind, g_shift: f64, g_st_dev: f64, g_mad: f64) -> Self {
        let (pretty, bin_size) = match kind {
            AdjustmentKind::SimpleGlobal => ("Global Shift", 0.0),
            // Bin size of 75 seconds: captures at least 14 scans, and up to 50, on Agilent QTOF
            AdjustmentKind::ByScanTime => ("Using scan time dependency", 75.0),
            AdjustmentKind::ByMassToCharge => ("Using mass to charge dependency", 25.0),
        };
        Adjustment {
            kind,
            pretty_adjustment: pretty.to_string(),
            stdev: 0.0,
            mad: 0.0,
            percent_improvement: 0.0,
            global_shift: g_shift,
            global_st_dev: g_st_dev,
            global_mad: g_mad,
            shift_error: 0.0,
            freq_hist_bins: Vec::new(),
            freq_hist_bin_size: 0.0,
            freq_hist_bin_count: 0,
            mode_error: 0.0,
            shifts: Vec::new(),
            is_valid_bin: Vec::new(),
            counts: Vec::new(),
            bin_size,
            sort_bins: Vec::new(),
            bins: 0,
            highest_count_bin: 0,
            lowest_valid_bin: 0,
            highest_valid_bin: 0,
        }
    }

    /// pwiz `AdjustSimpleGlobal()` (`AdjustmentObject(0, 0, 0)`).
    pub(crate) fn simple_global() -> Self {
        Self::base(AdjustmentKind::SimpleGlobal, 0.0, 0.0, 0.0)
    }

    /// pwiz `AdjustByScanTime(gShift, gStDev, gMAD)`.
    pub(crate) fn by_scan_time(g_shift: f64, g_st_dev: f64, g_mad: f64) -> Self {
        Self::base(AdjustmentKind::ByScanTime, g_shift, g_st_dev, g_mad)
    }

    /// pwiz `AdjustByMassToCharge(gShift, gStDev, gMAD)`.
    pub(crate) fn by_mass_to_charge(g_shift: f64, g_st_dev: f64, g_mad: f64) -> Self {
        Self::base(AdjustmentKind::ByMassToCharge, g_shift, g_st_dev, g_mad)
    }

    /// pwiz `AdjustSimpleGlobal::getShift()`.
    pub(crate) fn get_shift(&self) -> f64 {
        self.shift_error
    }

    /// pwiz `calculate(vector<ShiftDataPtr>&)` (virtual).
    pub(crate) fn calculate(&mut self, data: &mut [ShiftData]) {
        match self.kind {
            AdjustmentKind::SimpleGlobal => self.calculate_global(data),
            AdjustmentKind::ByScanTime => {
                msvc_sort(data, &mut |a, b| a.scan_time < b.scan_time);
                self.calculate_binned(data, |d| d.scan_time);
            }
            AdjustmentKind::ByMassToCharge => {
                msvc_sort(data, &mut |a, b| a.exper_mz < b.exper_mz);
                self.calculate_binned(data, |d| d.exper_mz);
            }
        }
    }

    /// pwiz `shift(scanTime, mass)` (virtual).
    pub(crate) fn shift(&self, scan_time: f64, mass: f64) -> f64 {
        match self.kind {
            AdjustmentKind::SimpleGlobal => mass * (1.0 - self.shift_error / 1.0e6),
            AdjustmentKind::ByScanTime => self.bin_shift(scan_time, mass),
            AdjustmentKind::ByMassToCharge => self.bin_shift(mass, mass),
        }
    }

    /// pwiz `getShiftRange()` (virtual).
    pub(crate) fn get_shift_range(&self) -> String {
        match self.kind {
            AdjustmentKind::SimpleGlobal => lexical_cast_string(&self.shift_error),
            _ => {
                let mut min = self.shifts[self.lowest_valid_bin];
                let mut max = self.shifts[self.lowest_valid_bin];
                for &s in &self.shifts[self.lowest_valid_bin..=self.highest_valid_bin] {
                    if s < min {
                        min = s;
                    }
                    if s > max {
                        max = s;
                    }
                }
                format!(
                    "{} to {}",
                    lexical_cast_string(&min),
                    lexical_cast_string(&max)
                )
            }
        }
    }

    /// pwiz `AdjustSimpleGlobal::calculate`: median ppm error, with a 0.5 ppm
    /// frequency histogram over [-50, 50] for the mode and the peak check.
    fn calculate_global(&mut self, data: &mut [ShiftData]) {
        msvc_sort(data, &mut |a, b| a.ppm_error < b.ppm_error);
        let median_error = data[data.len() / 2].ppm_error;
        let mut sum_ppm_error = 0.0;
        self.freq_hist_bin_size = 0.5;
        self.freq_hist_bin_count = (100.0 / self.freq_hist_bin_size + 1.0) as i32;
        self.freq_hist_bins
            .resize(self.freq_hist_bin_count as usize, 0);
        for i in data.iter() {
            if -50.0 <= i.ppm_error && i.ppm_error <= 50.0 {
                let bin = ((i.ppm_error + 50.0) * (1.0 / self.freq_hist_bin_size) + 0.5) as i32;
                self.freq_hist_bins[bin as usize] += 1;
                sum_ppm_error += i.ppm_error;
            }
        }

        let avg_error = sum_ppm_error / data.len() as f64;
        let mut sum_variance = 0.0;
        let mut mode_variance = 0.0;
        let mut median_variance = 0.0;
        let mut mad_list = Vec::with_capacity(data.len());

        let mut high = 0;
        for i in 0..self.freq_hist_bin_count {
            if self.freq_hist_bins[i as usize] > high {
                high = self.freq_hist_bins[i as usize];
                self.mode_error = (i as f64 * self.freq_hist_bin_size) - 50.0;
            }
        }
        for i in data.iter() {
            sum_variance += (i.ppm_error - avg_error) * (i.ppm_error - avg_error);
            mode_variance += (i.ppm_error - self.mode_error) * (i.ppm_error - self.mode_error);
            median_variance += (i.ppm_error - median_error) * (i.ppm_error - median_error);
            mad_list.push((i.ppm_error - median_error).abs());
        }
        let _avg_st_dev = (sum_variance / data.len() as f64).sqrt();
        let _mode_st_dev = (mode_variance / data.len() as f64).sqrt();
        let median_st_dev = (median_variance / data.len() as f64).sqrt();
        self.mad = median(&mut mad_list);

        self.percent_improvement = 0.0;
        self.shift_error = median_error;
        self.stdev = median_st_dev;

        // oss2 << ": " << shiftError << " ppm" (ostream default precision 6)
        self.pretty_adjustment
            .push_str(&format!(": {} ppm", format_g_msvc(self.shift_error, 6)));

        self.global_shift = self.shift_error;
        self.global_st_dev = self.stdev;
        self.global_mad = self.mad;
    }

    /// pwiz `AdjustSimpleGlobal::checkForPeak`: false if there is no
    /// significant peak at the median of the ppm error histogram.
    pub(crate) fn check_for_peak(&self) -> bool {
        if self.freq_hist_bins.is_empty() {
            return false;
        }
        let inv = 1.0 / self.freq_hist_bin_size;
        let median_bin = ((self.shift_error + 50.0) * inv + 0.5) as i32 as usize;
        let ten_ppm_bins = (inv * 10.0) as usize;
        let count = self.freq_hist_bin_count as usize;
        let median_less_ten_bin = median_bin.saturating_sub(ten_ppm_bins);
        let median_plus_ten_bin = if median_bin < count.wrapping_sub(ten_ppm_bins) {
            median_bin + ten_ppm_bins
        } else {
            count - 1
        };
        let max_bin = ((self.mode_error + 50.0) * inv + 0.5) as i32 as usize;
        if max_bin < median_less_ten_bin || median_plus_ten_bin < max_bin {
            return false;
        }
        let mut sum = 0i32;
        let mut n = 0i32;
        for (i, &c) in self.freq_hist_bins.iter().enumerate() {
            if median_less_ten_bin <= i && i <= median_plus_ten_bin {
                continue;
            }
            if c > 0 {
                sum += c;
                n += 1;
            }
        }
        if n == 0 {
            return true;
        }
        let average = sum as f64 / n as f64;
        self.freq_hist_bins[max_bin] as f64 >= average * 5.0
    }

    /// pwiz `AdjustByScanTime::calculate` / `AdjustByMassToCharge::calculate`
    /// after their sort: populate the bins, then `processBins`.
    fn calculate_binned(&mut self, data: &[ShiftData], dep: impl Fn(&ShiftData) -> f64) {
        let first = dep(&data[0]);
        let last = dep(&data[data.len() - 1]);
        self.lowest_valid_bin = (first / self.bin_size) as usize;
        self.highest_valid_bin = (last / self.bin_size) as usize;
        self.bins = ((last + (self.bin_size * 4.0)) / self.bin_size) as usize;
        self.sort_bins.resize(self.bins, Vec::new());
        self.counts.resize(self.bins, 0);
        for i in data {
            let use_bin = (dep(i) / self.bin_size) as i32 as usize;
            self.sort_bins[use_bin].push(i.ppm_error);
            self.counts[use_bin] += 1;
        }
        self.process_bins();
    }

    /// pwiz `BinnedAdjustmentObject::processBins`.
    fn process_bins(&mut self) {
        self.shifts.resize(self.bins, self.global_shift);
        self.is_valid_bin.resize(self.bins, false);
        let mut max_count = 0usize;
        for i in 0..self.bins {
            if !self.sort_bins[i].is_empty() {
                self.shifts[i] = median(&mut self.sort_bins[i]);
                if max_count < self.sort_bins[i].len() {
                    self.highest_count_bin = i;
                    max_count = self.sort_bins[i].len();
                }
            }
        }

        // pwiz leaves cleanNoise() commented out.

        let (_rough_st_dev, rough_mad) = self.get_stats();
        let _ = rough_mad;

        self.smooth_bins();
        let (smoothed_st_dev, smoothed_mad) = self.get_stats();

        let percent_improvement_smoothed_mad =
            100.0 * ((self.global_mad.abs() - smoothed_mad.abs()) / self.global_mad.abs());

        self.stdev = smoothed_st_dev;
        self.mad = smoothed_mad;
        self.percent_improvement = percent_improvement_smoothed_mad;
    }

    /// pwiz `BinnedAdjustmentObject::smoothBins`.
    fn smooth_bins(&mut self) {
        let mut new_shifts = vec![self.global_shift; self.shifts.len()];
        let lowest = self.lowest_valid_bin as i64;
        let highest = self.highest_valid_bin as i64;
        let mut i = lowest;
        while i as usize <= self.highest_valid_bin {
            let iu = i as usize;
            let mut count = self.counts[iu] as i32;
            let mut sum = self.shifts[iu] * self.counts[iu] as f64;
            let mut j: i64 = 1;
            while (j < 2 || count < 100) && (j as usize) < self.shifts.len() {
                if i + j <= highest {
                    let k = (i + j) as usize;
                    count += self.counts[k] as i32;
                    sum += self.shifts[k] * self.counts[k] as f64;
                }
                if i - j > 0 && i - j >= lowest {
                    let k = (i - j) as usize;
                    count += self.counts[k] as i32;
                    sum += self.shifts[k] * self.counts[k] as f64;
                }
                j += 1;
            }
            self.is_valid_bin[iu] = true;
            new_shifts[iu] = sum / count as f64;
            i += 1;
        }
        self.shifts = new_shifts;
    }

    /// pwiz `BinnedAdjustmentObject::getStats`: (mean bin stdev, median bin MAD).
    fn get_stats(&self) -> (f64, f64) {
        let mut valid_bins = 0i32;
        let mut bin_mad = Vec::new();
        let mut bin_st_dev_sum = 0.0;
        for i in self.lowest_valid_bin..=self.highest_valid_bin {
            if !self.sort_bins[i].is_empty() {
                let mut variance_sum_bin = 0.0;
                let mut mad_worker = Vec::with_capacity(self.sort_bins[i].len());
                valid_bins += 1;
                for &j in &self.sort_bins[i] {
                    variance_sum_bin += (j - self.shifts[i]) * (j - self.shifts[i]);
                    mad_worker.push((j - self.shifts[i]).abs());
                }
                bin_st_dev_sum += (variance_sum_bin / self.sort_bins[i].len() as f64).sqrt();
                bin_mad.push(median(&mut mad_worker));
            }
        }
        let mad = median(&mut bin_mad);
        (bin_st_dev_sum / valid_bins as f64, mad)
    }

    /// pwiz `BinnedAdjustmentObject::binShift`: linear interpolation between
    /// the centres of neighbouring bins.
    fn bin_shift(&self, dependency: f64, mass: f64) -> f64 {
        let bin_size = self.bin_size;
        let use_bin = dependency / bin_size;
        // size_t useBin = dependency / binSize (truncation; negative values saturate to 0 here)
        let use_bin = if use_bin >= 0.0 { use_bin as usize } else { 0 };
        let lowest = self.lowest_valid_bin;
        let highest = self.highest_valid_bin;
        if use_bin >= lowest && use_bin <= highest {
            if dependency <= (lowest as f64 * bin_size) + bin_size / 2.0
                || dependency >= (highest as f64 * bin_size) + bin_size / 2.0
            {
                return mass * (1.0 - self.shifts[use_bin] / 1.0e6);
            }
            let bin_center = (use_bin as f64 * bin_size) + bin_size / 2.0;
            let (low_bin, high_bin) = if dependency < bin_center {
                (use_bin - 1, use_bin)
            } else if dependency > bin_center {
                (use_bin, use_bin + 1)
            } else {
                return mass * (1.0 - self.shifts[use_bin] / 1.0e6);
            };
            let low_mid = (low_bin as f64 * bin_size) + bin_size / 2.0;
            let high_mid = (high_bin as f64 * bin_size) + bin_size / 2.0;
            let range_bin = high_mid - low_mid;
            let in_range = dependency - low_mid;
            let ctc_diff = self.shifts[high_bin] - self.shifts[low_bin];
            let pct_in_range = in_range / range_bin;
            let new_shift = self.shifts[low_bin] + pct_in_range * ctc_diff;
            return mass * (1.0 - new_shift / 1.0e6);
        }
        if use_bin < lowest {
            return mass * (1.0 - self.shifts[lowest] / 1.0e6);
        }
        // use_bin > highest
        mass * (1.0 - self.shifts[highest] / 1.0e6)
    }
}
