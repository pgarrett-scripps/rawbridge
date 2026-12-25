// Whether a BAF file confirms its own decoding, for writers no msconvert output was compared with.

//! A BAF file stores numbers a wrong decode does not reproduce. The thresholds were fixed on 39
//! public Q-TOF and timsTOF runs that equal msconvert's output, of 13 writer versions
//! (docs/differences/reader-bruker-baf.md, "Writers that are not listed"):
//!
//! - the first and last sample of each spectrum's scan range are its scan range in m/z;
//! - the maximum and sum of the lines are the base peak and TIC of the summary table;
//! - the lines lie on the profile.

use rawbridge_bruker::baf::baf::spectrum::LineBlock;

/// Largest relative difference of a scan range bound (known runs: 1.1e-6).
const RANGE: f64 = 2e-6;
/// Largest relative difference of base peak and TIC (known runs: 6e-6).
const TOTALS: f64 = 1e-5;
/// Largest median deviation of the lines from the profile in a third of a spectrum (no spectrum of
/// the known runs is above it).
const PROFILE: f64 = 0.5;
/// Lines needed for a median.
const MIN_LINES: usize = 5;
/// Largest median distance, in samples, of the lines from the profile maximum next to them (known
/// runs: 0.39; profiles shifted by one sample: at least 0.61).
const OFFSET: f64 = 0.5;
/// Spectra needed for that median: a correct run of one spectrum has 0.85.
const MIN_SPECTRA: usize = 20;

fn close(a: f64, b: f64, limit: f64) -> bool {
    (a - b).abs() <= limit * b.abs().max(1.0)
}

fn median(v: &mut [f64]) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The checks of one run.
#[derive(Default)]
pub(crate) struct SelfCheck {
    /// Spectra with a profile.
    profiles: usize,
    /// Those with enough lines to compare.
    compared: usize,
    /// Median distance of the lines from the profile maxima, per spectrum.
    offsets: Vec<f64>,
}

impl SelfCheck {
    /// `bounds`: the m/z of the first and last sample of the scan range by the spectrum's stored
    /// calibration; `window`: the scan range the acquisition was set to.
    pub(crate) fn range(bounds: (f64, f64), window: Option<[f64; 2]>) -> Result<(), String> {
        let Some([low, high]) = window else {
            return Err("it stores no scan range, so its m/z cannot be checked".into());
        };
        let (a, b) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
        if close(a, low, RANGE) && close(b, high, RANGE) {
            return Ok(());
        }
        Err(format!(
            "its scan range is m/z {low} to {high}, but the stored first and last sample decode to {a} and {b}"
        ))
    }

    /// `base_peak` and `tic` of the summary table against the decoded lines.
    pub(crate) fn totals(lines: &LineBlock, base_peak: f32, tic: f32) -> Result<(), String> {
        let max = lines.intensity.iter().copied().fold(0.0, f64::max);
        let sum: f64 = lines.intensity.iter().sum();
        if close(max, base_peak.into(), TOTALS) && close(sum, tic.into(), TOTALS) {
            return Ok(());
        }
        Err(format!(
            "it stores base peak {base_peak} and TIC {tic}, but its lines decode to {max} and {sum}"
        ))
    }

    /// The lines of a spectrum against its profile.
    pub(crate) fn profile(&mut self, lines: &LineBlock, profile: &[f64]) -> Result<(), String> {
        self.profiles += 1;
        let n = profile.len();
        let mut thirds: [Vec<f64>; 3] = Default::default();
        let mut offsets = Vec::new();
        for (&position, &intensity) in lines.position.iter().zip(&lines.intensity) {
            // a negative or NaN position becomes 0, a large one lies outside the profile
            let c = position.round() as usize;
            let from = c.saturating_sub(2).min(n);
            let near = &profile[from..c.saturating_add(3).min(n)];
            let max = near.iter().copied().fold(0.0, f64::max);
            let third = c.saturating_mul(3) / n.max(1);
            thirds[third.min(2)].push((max - intensity).abs() / intensity.max(1.0));
            // the maximum inside the five samples, not at their edge
            if near.len() == 5
                && let Some(k) = (0..5).max_by(|&a, &b| near[a].total_cmp(&near[b]))
                && (1..4).contains(&k)
            {
                offsets.push(position - (from + k) as f64);
            }
        }
        let worst = thirds
            .iter_mut()
            .filter(|t| t.len() >= MIN_LINES)
            .filter_map(|t| median(t))
            .max_by(f64::total_cmp);
        let Some(worst) = worst else { return Ok(()) };
        self.compared += 1;
        if worst > PROFILE {
            return Err(format!(
                "in a third of the spectrum half of the lines are {:.0}% or more off the decoded profile",
                100.0 * worst
            ));
        }
        if offsets.len() >= MIN_LINES {
            self.offsets.extend(median(&mut offsets));
        }
        Ok(())
    }

    /// The check over the whole run; `Ok` holds what could not be checked, if anything.
    pub(crate) fn finish(mut self) -> Result<Option<&'static str>, String> {
        let tested = self.offsets.len() >= MIN_SPECTRA;
        if tested
            && let Some(offset) = median(&mut self.offsets)
            && offset.abs() > OFFSET
        {
            return Err(format!(
                "its lines lie {offset:.2} samples off the decoded profiles (median of the run)"
            ));
        }
        Ok(if self.profiles == 0 || tested {
            None
        } else if self.compared == 0 {
            Some("its profiles, which have too few lines")
        } else {
            Some("a shift of its profiles by one sample, for which too few spectra can be checked")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile of 30 peaks over 6000 samples with a baseline, and its lines (position half a
    /// sample or less off the maximum, intensity of the maximum).
    fn spectrum(peaks: usize) -> (LineBlock, Vec<f64>) {
        let mut profile = vec![3.0; 6000];
        let mut lines = LineBlock::default();
        for k in 0..peaks {
            let (at, height) = (100 + 200 * k, 200.0 + 37.0 * k as f64);
            for (d, f) in [(0, 1.0), (1, 0.6), (2, 0.2)] {
                profile[at + d] = height * f;
                profile[at - d] = height * f;
            }
            lines.position.push(at as f64 + 0.2);
            lines.intensity.push(height);
        }
        (lines, profile)
    }

    fn shifted(profile: &[f64], by: usize) -> Vec<f64> {
        let mut out = profile[by..].to_vec();
        out.resize(profile.len(), 3.0);
        out
    }

    /// Everything after sample `from` too high: a large step that was not decoded.
    fn lost_jump(profile: &[f64], from: usize) -> Vec<f64> {
        let raise = |(i, v): (usize, &f64)| if i > from { v + 2000.0 } else { *v };
        profile.iter().enumerate().map(raise).collect()
    }

    fn run(
        lines: &LineBlock,
        profile: &[f64],
        spectra: usize,
    ) -> Result<Option<&'static str>, String> {
        let mut check = SelfCheck::default();
        for _ in 0..spectra {
            check.profile(lines, profile)?;
        }
        check.finish()
    }

    #[test]
    fn broken_profiles_are_refused() {
        let (lines, profile) = spectrum(30);
        assert_eq!(run(&lines, &profile, 20), Ok(None));
        assert!(run(&lines, &lost_jump(&profile, 3000), 1).is_err());
        assert!(run(&lines, &shifted(&profile, 8), 1).is_err());
        assert!(run(&lines, &shifted(&profile, 1), 20).is_err());
    }

    /// Breaks these checks cannot see. A run that could hold them says so in its warning, except
    /// for a jump lost where few lines follow it.
    #[test]
    fn breaks_that_are_not_caught() {
        let (lines, profile) = spectrum(30);
        // a shift of one sample in a run of few spectra
        let unchecked = run(&lines, &shifted(&profile, 1), 19).unwrap();
        assert!(unchecked.unwrap().contains("by one sample"));
        // a jump lost near the end: fewer than half of the lines of the last third follow it
        assert_eq!(run(&lines, &lost_jump(&profile, 5200), 20), Ok(None));
        // anything in spectra of few lines
        let (lines, profile) = spectrum(4);
        let unchecked = run(&lines, &lost_jump(&profile, 0), 20).unwrap();
        assert!(unchecked.unwrap().contains("too few lines"));
    }

    #[test]
    fn range_and_totals() {
        let window = Some([50.0, 2000.0]);
        assert!(SelfCheck::range((50.0, 1999.9999), window).is_ok());
        assert!(SelfCheck::range((2000.0, 50.0), window).is_ok());
        assert!(SelfCheck::range((50.0, 2000.01), window).is_err());
        assert!(SelfCheck::range((50.001, 2000.0), window).is_err());
        assert!(SelfCheck::range((f64::NAN, 2000.0), window).is_err());
        let none = SelfCheck::range((50.0, 2000.0), None).unwrap_err();
        assert!(none.contains("stores no scan range"));

        let (lines, _) = spectrum(2);
        assert!(SelfCheck::totals(&lines, 237.0, 437.0).is_ok());
        assert!(SelfCheck::totals(&lines, 237.1, 437.0).is_err());
        assert!(SelfCheck::totals(&lines, 237.0, 438.0).is_err());
        // an empty line block where the file counted ions
        assert!(SelfCheck::totals(&LineBlock::default(), 0.0, 0.0).is_ok());
        assert!(SelfCheck::totals(&LineBlock::default(), 20.0, 20.0).is_err());
    }
}
