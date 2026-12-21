// Ported from ProteoWizard pwiz/data/common/diff_std.cpp, diff_std.hpp and pwiz/utility/math/round.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Private: the subset of pwiz `Diff` needed for `ParamContainer::operator==`.
//!
//! pwiz counterpart: `pwiz::data::diff_impl::diff(CVParam/UserParam/ParamContainer)`.
//! Only "same or not" is computed here; the full msdiff report lives elsewhere.

use crate::model::lexical::strtod;
use crate::model::params::{CVParam, ParamContainer, ParamGroup, UserParam};

/// pwiz `BaseDiffConfig`.
#[derive(Clone, Copy, Debug)]
pub struct BaseDiffConfig {
    /// Relative precision for floating-point values (pwiz default 1e-6).
    pub precision: f64,
}

impl Default for BaseDiffConfig {
    fn default() -> Self {
        BaseDiffConfig { precision: 1e-6 }
    }
}

/// pwiz `pwiz::math::roundto`.
pub fn roundto(number: f64, num_digits: i32) -> f64 {
    if number.is_infinite() || number.is_nan() {
        return number;
    }
    let mut c5 = number * 10f64.powf((num_digits + 1) as f64);
    if number < 0.0 {
        c5 -= 5.0;
    } else {
        c5 += 5.0;
    }
    c5 /= 10.0;
    c5.trunc() / 10f64.powf(num_digits as f64)
}

/// pwiz `pwiz::math::sigfig` (note pwiz holds the power of ten in a `float`).
pub fn sigfig(x: f64, sig_figs: i32) -> f64 {
    assert!(sig_figs >= 1, "SigFigs must be greater than 0");
    if x == 0.0 || x.is_infinite() || x.is_nan() {
        return x;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    let powers = 10f64.powf(x.log10().floor() + 1.0) as f32 as f64;
    sign * roundto(x / powers, sig_figs) * powers
}

/// pwiz `diff_floating`: true iff the values agree to `precision` significant figures.
pub fn floating_same(a: f64, b: f64, config: &BaseDiffConfig) -> bool {
    let sig_figs = 1.max(config.precision.log10().abs() as i32);
    let a_sig = sigfig(a, sig_figs);
    let b_sig = sigfig(b, sig_figs);
    (a_sig - b_sig).abs() <= f64::EPSILON
}

/// `lexical_cast<int>(str, success)` from pwiz optimized_lexical_cast (Windows 32-bit long).
fn int_with_success(s: &str) -> Option<i32> {
    use crate::model::lexical::LexicalCast;
    i32::lexical_cast(s).ok()
}

fn double_with_success(s: &str) -> Option<f64> {
    let (v, n) = strtod(s);
    if v == 0.0 && n == 0 { None } else { Some(v) }
}

/// pwiz value comparison inside `diff(CVParam)`.
pub fn cv_param_value_same(a: &str, b: &str, config: &BaseDiffConfig) -> bool {
    if a == b {
        return true;
    }
    let float_like = |s: &str| s.contains(['.', 'e', 'E']);
    if !float_like(a) && !float_like(b) {
        match (int_with_success(a), int_with_success(b)) {
            (Some(ia), Some(ib)) => {
                if ia != ib {
                    return false;
                }
                let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
                // "1a" vs "1b": falls back to string comparison, which differs
                digits(a) && digits(b)
            }
            _ => false,
        }
    } else if a.bytes().all(|c| b"01234567890.e-".contains(&c))
        && b.bytes().all(|c| b"01234567890.e-".contains(&c))
    {
        match (double_with_success(a), double_with_success(b)) {
            (Some(x), Some(y)) => floating_same(x, y, config),
            _ => false,
        }
    } else {
        false
    }
}

/// True iff pwiz `Diff<CVParam>` reports no difference.
pub fn cv_param_same(a: &CVParam, b: &CVParam, config: &BaseDiffConfig) -> bool {
    a.cvid == b.cvid && a.units == b.units && cv_param_value_same(&a.value, &b.value, config)
}

/// True iff pwiz `Diff<UserParam>` reports no difference (all fields equal).
pub fn user_param_same(a: &UserParam, b: &UserParam) -> bool {
    a == b
}

/// True iff pwiz `Diff<ParamGroup>` reports no difference.
pub fn param_group_same(a: &ParamGroup, b: &ParamGroup, config: &BaseDiffConfig) -> bool {
    a.id == b.id && param_container_same(&a.params, &b.params, config)
}

/// True iff pwiz `Diff<ParamContainer>` reports no difference: param groups,
/// cvParams and userParams compared as sets (each element of one side has a
/// same element on the other).
pub fn param_container_same(
    a: &ParamContainer,
    b: &ParamContainer,
    config: &BaseDiffConfig,
) -> bool {
    sets_same(&a.param_group_ptrs, &b.param_group_ptrs, |p, q| {
        param_group_same(p, q, config)
    }) && sets_same(&a.cv_params, &b.cv_params, |p, q| {
        cv_param_same(p, q, config)
    }) && sets_same(&a.user_params, &b.user_params, user_param_same)
}

/// pwiz `vector_diff_diff`/`vector_diff_deep` emptiness: every element of each
/// side has a same element on the other side.
fn sets_same<T>(x: &[T], y: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    x.iter().all(|i| y.iter().any(|j| same(i, j))) && y.iter().all(|j| x.iter().any(|i| same(j, i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_rules() {
        let c = BaseDiffConfig::default();
        assert!(cv_param_value_same("420", "420", &c));
        assert!(cv_param_value_same("007", "7", &c));
        assert!(!cv_param_value_same("1a", "1b", &c));
        assert!(cv_param_value_same("1.0000001", "1.0000002", &c));
        assert!(!cv_param_value_same("1.00001", "1.00002", &c));
        assert!(!cv_param_value_same("1.0E5", "100000", &c));
        assert!(cv_param_value_same("1.0e5", "100000.0", &c));
        assert!(!cv_param_value_same("abc", "abd", &c));
    }

    #[test]
    fn sigfig_examples() {
        // examples from pwiz round.hpp comments
        assert!((sigfig(1.23456, 2) - 1.2).abs() < 1e-6);
        assert!((sigfig(1.23456, 5) - 1.2346).abs() < 1e-6);
        assert!((sigfig(0.000123456, 2) - 0.00012).abs() < 1e-9);
        assert!((roundto(2.15, 1) - 2.2).abs() < 1e-9);
        assert!((roundto(-1.475, 2) + 1.48).abs() < 1e-9);
    }
}
