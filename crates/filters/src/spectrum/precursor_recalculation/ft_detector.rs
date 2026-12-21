// Ported from ProteoWizard pwiz/analysis/peakdetect/PeakFamilyDetectorFT.cpp,
// pwiz/analysis/frequency/PeakDetectorMatchedFilter.cpp, TruncatedLorentzian.cpp,
// pwiz/utility/math/MatchedFilter.hpp, pwiz/data/misc/CalibrationParameters.hpp,
// FrequencyData.cpp and PeakData.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! msPrefix's FT peak family detector: the m/z window is converted to the
//! frequency domain, correlated with a truncated Lorentzian, and each
//! correlation peak is scored against averagine isotope envelopes for charge
//! 1..6 and 0..5 missing neutrons.
//!
//! The intensities given to the detector are real, so pwiz's complex
//! samples, filters and dot products have zero imaginary parts; they are kept
//! as `f64` (`norm` is the square, `abs` the absolute value, exactly as for a
//! complex with zero imaginary part). Only the kernel is genuinely complex.

use super::chemistry::{IsotopeEnvelopeEstimator, ion_mz, ion_neutral_mass};
use super::math::{Complex, lower_bound, msvc_f64_to_i32, msvc_round};
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::MZIntensityPair;
use rawbridge_msdata::model::lexical::format_g;
use std::f64::consts::PI;

/// Detector failure.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetectError {
    /// pwiz throws a `std::exception`; `SpectrumList_PrecursorRecalculator`
    /// catches it, prints it and keeps the original spectrum.
    Runtime(String),
    /// pwiz has undefined behaviour here (reads past a vector); the
    /// conversion fails instead of guessing (fail closed).
    Unsupported(String),
}

impl From<String> for DetectError {
    fn from(m: String) -> Self {
        DetectError::Runtime(m)
    }
}

impl From<&str> for DetectError {
    fn from(m: &str) -> Self {
        DetectError::Runtime(m.to_string())
    }
}

/// Detector result.
pub(crate) type DetectResult<T> = Result<T, DetectError>;

/// pwiz `CalibrationParameters::InstrumentModel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstrumentModel {
    Ft,
    Orbitrap,
}

/// pwiz `data::CalibrationParameters`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CalibrationParameters {
    pub a: f64,
    pub b: f64,
    pub instrument_model: InstrumentModel,
}

impl CalibrationParameters {
    /// pwiz `CalibrationParameters::thermo_FT()`.
    pub(crate) fn thermo_ft() -> Self {
        CalibrationParameters {
            a: 1.075e8,
            b: -3.455e8,
            instrument_model: InstrumentModel::Ft,
        }
    }

    /// pwiz `CalibrationParameters::thermo_Orbitrap()`.
    pub(crate) fn thermo_orbitrap() -> Self {
        CalibrationParameters {
            a: 4.753e10,
            b: 0.0,
            instrument_model: InstrumentModel::Orbitrap,
        }
    }

    /// pwiz `CalibrationParameters::mz(frequency)`.
    pub(crate) fn mz(&self, frequency: f64) -> DetectResult<f64> {
        if frequency == 0.0 {
            return Err("[CalibrationParameters::mz()] Division by zero.\n".into());
        }
        Ok(match self.instrument_model {
            InstrumentModel::Orbitrap => self.a / (frequency * frequency),
            InstrumentModel::Ft => self.a / frequency + self.b / (frequency * frequency),
        })
    }

    /// pwiz `CalibrationParameters::frequency(mz)`.
    pub(crate) fn frequency(&self, mz: f64) -> DetectResult<f64> {
        if mz == 0.0 {
            return Err("[CalibrationParameters::frequency()] Division by zero.\n".into());
        }
        Ok(match self.instrument_model {
            InstrumentModel::Orbitrap => (self.a / mz).sqrt(),
            InstrumentModel::Ft => {
                (self.a + (self.a * self.a + 4.0 * self.b * mz).sqrt()) / (2.0 * mz)
            }
        })
    }
}

/// A frequency-domain sample (pwiz `FrequencyDatum` with a real ordinate).
#[derive(Clone, Copy, Debug, PartialEq)]
struct FrequencyDatum {
    x: f64,
    y: f64,
}

/// pwiz `data::FrequencyData` (the parts the detector uses).
struct FrequencyData {
    data: Vec<FrequencyDatum>,
    calibration_parameters: CalibrationParameters,
    observation_duration: f64,
    noise_floor: f64,
    mean: f64,
    variance: f64,
}

impl FrequencyData {
    /// pwiz `FrequencyData::Impl::analyze()` (the noise floor it computes is
    /// overwritten by the caller, so it is not computed here).
    fn analyze(&mut self) {
        let mut sum = 0.0;
        let mut sum_squares = 0.0;
        for d in &self.data {
            let value = d.y.abs();
            sum += value;
            sum_squares += value * value;
        }
        let n = self.data.len() as f64;
        self.mean = sum / n;
        let mean_square = sum_squares / n;
        self.variance = mean_square - self.mean * self.mean;
    }

    /// pwiz `FrequencyData::cutoffNoiseFloor()`.
    fn cutoff_noise_floor(&self) -> f64 {
        let mut cutoff = self.mean + self.variance.sqrt();
        cutoff *= cutoff;
        let mut count = 0i32;
        let mut sum = 0.0;
        let mut sum_squares = 0.0;
        for d in &self.data {
            if d.y * d.y < cutoff {
                let value = d.y.abs();
                sum += value;
                sum_squares += value * value;
                count += 1;
            }
        }
        let mean = sum / count as f64;
        let mean_square = sum_squares / count as f64;
        let variance = mean_square - mean * mean;
        mean + variance.sqrt()
    }

    /// pwiz `FrequencyData::observationDurationEstimatedFromData()`.
    fn observation_duration_estimated_from_data(&self) -> f64 {
        let mut sum = 0.0;
        let mut count = 0.0;
        let mut sum_all = 0.0;
        let mut count_all = 0.0;
        if self.data.is_empty() {
            return 0.0;
        }
        for w in self.data.windows(2) {
            let difference = w[1].x - w[0].x;
            if w[1].y * w[1].y > 0.0 && w[0].y * w[0].y > 0.0 {
                count += 1.0;
                sum += difference;
            }
            count_all += 1.0;
            sum_all += difference;
        }
        if sum > 0.0 {
            count / sum
        } else if sum_all > 0.0 {
            count_all / sum_all
        } else {
            0.0
        }
    }

    /// pwiz `FrequencyData::findNearest(frequency)`.
    fn find_nearest(&self, frequency: f64) -> &FrequencyDatum {
        let above = lower_bound(&self.data, |d| d.x < frequency);
        if above == 0 {
            return &self.data[0];
        }
        if above == self.data.len() {
            return &self.data[above - 1];
        }
        let below = above - 1;
        if (self.data[above].x - frequency).abs() < (self.data[below].x - frequency).abs() {
            &self.data[above]
        } else {
            &self.data[below]
        }
    }
}

/// pwiz `MatchedFilter::SampledData` (domain and evenly spaced samples).
struct SampledData<T> {
    domain: (f64, f64),
    samples: Vec<T>,
}

impl<T> SampledData<T> {
    fn domain_width(&self) -> f64 {
        self.domain.1 - self.domain.0
    }

    /// pwiz `dx()`: `samples.size()-1` is a `size_t`.
    fn dx(&self) -> f64 {
        if self.samples.is_empty() {
            0.0
        } else {
            self.domain_width() / (self.samples.len() - 1) as f64
        }
    }

    /// pwiz `sampleIndex(x)`.
    fn sample_index(&self, x: f64) -> usize {
        let sample_count = self.samples.len();
        let mut result = msvc_f64_to_i32(msvc_round(
            (sample_count.wrapping_sub(1)) as f64 * (x - self.domain.0) / self.domain_width(),
        ));
        if result < 0 {
            result = 0;
        }
        let last = sample_count.wrapping_sub(1) as i32;
        if result > last {
            result = last;
        }
        result as usize
    }

    fn sample(&self, x: f64) -> &T {
        &self.samples[self.sample_index(x)]
    }
}

/// pwiz `MatchedFilter::Correlation` with a real dot product.
#[derive(Clone, Copy, Debug, Default)]
struct Correlation {
    dot: f64,
    tan2angle: f64,
}

/// pwiz `detail::TruncatedLorentzianKernel(T, computeMagnitude=true)`:
/// `|L(f)|` with `alpha = 1`, `tau = T`, `f0 = 0`.
fn truncated_lorentzian_magnitude(t: f64, frequency: f64) -> f64 {
    let tau = t;
    let f0 = 0.0;
    // x_ = 1/tau_ + 2*pi_*i_*(f_-f0_)
    let two_pi_i = Complex::new(2.0 * PI, 0.0).mul(Complex::new(0.0, 1.0));
    let t1 = two_pi_i.scale(frequency - f0);
    let x = Complex::new(1.0 / tau + t1.re, 0.0 + t1.im);
    // L_ = (1.-exp(-x_*T_))/x_
    let e = Complex::new(-x.re, -x.im).scale(t).exp();
    let numerator = Complex::new(1.0 - e.re, 0.0 - e.im);
    let l = numerator.div(x);
    // value = alpha_ * L_
    let alpha = Complex::new(1.0, 0.0).mul(Complex::new(1.0, 0.0));
    alpha.mul(l).abs()
}

/// pwiz `MatchedFilter::computeCorrelationData(data, kernel, sampleRadius, subsampleFactor)`.
fn compute_correlation_data(
    data: &SampledData<f64>,
    t: f64,
    sample_radius: usize,
    subsample_factor: usize,
) -> DetectResult<SampledData<Correlation>> {
    let mut result = SampledData {
        domain: data.domain,
        samples: Vec::new(),
    };
    if data.samples.is_empty() {
        return Ok(result);
    }
    // pwiz iterates `itData = begin + sampleRadius` while `itData + sampleRadius != end`.
    // For fewer than 2*sampleRadius samples the iterator starts past that end
    // condition and never meets it: msconvert loops forever (after reading
    // past the sample vector). Exactly 2*sampleRadius samples give no iteration.
    let n = data.samples.len();
    if n < 2 * sample_radius {
        return Err(DetectError::Unsupported(format!(
            "{n} frequency samples in the precursor window (pwiz never terminates for fewer than {})",
            2 * sample_radius
        )));
    }
    result.samples = vec![Correlation::default(); (n - 1) * subsample_factor + 1];

    // createFilters
    let dx = data.dx();
    let mut filters: Vec<Vec<f64>> = Vec::new();
    for i in 0..subsample_factor {
        let shift = dx * i as f64 / subsample_factor as f64;
        let mut filter = Vec::new();
        let r = sample_radius as i32;
        for j in -r..=r {
            filter.push(truncated_lorentzian_magnitude(t, j as f64 * dx - shift));
        }
        filters.push(filter);
    }
    for filter in &mut filters {
        let mut normalization = 0.0;
        for v in filter.iter() {
            normalization += v * v;
        }
        normalization = normalization.sqrt();
        for v in filter.iter_mut() {
            *v /= normalization;
        }
    }

    let mut sample_index = sample_radius;
    let mut it = sample_radius;
    while it + sample_radius != n {
        for (filter_index, filter) in filters.iter().enumerate() {
            let index = sample_index * filters.len() + filter_index;
            if index >= result.samples.len() {
                break;
            }
            // computeCorrelation
            let mut dot = 0.0;
            let mut norm_data = 0.0;
            for (s, f) in data.samples[it - sample_radius..it + sample_radius + 1]
                .iter()
                .zip(filter)
            {
                dot += s * f;
                norm_data += s * s;
            }
            let norm_dot = dot * dot;
            let e2 = f64::max(norm_data - norm_dot, 0.0);
            let tan2angle = if norm_dot > 0.0 {
                e2 / norm_dot
            } else {
                f64::INFINITY
            };
            result.samples[index] = Correlation { dot, tan2angle };
        }
        it += 1;
        sample_index += 1;
    }
    Ok(result)
}

/// pwiz `data::peakdata::Peak` (the fields msPrefix fills and reads).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Peak {
    pub mz: f64,
    pub intensity: f64,
}

/// pwiz `data::peakdata::PeakFamily`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PeakFamily {
    pub mz_monoisotopic: f64,
    pub charge: i32,
    pub score: f64,
    pub peaks: Vec<Peak>,
}

/// pwiz `PeakDetectorMatchedFilter::Score`.
#[derive(Clone, Debug, Default)]
struct Score {
    frequency: f64,
    charge: i32,
    neutron_count: i32,
    value: f64,
    monoisotopic_frequency: f64,
    monoisotopic_intensity: f64,
    peak_count: i32,
    peaks: Vec<Peak>,
}

/// `PeakFamilyDetectorFT`'s `getPeakDetectorConfiguration()`.
const FILTER_MATCH_RATE: usize = 4;
const FILTER_SAMPLE_RADIUS: usize = 2;
const PEAK_THRESHOLD_FACTOR: f64 = 4.0;
const PEAK_MAX_CORRELATION_ANGLE: f64 = 30.0;
const ISOTOPE_THRESHOLD_FACTOR: f64 = 4.0;
const MONOISOTOPIC_PEAK_THRESHOLD_FACTOR: f64 = 1.5;
const ISOTOPE_MAX_CHARGE_STATE: i32 = 6;
const ISOTOPE_MAX_NEUTRON_COUNT: i32 = 5;
const COLLAPSE_RADIUS: f64 = 15.0;

/// pwiz `PeakDetectorMatchedFilter.cpp` anonymous `neutronMass_`.
const NEUTRON_MASS: f64 = 1.008665;

/// pwiz `PeakFamilyDetectorFT` (no log, no `secret_config.txt`).
pub(crate) struct PeakFamilyDetectorFt {
    cp: CalibrationParameters,
    estimator: IsotopeEnvelopeEstimator,
}

impl PeakFamilyDetectorFt {
    /// pwiz `PeakFamilyDetectorFT(config)`.
    pub(crate) fn new(cp: CalibrationParameters) -> DetectResult<Self> {
        Ok(PeakFamilyDetectorFt {
            cp,
            estimator: IsotopeEnvelopeEstimator::for_peak_family_detector_ft()?,
        })
    }

    /// pwiz `PeakFamilyDetectorFT::detect(begin, end, result)`.
    pub(crate) fn detect(&self, data: &[MZIntensityPair]) -> DetectResult<Vec<PeakFamily>> {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        let fd = self.create_frequency_data(data)?;
        if fd.data.is_empty() {
            return Err("[PeakFamilyDetectorFT::NoDataException]".into());
        }
        self.find_peaks(&fd)
    }

    /// pwiz `PeakFamilyDetectorFT::Impl::createFrequencyData`.
    fn create_frequency_data(&self, data: &[MZIntensityPair]) -> DetectResult<FrequencyData> {
        let mut fd = FrequencyData {
            data: Vec::with_capacity(data.len()),
            calibration_parameters: self.cp,
            observation_duration: 0.0,
            noise_floor: 0.0,
            mean: 0.0,
            variance: 0.0,
        };
        for p in data.iter().rev() {
            fd.data.push(FrequencyDatum {
                x: self.cp.frequency(p.mz)?,
                y: p.intensity,
            });
        }
        fd.observation_duration = fd.observation_duration_estimated_from_data();
        fd.analyze();
        fd.noise_floor = fd.cutoff_noise_floor();
        Ok(fd)
    }

    /// pwiz `PeakDetectorMatchedFilterImpl::findPeaks(fd, result, scores)`.
    fn find_peaks(&self, fd: &FrequencyData) -> DetectResult<Vec<PeakFamily>> {
        let sampled_data = create_sampled_data(fd)?;
        let correlation_data = compute_correlation_data(
            &sampled_data,
            fd.observation_duration,
            FILTER_SAMPLE_RADIUS,
            FILTER_MATCH_RATE,
        )?;

        if fd.noise_floor == 0.0 {
            eprintln!("[PeakDetectorMatchedFilter::findPeaks()] Warning: noise floor == 0.");
            return Ok(Vec::new());
        }

        let min_magnitude = fd.noise_floor * PEAK_THRESHOLD_FACTOR;
        let peaks = find_peaks_aux(&correlation_data, min_magnitude, PEAK_MAX_CORRELATION_ANGLE)?;

        let mut good_scores = Vec::new();
        for &frequency in &peaks {
            self.analyze_peak(frequency, fd, &correlation_data, &mut good_scores)?;
        }

        // sort(goodScores, hasLowerMonoisotopicFrequency) with MSVC's tie order
        let mut order: Vec<usize> = (0..good_scores.len()).collect();
        msvc_sort(&mut order, &mut |&a, &b| {
            good_scores[a].monoisotopic_frequency < good_scores[b].monoisotopic_frequency
        });
        let sorted: Vec<Score> = order.iter().map(|&i| good_scores[i].clone()).collect();

        let mut scores = collapse_scores(&sorted);
        for s in &mut scores {
            s.value /= fd.noise_floor;
        }

        Ok(scores
            .iter()
            .rev()
            .map(|score| PeakFamily {
                charge: score.charge,
                peaks: score.peaks.clone(),
                mz_monoisotopic: score.peaks.first().map_or(0.0, |p| p.mz),
                score: score.value,
            })
            .collect())
    }

    /// pwiz `PeakDetectorMatchedFilterImpl::analyzePeak`.
    fn analyze_peak(
        &self,
        frequency: f64,
        fd: &FrequencyData,
        correlation_data: &SampledData<Correlation>,
        good_scores: &mut Vec<Score>,
    ) -> DetectResult<()> {
        let mut best = Score::default();
        for charge in 1..=ISOTOPE_MAX_CHARGE_STATE {
            for neutron_count in 0..=ISOTOPE_MAX_NEUTRON_COUNT {
                let mut current = Score {
                    frequency,
                    charge,
                    neutron_count,
                    ..Score::default()
                };
                self.calculate_score(&mut current, fd, correlation_data)?;
                if current.value > best.value
                    || (current.value > best.value * 0.9
                        && current.charge > best.charge
                        && current.peak_count > best.peak_count)
                {
                    best = current;
                }
            }
        }
        let score_threshold = fd.noise_floor * ISOTOPE_THRESHOLD_FACTOR;
        let monoisotopic_threshold = fd.noise_floor * MONOISOTOPIC_PEAK_THRESHOLD_FACTOR;
        if best.value >= score_threshold
            && best.monoisotopic_intensity.abs() >= monoisotopic_threshold
        {
            if best.peak_count == 1 {
                best.charge = 0; // we don't actually know the charge state if there's only one peak
            }
            good_scores.push(best);
        }
        Ok(())
    }

    /// pwiz `PeakDetectorMatchedFilterImpl::calculateScore`.
    fn calculate_score(
        &self,
        score: &mut Score,
        fd: &FrequencyData,
        correlation_data: &SampledData<Correlation>,
    ) -> DetectResult<()> {
        let cp = &fd.calibration_parameters;
        let mz = cp.mz(score.frequency)?;
        let neutral_mass = ion_neutral_mass(mz, score.charge);
        if mz > 10000.0 {
            return Ok(());
        }
        let monoisotopic_mass_estimate = neutral_mass - score.neutron_count as f64 * NEUTRON_MASS;
        let envelope = self
            .estimator
            .isotope_envelope(monoisotopic_mass_estimate)?;

        let mut delta = score.neutron_count as f64 * NEUTRON_MASS; // rough estimate
        if (score.neutron_count as usize) < envelope.len() {
            delta = envelope[score.neutron_count as usize].mass;
        } else if envelope.len() >= 2 {
            delta = (envelope[1].mass - envelope[0].mass) * score.neutron_count as f64;
        }
        let monoisotopic_mass = neutral_mass - delta;

        for (n, ma) in envelope.iter().enumerate() {
            let filter_mass = monoisotopic_mass + ma.mass;
            let filter_mz = ion_mz(filter_mass, score.charge);
            let filter_frequency = cp.frequency(filter_mz)?;
            let correlation = correlation_data.sample(filter_frequency).dot.abs();
            let contribution = correlation * ma.abundance;
            score.value += contribution;
            const CONTRIBUTION_THRESHOLD: f64 = 1.0;
            if contribution >= CONTRIBUTION_THRESHOLD && score.peak_count as usize == n {
                score.peak_count += 1; // consecutive peak count
            }
            let intensity = fd.find_nearest(filter_frequency).y; // no interpolation
            score.peaks.push(Peak {
                mz: filter_mz,
                intensity: intensity.abs(),
            });
            if n == 0 {
                score.monoisotopic_frequency = filter_frequency;
                score.monoisotopic_intensity = intensity;
            }
        }
        Ok(())
    }
}

/// pwiz anonymous `calculateFrequencyStep`.
fn calculate_frequency_step(fd: &FrequencyData) -> DetectResult<f64> {
    let mut first = 0.0;
    let mut sum = 0.0;
    let mut count = 0i32;
    for w in fd.data.windows(2) {
        if w[1].y == 0.0 {
            continue; // don't step in the holes
        }
        let step = w[1].x - w[0].x;
        if first == 0.0 {
            first = step;
        }
        sum += step;
        count += 1;
    }
    if count == 0 {
        return Err(
            "[PeakDetectorMatchedFilter::calculateFrequencyStep()] Don't know what to do.".into(),
        );
    }
    let mean = sum / count as f64;
    let close_enough = (first - mean).abs() < 0.03; // false for NaN
    if !close_enough {
        eprintln!("first: {}", format_g(first, 6));
        eprintln!("mean: {}", format_g(mean, 6));
        return Err("[PeakDetectorMatchedFilter::calculateFrequencyStep()] I am insane!".into());
    }
    Ok(mean)
}

/// Largest sample grid allocated; pwiz's allocation would fail (and be
/// caught) somewhere above this on a typical machine, which cannot be
/// reproduced exactly.
const MAX_SAMPLE_COUNT: i32 = 1 << 26;

/// pwiz anonymous `createSampledData`.
fn create_sampled_data(fd: &FrequencyData) -> DetectResult<SampledData<f64>> {
    let (Some(front), Some(back)) = (fd.data.first(), fd.data.last()) else {
        return Err("[PeakDetectorMatchedFilter::createSampledData()] fd empty.".into());
    };
    let mut result = SampledData {
        domain: (front.x, back.x),
        samples: Vec::new(),
    };
    let step = calculate_frequency_step(fd)?;
    let sample_count = msvc_f64_to_i32(msvc_round(result.domain_width() / step)) + 1;
    if sample_count < 0 {
        // vector::resize(size_t(negative)) throws length_error on MSVC
        return Err("vector too long".into());
    }
    if sample_count > MAX_SAMPLE_COUNT {
        return Err(DetectError::Unsupported(format!(
            "{sample_count} frequency samples in the precursor window (allocation size not reproducible)"
        )));
    }
    result.samples = vec![0.0; sample_count as usize];
    let mut from = 0usize;
    for index in 0..sample_count as usize {
        if from == fd.data.len() {
            break;
        }
        let f = result.domain.0 + step * index as f64;
        if (f - fd.data[from].x).abs() < step * 0.55 {
            result.samples[index] = fd.data[from].y; // not a hole
            from += 1;
        } else {
            result.samples[index] = 0.0;
        }
    }
    Ok(result)
}

/// pwiz anonymous `findPeaksAux`.
fn find_peaks_aux(
    correlation_data: &SampledData<Correlation>,
    min_magnitude: f64,
    max_angle: f64,
) -> DetectResult<Vec<f64>> {
    let samples = &correlation_data.samples;
    if samples.is_empty() {
        return Err("[PeakDetectorMatchedFilter::findPeaksAux()] No correlations.".into());
    }
    if samples.len() < 2 {
        return Err(DetectError::Unsupported(
            "one correlation sample (pwiz reads past the correlation vector)".into(),
        ));
    }
    let min_norm = min_magnitude * min_magnitude;
    let max_tan2_angle = (max_angle * PI / 180.0).tan().powf(2.0);
    let mut result = Vec::new();
    for index in 1..samples.len() - 1 {
        let it = &samples[index];
        let norm = it.dot * it.dot;
        if norm >= min_norm
            && it.tan2angle <= max_tan2_angle
            && norm > samples[index - 1].dot * samples[index - 1].dot
            && norm > samples[index + 1].dot * samples[index + 1].dot
        {
            result.push(correlation_data.domain.0 + correlation_data.dx() * index as f64);
        }
    }
    Ok(result)
}

/// pwiz `PeakDetectorMatchedFilterImpl::collapseScores`.
fn collapse_scores(scores: &[Score]) -> Vec<Score> {
    let mut result: Vec<Score> = Vec::new();
    for it in scores {
        match result.last_mut() {
            Some(last)
                if (it.monoisotopic_frequency - last.monoisotopic_frequency).abs()
                    < COLLAPSE_RADIUS =>
            {
                if it.value > last.value {
                    *last = it.clone();
                }
            }
            _ => result.push(it.clone()),
        }
    }
    result
}
