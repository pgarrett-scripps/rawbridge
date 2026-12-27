// Worked out from public LabSolutions .lcd files, and copies of them with chosen times,
// intensities and settings, compared with msconvert's output for them (pwiz 3.0.26121). No
// Shimadzu SDK, DLL or vendor code was used. The evidence is in
// docs/differences/reader-shimadzu.md of the rawbridge repository.

//! The smoothing that Shimadzu's SDK, and so msconvert, applies to chromatograms.

use crate::Result;
use crate::lcd::unsupported;

/// The stream with the smoothing settings.
pub(crate) const SETTINGS_STREAM: &str = "/Mass Data Processing/Peak Picking Parameter";
/// Offset in it of three u16: on (1) or off (0), width in 10 ms, passes.
const SETTINGS: usize = 48;
/// The most points weighed in one file, over all chromatograms and passes. The largest verified
/// file needs under 10 million.
const MAX_WORK: u64 = 5_000_000_000;

/// The smoothing settings of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Smoothing {
    /// Half the width, in ms: points up to this far away count.
    half_width: u32,
    passes: u16,
}

impl Smoothing {
    /// From [`SETTINGS_STREAM`]; without it (or when it is empty) the SDK uses 1 s and one pass.
    pub(crate) fn parse(stream: Option<&[u8]>) -> Result<Self> {
        let b = match stream {
            None | Some([]) => {
                return Ok(Smoothing {
                    half_width: 500,
                    passes: 1,
                });
            }
            Some(b) => b,
        };
        let field = |i: usize| {
            b.get(SETTINGS + 2 * i..)
                .and_then(|b| b.first_chunk::<2>())
                .map(|c| u16::from_le_bytes(*c))
        };
        let (Some(on), Some(width), Some(passes)) = (field(0), field(1), field(2)) else {
            return Err(unsupported(format!(
                "{SETTINGS_STREAM} has {} bytes, too few for the chromatogram smoothing settings",
                b.len()
            )));
        };
        if on > 1 {
            return Err(unsupported(format!(
                "chromatogram smoothing mode {on} in {SETTINGS_STREAM} was not observed (verified: 0 off, 1 on)"
            )));
        }
        Ok(Smoothing {
            half_width: u32::from(width) * 5,
            passes: on * passes,
        })
    }

    /// Smooths `y` at the increasing times `t` (ms). `work` counts the points weighed so far in
    /// the file, which are limited.
    pub(crate) fn apply(self, t: &[u32], y: &[f64], work: &mut u64) -> Result<Vec<f64>> {
        let mut y = y.to_vec();
        let (Some(&first), Some(&last)) = (t.first(), t.last()) else {
            return Ok(y);
        };
        let n = t.len();
        if n < 2 || self.passes == 0 || t.windows(2).any(|w| w[1] <= w[0]) {
            return Ok(y);
        }
        let h = self.half_width;
        let gap = t[1] - t[0];
        // the ends are repeated, at the spacing of the first and the last two points
        let even = t.windows(2).all(|w| w[1] - w[0] == gap);
        let end_gap = t[n - 1] - t[n - 2];
        let margin = if even { 0 } else { 4 };
        let (before, after) = ((h / gap + margin) as usize, (h / end_gap + margin) as usize);

        // the window of each point, as a range of the extended series, and its weights
        let mut windows: Vec<(usize, usize)> = Vec::new();
        let mut weights: Vec<f64> = Vec::new();
        let mut spend = |points: usize| {
            *work += points as u64 * u64::from(self.passes);
            if *work > MAX_WORK {
                return Err(unsupported(format!(
                    "chromatogram smoothing of {} s in {} passes is over the limit for this many points",
                    f64::from(h) / 500.0,
                    self.passes
                )));
            }
            Ok(())
        };
        spend(before + n + after)?;
        if even {
            // weights by position: 1, 2, .., k + 1, .., 2, 1
            let k = before;
            if k == 0 {
                return Ok(y);
            }
            spend(n * (2 * k + 1))?;
            let total = ((k + 1) * (k + 1)) as f64;
            weights = (0..=2 * k)
                .map(|i| (k + 1 - i.abs_diff(k)) as f64 / total)
                .collect();
            windows = (0..n).map(|i| (i, i + 2 * k + 1)).collect();
        } else {
            let times: Vec<f64> = (1..=before)
                .rev()
                .map(|i| f64::from(first) - i as f64 * f64::from(gap))
                .chain(t.iter().map(|&t| f64::from(t)))
                .chain((1..=after).map(|i| f64::from(last) + i as f64 * f64::from(end_gap)))
                .collect();
            let h = f64::from(h);
            let (mut a, mut b) = (0, 0);
            for i in before..before + n {
                while times[i] - times[a] > h {
                    a += 1;
                }
                while b + 1 < times.len() && times[b + 1] - times[i] <= h {
                    b += 1;
                }
                windows.push((a, b + 1));
                if b - a < 2 {
                    // fewer than two neighbours in range: the point stays as stored
                    continue;
                }
                spend(b + 1 - a)?;
                let gap = times[i] - times[i - 1];
                let locally_even =
                    i - a == b - i && (a - 1..=b).all(|j| times[j] - times[j - 1] == gap);
                let from = weights.len();
                for j in a..=b {
                    weights.push(if locally_even {
                        (1.0 - (times[j] - times[i]).abs() / h) * gap
                    } else {
                        // by the time slice of the point, from halfway to its neighbours, and
                        // the distance to the middle of that slice's neighbours
                        let middle = (times[j - 1] + times[j + 1]) / 2.0;
                        let slice = (times[j + 1] - times[j - 1]) / 2.0;
                        ((-1.0 / h) * (middle - times[i]).abs() + 1.0).max(0.0) * slice
                    });
                }
                let total: f64 = weights[from..].iter().fold(0.0, |sum, w| sum + w);
                for w in &mut weights[from..] {
                    *w /= total;
                }
            }
        }

        let mut extended = Vec::with_capacity(before + n + after);
        for _ in 0..self.passes {
            extended.clear();
            extended.resize(before, y[0]);
            extended.extend_from_slice(&y);
            extended.resize(before + n + after, y[n - 1]);
            let mut next = 0;
            for (y, &(a, b)) in y.iter_mut().zip(&windows) {
                if b - a < 3 {
                    continue;
                }
                let w = if even {
                    &weights[..]
                } else {
                    next += b - a;
                    &weights[next - (b - a)..next]
                };
                // the order of the additions decides exact ties before rounding down
                *y = extended[a..b]
                    .iter()
                    .zip(w)
                    .fold(0.0, |sum, (y, w)| sum + y * w)
                    .floor();
            }
        }
        Ok(y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smooth(half_width: u32, passes: u16, t: &[u32], y: &[f64]) -> Vec<f64> {
        let s = Smoothing { half_width, passes };
        s.apply(t, y, &mut 0).unwrap()
    }

    #[test]
    fn settings() {
        let default = Smoothing {
            half_width: 500,
            passes: 1,
        };
        assert_eq!(Smoothing::parse(None).unwrap(), default);
        assert_eq!(Smoothing::parse(Some(&[])).unwrap(), default);
        let stream = |on: u8| {
            let mut b = vec![0; 54];
            (b[48], b[50], b[51], b[52]) = (on, 0xE8, 0x03, 10);
            b
        };
        let ten = Smoothing {
            half_width: 5000,
            passes: 10,
        };
        assert_eq!(Smoothing::parse(Some(&stream(1))).unwrap(), ten);
        assert_eq!(Smoothing::parse(Some(&stream(0))).unwrap().passes, 0);
        assert!(Smoothing::parse(Some(&stream(2))).is_err());
        assert!(Smoothing::parse(Some(&stream(1)[..53])).is_err());
    }

    /// Spikes in a series of 8 x 579, 8 x 419 and 8 x 130 ms, as msconvert returned them.
    #[test]
    fn uneven_spacing() {
        let mut t = vec![0u32];
        for gap in [[579; 8], [419; 8], [130; 8]].concat() {
            t.push(t.last().unwrap() + gap);
        }
        t.push(t.last().unwrap() + 579);
        let spike = |at: usize| {
            let mut y = vec![0.0; t.len()];
            y[at] = 1e9;
            smooth(500, 1, &t, &y)
        };
        assert_eq!(spike(4)[3..6], [0.0, 1e9, 0.0]);
        assert_eq!(spike(8)[8..11], [1e9, 2_045_601.0, 0.0]);
        assert_eq!(
            spike(12)[11..14],
            [122_356_495.0, 755_287_009.0, 122_356_495.0]
        );
    }

    #[test]
    fn work_is_limited() {
        let t: Vec<u32> = (0..10_000).collect();
        let y = vec![1.0; t.len()];
        let widest = Smoothing {
            half_width: u32::from(u16::MAX) * 5,
            passes: u16::MAX,
        };
        assert!(widest.apply(&t, &y, &mut 0).is_err());
        let mut uneven = t.clone();
        uneven[9_999] += 1;
        assert!(widest.apply(&uneven, &y, &mut 0).is_err());
    }

    #[test]
    fn short_series_are_unchanged() {
        assert_eq!(smooth(500, 1, &[], &[]), Vec::<f64>::new());
        assert_eq!(smooth(500, 1, &[7], &[3.0]), [3.0]);
    }
}
