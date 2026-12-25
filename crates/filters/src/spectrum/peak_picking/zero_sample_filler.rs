// Ported from ProteoWizard pwiz/analysis/common/ZeroSampleFiller.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `ZeroSampleFiller::fill`: inserts zero-intensity samples around islands of
//! profile data, inferring the sample spacing from neighbouring samples.
//!
//! Private copy for the local maximum peak picker (the `zeroSamples` filter
//! unit ports its own). pwiz reads one element past either end of the arrays
//! for a single-sample island at the edge of a one- or two-sample array; this
//! port reads such missing neighbours as `0.0` (see
//! docs/differences/filters-peakpicking.md).

/// Missing neighbours read as 0 instead of pwiz's out-of-bounds read.
fn at(v: &[f64], i: isize) -> f64 {
    if i < 0 {
        return 0.0;
    }
    v.get(i as usize).copied().unwrap_or(0.0)
}

/// pwiz `ZeroSampleFiller::fill(x, y, xFilled, yFilled, zeroSampleCount)`.
///
/// Same output as pwiz, bit for bit, in time linear in the number of samples.
/// pwiz inserts each zero into the middle of the arrays, which moves the rest
/// of the spectrum every time; on TOF profile spectra with thousands of
/// islands that is most of the picker's cost. Here each pass keeps the part
/// already passed in its own buffer and replays pwiz's inserts on the few
/// samples next to the current one (at most `zero_sample_count` on the side
/// where zeros go). `fill_quadratic` keeps pwiz's form as the test oracle.
pub fn fill(
    x: &[f64],
    y: &[f64],
    x_filled: &mut Vec<f64>,
    y_filled: &mut Vec<f64>,
    zero_sample_count: usize,
) -> Result<(), String> {
    if x.len() != y.len() {
        return Err("[ZeroSampleFiller::fill()] x and y arrays must be the same size".into());
    }
    let n = y.len();
    let zsc = zero_sample_count;

    // Pass 1, backward: zeros go right after the last sample of each island.
    // pwiz's array at and below index i is still the input; above i it is
    // `tail`, stored reversed (the sample right after i is its last element).
    let mut tail_x: Vec<f64> = Vec::with_capacity(n + n / 2);
    let mut tail_y: Vec<f64> = Vec::with_capacity(n + n / 2);
    let mut head_x: Vec<f64> = Vec::with_capacity(2 * zsc + 1);
    let mut head_y: Vec<f64> = Vec::with_capacity(2 * zsc + 1);
    let mut was_in_data = false;
    for iu in (0..n).rev() {
        let now_in_data = y[iu] > 0.0;
        if now_in_data && !was_in_data && zsc > 0 {
            let i = iu as isize;
            // at i==0, fudge the first order delta
            let first_order_delta = if iu < 1 {
                at(x, i + 1) - x[iu]
            } else {
                x[iu] - x[iu - 1]
            };
            // at i==1 or when possibly between signals, assume no second order delta
            let second_order_delta = if iu < 2 || y[iu - 1] == 0.0 {
                0.0
            } else {
                first_order_delta - (x[iu - 1] - x[iu - 2])
            };
            // the samples at i+1 ..= i+zsc, which are all pwiz reads or inserts before
            head_x.clear();
            head_y.clear();
            for _ in 0..zsc {
                match (tail_x.pop(), tail_y.pop()) {
                    (Some(a), Some(b)) => {
                        head_x.push(a);
                        head_y.push(b);
                    }
                    _ => break,
                }
            }
            // view(m) is pwiz's xFilled[i + m]
            let view = |hx: &[f64], m: usize| if m == 0 { x[iu] } else { hx[m - 1] };
            let mut total_delta = 0.0;
            for j in 1..=zsc {
                total_delta += second_order_delta;
                let new_x = view(&head_x, j - 1) + first_order_delta + total_delta;
                let oob = iu + j >= n;
                // sampleDelta should never be less than negative firstOrderDelta
                let sample_delta = if oob { 0.0 } else { view(&head_x, j) - new_x };
                if sample_delta < -first_order_delta {
                    break;
                }
                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta > first_order_delta {
                    head_x.insert(j - 1, new_x);
                    head_y.insert(j - 1, 0.0);
                }
            }
            tail_x.extend(head_x.iter().rev());
            tail_y.extend(head_y.iter().rev());
        }
        tail_x.push(x[iu]);
        tail_y.push(y[iu]);
        was_in_data = now_in_data;
    }
    // pass 1 result, forward: the reversed tail read from its end
    let p1_x = tail_x;
    let p1_y = tail_y;
    let m = p1_x.len();
    let p1x = |k: usize| p1_x[m - 1 - k];
    let p1y = |k: usize| p1_y[m - 1 - k];

    // Pass 2, forward: zeros go right before the first sample of each island.
    // pwiz's array below index i is `x_filled`; from i on it is the rest of
    // pass 1's result.
    x_filled.clear();
    y_filled.clear();
    x_filled.reserve(m + m / 2);
    y_filled.reserve(m + m / 2);
    let mut was_in_data = false;
    for k in 0..m {
        let cx = p1x(k);
        let cy = p1y(k);
        let now_in_data = cy > 0.0;
        if now_in_data && !was_in_data && zsc > 0 {
            let ahead = m - 1 - k; // samples after i
            // at i==end-1, fudge the first order delta
            let first_order_delta = if ahead == 0 {
                cx - x_filled.last().copied().unwrap_or(0.0)
            } else {
                p1x(k + 1) - cx
            };
            // at i==end-2 or when possibly between signals, assume no second order delta
            let y_next = if ahead >= 1 { p1y(k + 1) } else { 0.0 };
            let second_order_delta = if ahead == 1 || y_next == 0.0 {
                0.0
            } else {
                let x2 = if ahead >= 2 { p1x(k + 2) } else { 0.0 };
                (x2 - p1x(k + 1)) - first_order_delta
            };
            // the samples at i-zsc ..= i, which are all pwiz reads or inserts before
            let take = zsc.min(x_filled.len());
            let base = x_filled.len() - take; // pwiz index of head[0]
            head_x.clear();
            head_y.clear();
            head_x.extend(x_filled.drain(base..));
            head_y.extend(y_filled.drain(base..));
            head_x.push(cx);
            head_y.push(cy);
            let mut c = take; // the current sample's place in head
            let mut total_delta = 0.0;
            for j in 1..=zsc {
                total_delta += second_order_delta;
                let new_x = (head_x[c + 1 - j] - first_order_delta) - total_delta;
                let oob = base + c < j;
                // sampleDelta should never be greater than firstOrderDelta
                let sample_delta = if oob { 0.0 } else { head_x[c - j] - new_x };
                if sample_delta > first_order_delta {
                    break;
                }
                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta <= -first_order_delta {
                    head_x.insert(c + 1 - j, new_x);
                    head_y.insert(c + 1 - j, 0.0);
                    c += 1;
                }
            }
            x_filled.extend_from_slice(&head_x);
            y_filled.extend_from_slice(&head_y);
        } else {
            x_filled.push(cx);
            y_filled.push(cy);
        }
        was_in_data = now_in_data;
    }
    Ok(())
}

/// For each sample of [`fill`]'s result, the input sample it is; for a zero that `fill` inserted, the
/// input sample next to it, the closer in m/z of the two.
///
/// `fill` keeps every input sample in order and inserts only zeros, so the first match in order
/// gives every nonzero sample its own index.
pub(super) fn source_samples(
    x: &[f64],
    y: &[f64],
    x_filled: &[f64],
    y_filled: &[f64],
) -> Vec<usize> {
    let mut next = 0;
    x_filled
        .iter()
        .zip(y_filled)
        .map(|(&xf, &yf)| {
            if next < x.len()
                && x[next].to_bits() == xf.to_bits()
                && y[next].to_bits() == yf.to_bits()
            {
                next += 1;
                return next - 1;
            }
            if next == 0 {
                return 0;
            }
            if next < x.len() && (x[next] - xf).abs() < (x[next - 1] - xf).abs() {
                return next;
            }
            next - 1
        })
        .collect()
}

/// pwiz's form of [`fill`], with an insert into the middle of the arrays for
/// each zero (quadratic time). Kept as the oracle that `fill` must match.
#[cfg(test)]
pub(super) fn fill_quadratic(
    x: &[f64],
    y: &[f64],
    x_filled: &mut Vec<f64>,
    y_filled: &mut Vec<f64>,
    zero_sample_count: usize,
) -> Result<(), String> {
    if x.len() != y.len() {
        return Err("[ZeroSampleFiller::fill()] x and y arrays must be the same size".into());
    }

    // start with the original data
    x_filled.clear();
    x_filled.extend_from_slice(x);
    y_filled.clear();
    y_filled.extend_from_slice(y);

    let zsc = zero_sample_count as isize;

    // insert flanking zeros around non-zero data points
    let mut was_in_data = false;
    let mut i = y.len() as isize - 1;
    while i >= 0 {
        let now_in_data = y_filled[i as usize] > 0.0;
        if now_in_data && !was_in_data {
            // step forward to check for missing samples

            // at i==0, fudge the first order delta
            let first_order_delta = if i < 1 {
                at(x_filled, i + 1) - x_filled[i as usize]
            } else {
                x_filled[i as usize] - x_filled[i as usize - 1]
            };

            // at i==1 or when possibly between signals, assume no second order delta
            let second_order_delta = if i < 2 || y_filled[i as usize - 1] == 0.0 {
                0.0
            } else {
                first_order_delta - (x_filled[i as usize - 1] - x_filled[i as usize - 2])
            };
            let mut total_delta = 0.0;
            for j in 1..=zsc {
                total_delta += second_order_delta;
                let new_x = x_filled[(i + j - 1) as usize] + first_order_delta + total_delta;

                let oob = i + j >= y.len() as isize;

                // sampleDelta should never be less than negative firstOrderDelta
                let sample_delta = if oob {
                    0.0
                } else {
                    x_filled[(i + j) as usize] - new_x
                };
                if sample_delta < -first_order_delta {
                    break;
                }

                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta > first_order_delta {
                    x_filled.insert((i + j) as usize, new_x);
                    y_filled.insert((i + j) as usize, 0.0);
                }
            }
        }
        was_in_data = now_in_data;
        i -= 1;
    }

    was_in_data = false;
    let mut i: isize = 0;
    let mut end = y_filled.len() as isize;
    while i < end {
        let now_in_data = y_filled[i as usize] > 0.0;
        if now_in_data && !was_in_data {
            // step backward to check for missing samples

            // at i==end-1, fudge the first order delta
            let first_order_delta = if i == end - 1 {
                x_filled[i as usize] - at(x_filled, i - 1)
            } else {
                x_filled[i as usize + 1] - x_filled[i as usize]
            };

            // at i==end-2 or when possibly between signals, assume no second order delta
            let second_order_delta = if i == end - 2 || at(y_filled, i + 1) == 0.0 {
                0.0
            } else {
                (at(x_filled, i + 2) - at(x_filled, i + 1)) - first_order_delta
            };
            let mut total_delta = 0.0;
            for j in 1..=zsc {
                total_delta += second_order_delta;
                let new_x = (x_filled[(i - j + 1) as usize] - first_order_delta) - total_delta;

                let oob = i - j < 0;

                // xFilled[i-j] and newX should be nearly equal if they are the same sample

                // sampleDelta should never be greater than firstOrderDelta
                let sample_delta = if oob {
                    0.0
                } else {
                    x_filled[(i - j) as usize] - new_x
                };
                if sample_delta > first_order_delta {
                    break;
                }

                // if out of bounds or newX is a valid missing sample, insert a new zero point
                if oob || sample_delta <= -first_order_delta {
                    x_filled.insert((i - j + 1) as usize, new_x);
                    y_filled.insert((i - j + 1) as usize, 0.0);
                    i += 1;
                }
            }
        }
        was_in_data = now_in_data;
        i += 1;
        end = y_filled.len() as isize;
    }
    Ok(())
}
