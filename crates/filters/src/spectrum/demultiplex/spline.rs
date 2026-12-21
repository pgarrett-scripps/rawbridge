// Ported from ProteoWizard pwiz/analysis/demux/CubicHermiteSpline.hpp/.cpp and IInterpolation.hpp at ed8dc8a
// (Apache-2.0). Those wrap pwiz libraries/CSpline/CSpline.cpp, whose input checks (`IsInputSane`) are
// ported here under its licence:
//
//   Copyright (c) 2014 by James Bremner
//   All rights reserved.
//
//   Use license: Modified from standard BSD license.
//
//   Redistribution and use in source and binary forms are permitted provided that the above copyright
//   notice and this paragraph are duplicated in all such forms and that any documentation, advertising
//   materials, Web server pages, and other materials related to such distribution and use acknowledge
//   that the software was developed by James Bremner. The name "James Bremner" may not be used to
//   endorse or promote products derived from this software without specific prior written permission.
//
//   THIS SOFTWARE IS PROVIDED ``AS IS'' AND WITHOUT ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING,
//   WITHOUT LIMITATION, THE IMPLIED WARRANTIES OF MERCHANTIBILITY AND FITNESS FOR A PARTICULAR PURPOSE.
//
// The spline coefficients and the evaluation are NOT taken from CSpline: they are written from the
// textbook natural cubic spline (Burden & Faires, Numerical Analysis, Algorithm 3.4: tridiagonal solve for
// the second-derivative coefficients, natural boundary conditions). Two expressions (the right-hand side
// 3·Δa/h and d = Δc/3/h) use an operation order matched to the reference output for bit-identity.
// See NOTICE and docs/differences/filters-demux.md.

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

/// pwiz `cSpline::IsInputSane`: non-empty, equal lengths, ascending, no two x closer than 1e-5.
fn is_input_sane(x: &[f64], y: &[f64]) -> bool {
    if x.is_empty() || y.is_empty() {
        return false;
    }
    if x.len() != y.len() {
        return false;
    }
    // std::is_sorted: no element is less than its predecessor (NaN compares false)
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    let sorted = x.windows(2).all(|w| !(w[1] < w[0]));
    if !sorted {
        return false;
    }
    !x.windows(2).any(|w| (w[1] - w[0]).abs() < 1.0e-5)
}

impl CubicHermiteSpline {
    /// pwiz `CubicHermiteSpline(points, values)`: errors with pwiz's message on unusable input.
    pub fn new(x: &[f64], y: &[f64]) -> Result<Self> {
        if !is_input_sane(x, y) {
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
