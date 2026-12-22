// Ported from ProteoWizard pwiz/analysis/demux/CubicHermiteSpline.hpp/.cpp and IInterpolation.hpp at ed8dc8a
// (Apache-2.0). Those wrap pwiz's libraries/CSpline, from which nothing is taken: the input check is written
// from the behaviour (which inputs pwiz rejects), and the coefficients and the evaluation from the textbook
// natural cubic spline (Burden & Faires, Numerical Analysis, Algorithm 3.4: tridiagonal solve for the
// second-derivative coefficients, natural boundary conditions). Two expressions (the right-hand side 3·Δa/h
// and d = Δc/3/h) use an operation order matched to the reference output for bit-identity.
// See docs/differences/filters-demux.md.

//! Natural cubic spline interpolation. pwiz: `CubicHermiteSpline` (despite its name, a natural cubic
//! spline, computed by CSpline's `cSpline` in pwiz).

use rawbridge_msdata::model::{Error, Result};

/// One cubic segment: `a + b dx + c dx² + d dx³` from `x`.
#[derive(Clone, Copy, Debug)]
struct SplineSet {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    x: f64,
}

/// pwiz `CubicHermiteSpline` over `cSpline`.
#[derive(Clone, Debug)]
pub(super) struct CubicHermiteSpline {
    sets: Vec<SplineSet>,
}

/// Whether the points `(x[i], y[i])` can be the knots of a cubic spline: at least one
/// point, slices of equal length, and `x` ascending in steps of at least `MIN_SPACING`.
///
/// A step that is NaN (a NaN `x`, or two equal infinities) is accepted, and the values
/// of `y` are not inspected.
fn knots_are_usable(x: &[f64], y: &[f64]) -> bool {
    const MIN_SPACING: f64 = 1e-5;

    // A descending pair has a negative step, so this one comparison rejects it too.
    let too_close = |pair: &[f64]| pair[1] - pair[0] < MIN_SPACING;

    !x.is_empty() && x.len() == y.len() && !x.windows(2).any(too_close)
}

impl CubicHermiteSpline {
    /// pwiz `CubicHermiteSpline(points, values)`: errors with pwiz's message on unusable input.
    pub fn new(x: &[f64], y: &[f64]) -> Result<Self> {
        if !knots_are_usable(x, y) {
            return Err(Error::runtime(
                "[CubicHermiteSpline] unusable values were provided to the spline function.",
            ));
        }
        // Natural cubic spline, Burden & Faires, Numerical Analysis, Algorithm 3.4: the interior
        // second-derivative coefficients c solve a tridiagonal system (Crout factorisation), with
        // c = 0 at both ends; b and d follow from c.
        let n = x.len() - 1;
        let h: Vec<f64> = x.windows(2).map(|w| w[1] - w[0]).collect();
        // right-hand side: 3/h_i (a_{i+1} - a_i) - 3/h_{i-1} (a_i - a_{i-1}), i = 1..n-1, evaluated as
        // 3·Δa/h: operation order matched to the reference output for bit-identity
        let rhs = |i: usize| 3.0 * (y[i + 1] - y[i]) / h[i] - 3.0 * (y[i] - y[i - 1]) / h[i - 1];
        // forward sweep: diagonal l, super-diagonal factor mu, intermediate z
        let mut mu = vec![0.0; n + 1];
        let mut z = vec![0.0; n + 1];
        for i in 1..n {
            let l = 2.0 * (x[i + 1] - x[i - 1]) - h[i - 1] * mu[i - 1];
            mu[i] = h[i] / l;
            z[i] = (rhs(i) - h[i - 1] * z[i - 1]) / l;
        }
        // back substitution, natural boundary c_n = 0
        let mut c = vec![0.0; n + 1];
        for j in (0..n).rev() {
            c[j] = z[j] - mu[j] * c[j + 1];
        }
        let sets = (0..n)
            .map(|j| SplineSet {
                a: y[j],
                b: (y[j + 1] - y[j]) / h[j] - h[j] * (c[j + 1] + 2.0 * c[j]) / 3.0,
                c: c[j],
                // (c_{j+1} - c_j) / (3 h_j), evaluated as Δc/3/h: operation order matched to the
                // reference output for bit-identity
                d: (c[j + 1] - c[j]) / 3.0 / h[j],
                x: x[j],
            })
            .collect();
        Ok(CubicHermiteSpline { sets })
    }

    /// pwiz `Interpolate(x)`: evaluates the segment of the last knot `<= x`, extrapolating with
    /// the first segment below the first knot and the last segment beyond the last knot.
    pub fn interpolate(&self, x: f64) -> f64 {
        let Some(last) = self.sets.len().checked_sub(1) else {
            return f64::NAN;
        };
        let j = self
            .sets
            .iter()
            .rposition(|s| s.x <= x)
            .unwrap_or(0)
            .min(last);
        let s = &self.sets[j];
        let dx = x - s.x;
        s.a + s.b * dx + s.c * dx * dx + s.d * dx * dx * dx
    }

    /// pwiz `IsDifferentiable()`.
    #[cfg(test)]
    pub fn is_differentiable(&self) -> bool {
        false
    }

    /// pwiz `IsIntegrable()`.
    #[cfg(test)]
    pub fn is_integrable(&self) -> bool {
        false
    }

    /// pwiz `Differentiate(x)`.
    #[cfg(test)]
    pub fn differentiate(&self, _x: f64) -> Result<f64> {
        Err(Error::runtime(
            "[CubicHermiteSpline] attempted to differentiate a non-differentiable implementation of IInterpolation.",
        ))
    }

    /// pwiz `Integrate(a, b)`.
    #[cfg(test)]
    pub fn integrate(&self, _a: f64, _b: f64) -> Result<f64> {
        Err(Error::runtime(
            "[CubicHermiteSpline] attempted to integrate a non-integrable implementation of IInterpolation.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_knots_are_refused_with_pwiz_message() {
        let y = [1.0, 2.0, 3.0];
        let refused: [(&[f64], &[f64]); 7] = [
            (&[], &[]),
            (&[1.0, 2.0], &y),
            (&[1.0, 2.0, 3.0], &y[..2]),
            (&[1.0, 3.0, 2.0], &y),
            (&[1.0, 1.0, 2.0], &y),
            (&[1.0, 2.0, 2.000_009], &y),
            (&[f64::INFINITY, 1.0, 2.0], &y),
        ];
        for (x, y) in refused {
            let e = CubicHermiteSpline::new(x, y).unwrap_err().to_string();
            let want = "[CubicHermiteSpline] unusable values were provided to the spline function.";
            assert!(e.contains(want), "{x:?}: {e}");
        }
        for x in [
            [1.0, 2.0, 3.0],
            [1.0, 1.000_011, 2.0],
            [f64::NAN, 1.0, 2.0],
            [1.0, f64::NAN, 0.5],
            [1.0, f64::INFINITY, f64::INFINITY],
        ] {
            assert!(CubicHermiteSpline::new(&x, &y).is_ok(), "{x:?}");
        }
    }
}
