//! Basic denoising of centroided spectra: general rules a caller sets, nothing learned from a file.

use crate::Spectrum;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Which peaks to keep in the centroided spectra of some MS levels; see
/// [`Settings::denoise`](crate::Settings::denoise).
///
/// The limits that are set apply in the order of the fields. Where intensities are equal, the peak of
/// lower m/z goes first. A combined ion mobility frame is one spectrum: its base peak is that
/// of the frame, and peaks of equal m/z at other mobilities count separately.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct DenoiseRule {
    /// The MS levels it applies to: `"2"`, `"1-2"` or `"2-"` (MS2 and up). Default `"1-"`, all.
    pub ms_levels: String,
    /// Keep peaks of at least this intensity.
    pub min_intensity: Option<f32>,
    /// Keep peaks of at least this fraction (0 to 1) of the spectrum's most intense peak.
    pub min_relative_intensity: Option<f32>,
    /// Keep the most intense peaks of every m/z window.
    pub top_n_per_window: Option<TopNPerWindow>,
    /// Keep this many peaks, the most intense ones.
    pub top_n: Option<usize>,
}

/// The number of peaks to keep in every m/z window.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct TopNPerWindow {
    /// Peaks to keep per window.
    pub n: usize,
    /// Width of a window in m/z, 100 if a config file does not say. The windows are 0 to `width`,
    /// `width` to 2 x `width`, and so on.
    #[serde(default = "default_width")]
    pub width: f64,
}

fn default_width() -> f64 {
    100.0
}

impl TopNPerWindow {
    /// Keep `n` peaks in every window of `width` m/z.
    pub fn new(n: usize, width: f64) -> Self {
        TopNPerWindow { n, width }
    }
}

impl Default for DenoiseRule {
    fn default() -> Self {
        DenoiseRule {
            ms_levels: "1-".into(),
            min_intensity: None,
            min_relative_intensity: None,
            top_n_per_window: None,
            top_n: None,
        }
    }
}

/// `"2"`, `"1-2"`, `"2-"` or `"-2"` as a range of MS levels.
fn levels(text: &str) -> Option<RangeInclusive<u8>> {
    let text = text.trim();
    let (low, high) = text.split_once('-').unwrap_or((text, text));
    if low.is_empty() && high.is_empty() {
        return None;
    }
    let limit = |text: &str, open: u8| match text {
        "" => Some(open),
        _ => text.parse().ok(),
    };
    let range = limit(low, 1)?..=limit(high, u8::MAX)?;
    (*range.start() > 0 && !range.is_empty()).then_some(range)
}

impl DenoiseRule {
    fn check(&self) -> Result<RangeInclusive<u8>, String> {
        let at_least_zero = |v: f32| v.is_finite() && v >= 0.0;
        if self.min_intensity.is_some_and(|v| !at_least_zero(v)) {
            return Err("min_intensity must be 0 or more".into());
        }
        let relative = self.min_relative_intensity;
        if relative.is_some_and(|v| !at_least_zero(v) || v > 1.0) {
            return Err("min_relative_intensity must be a fraction from 0 to 1".into());
        }
        let width = self.top_n_per_window.map_or(1.0, |w| w.width);
        if !width.is_finite() || width <= 0.0 {
            return Err("top_n_per_window.width must be more than 0".into());
        }
        let limits = self.min_intensity.is_some()
            || relative.is_some()
            || self.top_n_per_window.is_some()
            || self.top_n.is_some();
        if !limits {
            return Err("the rule sets no limit and does nothing".into());
        }
        levels(&self.ms_levels).ok_or_else(|| {
            format!(
                "ms_levels {:?} must be a level or a range of levels from 1, e.g. \"2\", \"1-2\" or \"2-\"",
                self.ms_levels
            )
        })
    }

    /// The positions of the peaks to keep, ascending.
    fn kept(&self, mz: &[f64], intensity: &[f32]) -> Vec<usize> {
        let most = intensity.iter().copied().fold(0.0, f32::max);
        let lowest = self
            .min_intensity
            .unwrap_or(0.0)
            .max(self.min_relative_intensity.unwrap_or(0.0) * most);
        let limited = self.min_intensity.is_some() || self.min_relative_intensity.is_some();
        let mut kept: Vec<usize> = (0..mz.len())
            .filter(|&i| !limited || intensity[i] >= lowest)
            .collect();
        let by_intensity = |&a: &usize, &b: &usize| {
            let descending = intensity[b].total_cmp(&intensity[a]);
            descending.then(mz[a].total_cmp(&mz[b])).then(a.cmp(&b))
        };
        if let Some(TopNPerWindow { n, width }) = self.top_n_per_window {
            let window = |i: usize| (mz[i] / width).floor();
            kept.sort_unstable_by(|a, b| {
                let order = window(*a).total_cmp(&window(*b));
                order.then_with(|| by_intensity(a, b))
            });
            let mut most_intense = Vec::new();
            for peaks in kept.chunk_by(|&a, &b| window(a) == window(b)) {
                most_intense.extend(peaks.iter().take(n));
            }
            kept = most_intense;
        }
        if let Some(n) = self.top_n {
            kept.sort_unstable_by(by_intensity);
            kept.truncate(n);
        }
        kept.sort_unstable();
        kept
    }
}

/// The checked rules of a run.
#[derive(Debug, Default)]
pub(crate) struct Denoiser {
    rules: Vec<(RangeInclusive<u8>, DenoiseRule)>,
}

impl Denoiser {
    /// The rules, or the position of a wrong one and what is wrong with it.
    pub(crate) fn new(rules: &[DenoiseRule]) -> Result<Self, (usize, String)> {
        let checked = rules
            .iter()
            .enumerate()
            .map(|(i, rule)| match rule.check() {
                Ok(levels) => Ok((levels, rule.clone())),
                Err(why) => Err((i, why)),
            });
        Ok(Denoiser {
            rules: checked.collect::<Result<_, _>>()?,
        })
    }

    /// Whether a rule is for spectra of this MS level.
    pub(crate) fn applies_to(&self, ms_level: u8) -> bool {
        self.rules
            .iter()
            .any(|(levels, _)| levels.contains(&ms_level))
    }

    /// Apply the rules of the spectrum's MS level in turn; the number of peaks removed.
    pub(crate) fn apply(&self, s: &mut Spectrum) -> usize {
        let before = s.len();
        for (levels, rule) in &self.rules {
            if levels.contains(&s.ms_level) && s.is_parallel() {
                s.select(&rule.kept(&s.mz, &s.intensity));
            }
        }
        before - s.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MZ: [f64; 6] = [100.0, 150.0, 199.9, 200.0, 250.0, 250.0];
    const INTENSITY: [f32; 6] = [5.0, 100.0, 5.0, 40.0, 0.0, 40.0];

    fn kept(set: impl Fn(&mut DenoiseRule)) -> Vec<usize> {
        let mut rule = DenoiseRule::default();
        set(&mut rule);
        rule.kept(&MZ, &INTENSITY)
    }

    #[test]
    fn each_limit_keeps_the_peaks_it_names() {
        assert_eq!(kept(|r| r.min_intensity = Some(5.0)), [0, 1, 2, 3, 5]);
        assert_eq!(kept(|r| r.min_relative_intensity = Some(0.4)), [1, 3, 5]);
        // equal intensities: the lower m/z first
        assert_eq!(kept(|r| r.top_n = Some(2)), [1, 3]);
        assert_eq!(kept(|r| r.top_n = Some(9)), [0, 1, 2, 3, 4, 5]);
        assert!(kept(|r| r.top_n = Some(0)).is_empty());
        let windows = |n, width| Some(TopNPerWindow::new(n, width));
        // 200.0 begins a window
        assert_eq!(kept(|r| r.top_n_per_window = windows(1, 100.0)), [1, 3]);
        assert_eq!(
            kept(|r| r.top_n_per_window = windows(2, 100.0)),
            [0, 1, 3, 5]
        );
    }

    #[test]
    fn limits_apply_in_the_order_of_the_fields() {
        let both = kept(|r| {
            r.min_intensity = Some(6.0);
            r.top_n_per_window = Some(TopNPerWindow::new(1, 50.0));
            r.top_n = Some(2);
        });
        assert_eq!(both, [1, 3]);
    }

    #[test]
    fn an_empty_or_dark_spectrum_is_no_error() {
        let rule = DenoiseRule {
            min_relative_intensity: Some(0.1),
            ..DenoiseRule::default()
        };
        assert!(rule.kept(&[], &[]).is_empty());
        assert_eq!(rule.kept(&[100.0, 101.0], &[0.0, 0.0]), [0, 1]);
    }

    #[test]
    fn ms_levels_are_a_level_or_a_range() {
        assert_eq!(levels("2"), Some(2..=2));
        assert_eq!(levels(" 1-2 "), Some(1..=2));
        assert_eq!(levels("2-"), Some(2..=u8::MAX));
        assert_eq!(levels("-2"), Some(1..=2));
        for bad in ["", "-", "0", "0-1", "3-2", "a", "1,2", "1-2-3", "300"] {
            assert_eq!(levels(bad), None, "{bad:?}");
        }
    }
}
