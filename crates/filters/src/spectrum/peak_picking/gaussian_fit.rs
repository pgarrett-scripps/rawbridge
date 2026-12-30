// Not a port: rawbridge's own peak picker. Methods from published descriptions, cited below.

//! Gaussian fit peak picker (`peakPicking gaussian`, a rawbridge extension; opt-in).
//!
//! - **m/z**: the apex of the Gaussian through the highest sample of a peak and its two neighbours
//!   (Cox and Mann, Nat Biotechnol 2008, 26:1367-1372, supplementary methods). The logarithm of a
//!   Gaussian is a parabola, so three samples determine it.
//! - **Intensity**: the sum of the samples of the peak (its area on the instrument's own sampling
//!   axis), or the highest sample.
//! - **Noise floor**: a peak is kept when its highest sample is at least `snr` times the median of
//!   the nonzero samples in a 200 m/z window (median noise estimate over an m/z window, as in the
//!   OpenMS `SignalToNoiseEstimatorMedian` documentation).
//!
//! Peaks are separated at zero samples, at missing samples (readers leave out runs of zeros) and at
//! the lowest sample between two maxima. Two maxima merge when that lowest sample is above
//! `valley` times the lower maximum.

use super::PeakDetector;

/// Default `snr`: no noise floor. Selected with the other defaults on one TripleTOF 6600 file, where
/// every higher value lost PSMs (docs/differences/filters-peakpicking.md).
pub(super) const DEFAULT_SNR: f64 = 0.0;
/// Default `valley`: maxima never merge.
pub(super) const DEFAULT_VALLEY: f64 = 1.0;
/// Width of an m/z block sharing one noise estimate.
const NOISE_STEP: f64 = 50.0;
/// The noise window reaches this far beyond the block on both sides (200 m/z in all).
const NOISE_MARGIN: f64 = 75.0;
/// Below this many nonzero samples in the window, the whole scan's median is used.
const NOISE_MIN_SAMPLES: usize = 10;
/// An interval longer than this times the local sample spacing has samples missing in it.
const GAP_FACTOR: f64 = 1.5;
/// Intervals on each side that give the local sample spacing.
const GAP_NEIGHBOURS: usize = 4;

/// What the picked peak's intensity is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PeakIntensity {
    /// Sum of the profile samples of the peak.
    Area,
    /// Highest profile sample of the peak.
    #[default]
    Apex,
}

/// Gaussian fit peak picker. See the module documentation for the method.
#[derive(Clone, Debug)]
pub struct GaussianFitPeakDetector {
    snr: f64,
    valley: f64,
    intensity: PeakIntensity,
}

/// `snr` 0 (no noise floor), `valley` 1 (no merging), apex intensities.
impl Default for GaussianFitPeakDetector {
    fn default() -> Self {
        GaussianFitPeakDetector {
            snr: DEFAULT_SNR,
            valley: DEFAULT_VALLEY,
            intensity: PeakIntensity::default(),
        }
    }
}

impl GaussianFitPeakDetector {
    /// `snr`: minimum ratio of a peak's highest sample to the noise, finite and at least 0 (0 keeps
    /// every peak). `valley`: in (0, 1]; 1 never merges two maxima.
    pub fn new(snr: f64, valley: f64, intensity: PeakIntensity) -> Result<Self, String> {
        if !(snr.is_finite() && snr >= 0.0) {
            return Err("snr must be a finite number greater than or equal to zero.".into());
        }
        if !(valley > 0.0 && valley <= 1.0) {
            return Err("valley must be greater than 0 and at most 1.".into());
        }
        Ok(GaussianFitPeakDetector {
            snr,
            valley,
            intensity,
        })
    }

    /// Picks one stretch of strictly ascending m/z.
    /// Calls `peak(m/z, intensity, index of its highest sample)` for each.
    fn detect_ascending(&self, x: &[f64], y: &[f64], mut peak: impl FnMut(f64, f64, usize)) {
        let mut noise = (self.snr > 0.0).then(|| Noise::new(x, y));
        let mut peaks: Vec<Peak> = Vec::new();
        let mut start = 0;
        while start < y.len() {
            if y[start] <= 0.0 {
                start += 1;
                continue;
            }
            let mut end = start + 1;
            while end < y.len() && y[end] > 0.0 && !samples_missing(x, end) {
                end += 1;
            }
            self.split(y, start, end, &mut peaks);
            for p in &peaks {
                let apex = y[p.first];
                if noise
                    .as_mut()
                    .is_some_and(|n| apex < self.snr * n.at(x[p.first]))
                {
                    continue;
                }
                let intensity = match self.intensity {
                    PeakIntensity::Apex => apex,
                    PeakIntensity::Area => area(y, start, end, p),
                };
                peak(apex_mz(x, y, start, end, p), intensity, p.first);
            }
            start = end;
        }
    }

    /// The peaks of the nonzero samples `start..end`, in m/z order.
    fn split(&self, y: &[f64], start: usize, end: usize, peaks: &mut Vec<Peak>) {
        peaks.clear();
        let mut lowest = start; // lowest sample since the last maximum
        let mut i = start;
        while i < end {
            let first = i;
            while i + 1 < end && y[i + 1] == y[first] {
                i += 1;
            }
            let last = i;
            i += 1;
            if y[first] < y[lowest] {
                lowest = first;
            }
            let rises = first == start || y[first - 1] < y[first];
            let falls = last + 1 == end || y[last + 1] < y[last];
            if !(rises && falls) {
                continue;
            }
            let mut new = Peak {
                left: lowest,
                right: end - 1,
                first,
                last,
            };
            let mut keep = true;
            while let Some(prev) = peaks.last_mut() {
                let lower = y[prev.first].min(y[new.first]);
                if y[new.left] <= self.valley * lower {
                    prev.right = new.left;
                    break;
                }
                if y[prev.first] >= y[new.first] {
                    keep = false;
                    break;
                }
                // the higher maximum takes over; its valley to the peak before is the lower of the two
                if y[prev.left] <= y[new.left] {
                    new.left = prev.left;
                }
                peaks.pop();
            }
            if peaks.is_empty() {
                new.left = start;
            }
            if keep {
                peaks.push(new);
                lowest = last;
            } else if let Some(prev) = peaks.last_mut() {
                // the next valley is measured from the maximum that was kept
                prev.right = end - 1;
                lowest = new.left;
            }
        }
    }
}

/// Sample indices of a peak: `left..=right` its extent (a valley sample belongs to both
/// neighbours), `first..=last` its highest samples (several when they are equal).
#[derive(Clone, Copy, Debug)]
struct Peak {
    left: usize,
    right: usize,
    first: usize,
    last: usize,
}

/// Whether samples are missing between `x[i - 1]` and `x[i]`, judged by the lower quartile of the
/// intervals nearby. Not by the smallest one: where two stored profile chunks meet, one interval can
/// be much shorter than the sample spacing.
fn samples_missing(x: &[f64], i: usize) -> bool {
    let from = i.saturating_sub(GAP_NEIGHBOURS).max(1);
    let to = (i + GAP_NEIGHBOURS).min(x.len() - 1);
    let mut intervals = [0.0; 2 * GAP_NEIGHBOURS + 1];
    let n = to - from + 1;
    for (interval, k) in intervals.iter_mut().zip(from..=to) {
        *interval = x[k] - x[k - 1];
    }
    let quartile = *intervals[..n]
        .select_nth_unstable_by((n - 1) / 4, f64::total_cmp)
        .1;
    x[i] - x[i - 1] > GAP_FACTOR * quartile
}

/// Sum of the samples; a sample shared with the neighbouring peak counts half.
fn area(y: &[f64], start: usize, end: usize, p: &Peak) -> f64 {
    let mut sum: f64 = y[p.left..=p.right].iter().sum();
    if p.left > start {
        sum -= y[p.left] / 2.0;
    }
    if p.right + 1 < end {
        sum -= y[p.right] / 2.0;
    }
    sum
}

/// Apex of the Gaussian through the highest sample and its neighbours. Without a nonzero neighbour
/// on both sides: the intensity-weighted mean of the samples there are.
fn apex_mz(x: &[f64], y: &[f64], start: usize, end: usize, p: &Peak) -> f64 {
    let i = p.first;
    if p.last - p.first > 1 {
        return x[p.first] + (x[p.last] - x[p.first]) / 2.0; // flat top (saturated detector)
    }
    let left = (i > start).then(|| (x[i - 1] - x[i], y[i - 1] / y[i]));
    let right = (i + 1 < end).then(|| (x[i + 1] - x[i], y[i + 1] / y[i]));
    let offset = match (left, right) {
        (Some((u1, r1)), Some((u2, r2))) => {
            let (s1, s2) = (r1.ln() / u1, r2.ln() / u2);
            let a = (s2 - s1) / (u2 - u1);
            let b = s1 - a * u1;
            -b / (2.0 * a)
        }
        (Some((u, r)), None) | (None, Some((u, r))) => u * r / (1.0 + r),
        (None, None) => 0.0,
    };
    // finite unless a ratio underflowed to 0
    if offset.is_finite() {
        x[i] + offset
    } else {
        x[i]
    }
}

/// Median of the nonzero samples around an m/z.
struct Noise<'a> {
    x: &'a [f64],
    y: &'a [f64],
    scratch: Vec<f64>,
    /// Median of the whole stretch, computed when first needed.
    overall: Option<f64>,
    /// Block of the last answer and the answer.
    last: Option<(f64, f64)>,
}

impl<'a> Noise<'a> {
    fn new(x: &'a [f64], y: &'a [f64]) -> Self {
        Noise {
            x,
            y,
            scratch: Vec::new(),
            overall: None,
            last: None,
        }
    }

    fn at(&mut self, mz: f64) -> f64 {
        let block = (mz / NOISE_STEP).floor();
        if let Some((b, noise)) = self.last
            && b == block
        {
            return noise;
        }
        let low = block * NOISE_STEP - NOISE_MARGIN;
        let high = (block + 1.0) * NOISE_STEP + NOISE_MARGIN;
        let from = self.x.partition_point(|&v| v < low);
        let to = self.x.partition_point(|&v| v < high);
        let noise = match self.median(from, to, NOISE_MIN_SAMPLES) {
            Some(m) => m,
            None => match self.overall {
                Some(m) => m,
                None => {
                    let m = self.median(0, self.y.len(), 1).unwrap_or(0.0);
                    self.overall = Some(m);
                    m
                }
            },
        };
        self.last = Some((block, noise));
        noise
    }

    /// Median (the lower one for an even count) of the nonzero samples of `from..to`, or `None`
    /// with fewer than `min` of them.
    fn median(&mut self, from: usize, to: usize, min: usize) -> Option<f64> {
        self.scratch.clear();
        self.scratch
            .extend(self.y[from..to].iter().copied().filter(|&v| v > 0.0));
        if self.scratch.len() < min {
            return None;
        }
        let mid = (self.scratch.len() - 1) / 2;
        Some(*self.scratch.select_nth_unstable_by(mid, f64::total_cmp).1)
    }
}

impl PeakDetector for GaussianFitPeakDetector {
    fn detect(
        &self,
        x: &[f64],
        y: &[f64],
        x_peak_values: &mut Vec<f64>,
        y_peak_values: &mut Vec<f64>,
    ) -> Result<(), String> {
        self.pick(x, y, |mz, intensity, _| {
            x_peak_values.push(mz);
            y_peak_values.push(intensity);
        })
    }

    fn detect_samples(
        &self,
        x: &[f64],
        y: &[f64],
        x_peak_values: &mut Vec<f64>,
        y_peak_values: &mut Vec<f64>,
        samples: &mut Vec<usize>,
    ) -> Option<Result<(), String>> {
        Some(self.pick(x, y, |mz, intensity, sample| {
            x_peak_values.push(mz);
            y_peak_values.push(intensity);
            samples.push(sample);
        }))
    }

    fn picks_mobility_scans_apart(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "Gaussian fit peak picker"
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        vec![
            ("snr", self.snr.to_string()),
            ("valley", self.valley.to_string()),
            (
                "intensity",
                match self.intensity {
                    PeakIntensity::Area => "area",
                    PeakIntensity::Apex => "apex",
                }
                .into(),
            ),
        ]
    }
}

impl GaussianFitPeakDetector {
    /// Calls `peak(m/z, intensity, index of its highest sample)` for every peak.
    fn pick(
        &self,
        x: &[f64],
        y: &[f64],
        mut peak: impl FnMut(f64, f64, usize),
    ) -> Result<(), String> {
        if x.len() != y.len() {
            return Err(
                "[GaussianFitPeakDetector::detect()] x and y arrays must be the same size".into(),
            );
        }
        if x.iter().chain(y).any(|v| !v.is_finite()) {
            return Err(
                "[GaussianFitPeakDetector::detect()] m/z or intensity value is not a finite number"
                    .into(),
            );
        }
        // m/z starts again where several scans are combined into one spectrum (ion mobility)
        let mut start = 0;
        for end in 1..=x.len() {
            if end == x.len() || x[end] <= x[end - 1] {
                self.detect_ascending(&x[start..end], &y[start..end], |mz, intensity, sample| {
                    peak(mz, intensity, start + sample);
                });
                start = end;
            }
        }
        Ok(())
    }
}
