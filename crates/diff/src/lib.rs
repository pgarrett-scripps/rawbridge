// Ported from ProteoWizard pwiz/data/msdata/Diff.hpp, Diff.cpp, pwiz/data/common/diff_std.hpp,
// diff_std.cpp and pwiz/utility/math/round.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Semantic diff of two [`MSData`] documents, as pwiz's `Diff<MSData, DiffConfig>`
//! and the `msdiff` tool compute it.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `BaseDiffConfig`, `msdata::DiffConfig` | [`DiffConfig`] |
//! | `Diff<object_type, DiffConfig>` | [`Diff`] (`a_b`, `b_a`; `operator bool` = [`Diff::is_different`]) |
//! | `diff_impl::diff(a, b, a_b, b_a, config)` | [`Diffable::diff`] |
//! | `diff_impl::diff(SpectrumList, ...)` | [`diff_spectrum_list`] |
//! | `diff_impl::diff(ChromatogramList, ...)` | [`diff_chromatogram_list`] |
//! | `operator<<(ostream&, Diff<MSData, DiffConfig>)` | `Display` for [`DiffReport`] |
//! | `TextWriter` | [`rawbridge_formats::text::TextWriter`] (shared with msconvert `--text`) |
//! | `pwiz_tools/commandline/msdiff.cpp` | [`msdiff`] and the `msc-msdiff` binary |
//!
//! A diff computes the set differences a\b and b\a. The results are objects of
//! the compared type that hold only what differs (plus ids for context), so
//! "different" means one of them is not `empty()`, exactly as in pwiz.
//!
//! Where pwiz throws (array-type mismatch with equal total array count, list
//! access failures), the functions here return an error.

#![warn(missing_docs)]

pub mod msdiff;

use rawbridge_cv::{CV, CVID, CVID_Unknown};
use rawbridge_msdata::model::lexical::{LexicalCast, LexicalString, strtod};
use rawbridge_msdata::model::*;
use std::fmt;
use std::sync::Arc;

/// pwiz `msdata::DiffConfig` (including the `BaseDiffConfig` fields). Defaults are pwiz's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffConfig {
    /// Floating-point precision: relative tolerance for binary data arrays, and
    /// `max(1, |log10(precision)|)` significant figures for numeric cvParam values
    /// (pwiz default 1e-6).
    pub precision: f64,
    /// pwiz `partialDiffOK`. Only identdata's Diff reads it; msdata Diff ignores it.
    pub partial_diff_ok: bool,
    /// Ignore software versions, CV versions, mzML version and trailing `x.y.z` in paramGroup ids.
    pub ignore_versions: bool,
    /// Ignore members of SpectrumIdentity and ChromatogramIdentity (id, index).
    pub ignore_identity: bool,
    /// Ignore all file-level metadata and most scan-level metadata: compare
    /// binary data plus msLevel-type important metadata (defaultArrayLength,
    /// precursor selected ions, products' presence).
    pub ignore_metadata: bool,
    /// Compare only the first two binary data arrays (ignore mobility, charge, noise, ...).
    pub ignore_extra_binary_data_arrays: bool,
    /// Do not compare spectra.
    pub ignore_spectra: bool,
    /// Do not compare chromatograms.
    pub ignore_chromatograms: bool,
    /// Do not compare data processing.
    pub ignore_data_processing: bool,
    /// msconvert-rs extension, not in pwiz: stricter equality for parity tier A.
    ///
    /// - Floating values (array elements and numeric cvParam values, parsed as
    ///   f64 at any magnitude) differ when `|a-b| > strict_absolute_tolerance`
    ///   and `|a-b| / max(|a|,|b|) > precision`; NaN differs from any number
    ///   (two NaNs are equal), so negative values and values near zero are
    ///   compared properly.
    /// - Integer array elements differ on any difference.
    /// - Vectors (params, scans, precursors, selected ions, lists...) are
    ///   compared position by position, so reordering and duplicates count.
    ///
    /// With `strict == false` the semantics are pwiz's, unchanged.
    pub strict: bool,
    /// Absolute floor for strict floating comparisons (default 1e-12).
    pub strict_absolute_tolerance: f64,
}

impl Default for DiffConfig {
    fn default() -> Self {
        DiffConfig {
            precision: 1e-6,
            partial_diff_ok: false,
            ignore_versions: false,
            ignore_identity: false,
            ignore_metadata: false,
            ignore_extra_binary_data_arrays: false,
            ignore_spectra: false,
            ignore_chromatograms: false,
            ignore_data_processing: false,
            strict: false,
            strict_absolute_tolerance: 1e-12,
        }
    }
}

impl DiffConfig {
    /// Default config in strict mode (see [`DiffConfig::strict`]).
    pub fn strict() -> Self {
        DiffConfig {
            strict: true,
            ..Default::default()
        }
    }

    /// True iff a binary-data difference measure exceeds the precision:
    /// pwiz's `measure > precision + epsilon`, or `measure > precision` in strict mode.
    fn exceeds(&self, measure: f64) -> bool {
        if self.strict {
            measure > self.precision
        } else {
            measure > self.precision + f64::EPSILON
        }
    }

    /// Default config with the given precision.
    pub fn with_precision(precision: f64) -> Self {
        DiffConfig {
            precision,
            ..Default::default()
        }
    }
}

/// A type pwiz can diff: `diff_impl::diff(a, b, a_b, b_a, config)` plus `empty()`.
pub trait Diffable: Default {
    /// Writes a\b into `a_b` and b\a into `b_a`. pwiz: `diff_impl::diff`.
    fn diff(a: &Self, b: &Self, a_b: &mut Self, b_a: &mut Self, config: &DiffConfig) -> Result<()>;
    /// pwiz `empty()` of the result object.
    fn diff_empty(&self) -> bool;
}

/// pwiz `Diff<object_type, DiffConfig>`: the two set differences.
#[derive(Debug, Default)]
pub struct Diff<T> {
    /// a\b
    pub a_b: T,
    /// b\a
    pub b_a: T,
}

impl<T: Diffable> Diff<T> {
    /// pwiz `Diff(a, b, config)`.
    pub fn new(a: &T, b: &T, config: &DiffConfig) -> Result<Self> {
        let mut d = Diff {
            a_b: T::default(),
            b_a: T::default(),
        };
        T::diff(a, b, &mut d.a_b, &mut d.b_a, config)?;
        Ok(d)
    }

    /// pwiz `operator bool`: true iff a\b or b\a is non-empty (the objects differ).
    pub fn is_different(&self) -> bool {
        !(self.a_b.diff_empty() && self.b_a.diff_empty())
    }
}

/// The result of diffing two documents (pwiz `Diff<MSData, DiffConfig>`).
/// Its `Display` is msdiff's output.
pub type DiffReport = Diff<MSData>;

/// Diffs two documents. pwiz: `Diff<MSData, DiffConfig>(a, b, config)`.
pub fn diff_msdata(a: &MSData, b: &MSData, config: &DiffConfig) -> Result<DiffReport> {
    Diff::new(a, b, config)
}

// ---------------------------------------------------------------------------
// pwiz/utility/math/round.hpp
// ---------------------------------------------------------------------------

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

/// pwiz `pwiz::math::sigfig` (pwiz holds the power of ten in a `float`).
pub fn sigfig(x: f64, sig_figs: i32) -> f64 {
    if x == 0.0 || x.is_infinite() || x.is_nan() {
        return x;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    let powers = 10f64.powf(x.log10().floor() + 1.0) as f32 as f64;
    sign * roundto(x / powers, sig_figs) * powers
}

// ---------------------------------------------------------------------------
// diff_std: primitives
// ---------------------------------------------------------------------------

/// `diff_string`.
fn diff_string(a: &str, b: &str, a_b: &mut String, b_a: &mut String) {
    a_b.clear();
    b_a.clear();
    if a != b {
        a_b.push_str(a);
        b_a.push_str(b);
    }
}

/// `diff_ids`: like `diff_string`, but with `ignoreVersions` strings that
/// differ only in a trailing `x.y.z` are the same.
fn diff_ids(a: &str, b: &str, a_b: &mut String, b_a: &mut String, config: &DiffConfig) {
    if config.ignore_versions && a != b {
        let trailing = |s: &str| -> (i64, usize) {
            let bytes = s.as_bytes();
            let mut i = bytes.len() as i64;
            let mut ndots = 0;
            loop {
                i -= 1;
                if i < 0 {
                    break;
                }
                let c = bytes[i as usize];
                if c == b'.' {
                    ndots += 1;
                } else if !c.is_ascii_digit() {
                    break;
                }
            }
            (i, ndots)
        };
        let (aa, ndotsa) = trailing(a);
        let (bb, ndotsb) = trailing(b);
        if ndotsa == 2
            && ndotsb == 2
            && bb > 0
            && aa > 0
            && a.as_bytes()[..aa as usize] == b.as_bytes()[..bb as usize]
        {
            return;
        }
    }
    diff_string(a, b, a_b, b_a);
}

/// `diff_integral`.
fn diff_integral<T: PartialEq + Copy + Default>(a: T, b: T, a_b: &mut T, b_a: &mut T) {
    *a_b = T::default();
    *b_a = T::default();
    if a != b {
        *a_b = a;
        *b_a = b;
    }
}

/// `diff(CVID)`.
fn diff_cvid(a: CVID, b: CVID, a_b: &mut CVID, b_a: &mut CVID) {
    if a != b {
        *a_b = a;
        *b_a = b;
    } else {
        *a_b = CVID_Unknown;
        *b_a = CVID_Unknown;
    }
}

/// `diff_floating<double>`: returns `(a_b, b_a)`, both `|a-b|` when the
/// values differ at `max(1, |log10(precision)|)` significant figures, else 0.
fn diff_floating(a: f64, b: f64, config: &DiffConfig) -> (f64, f64) {
    let sig_figs = 1.max(x86_double_to_int(config.precision.log10().abs()));
    let a_sig = sigfig(a, sig_figs);
    let b_sig = sigfig(b, sig_figs);
    if (a_sig - b_sig).abs() > f64::EPSILON {
        ((a - b).abs(), (a - b).abs())
    } else {
        (0.0, 0.0)
    }
}

/// C++ `(int)x` as compiled by MSVC for x86-64 (`cvttsd2si`): truncation, and
/// `INT_MIN` for NaN, infinities and out-of-range values. So `-p 0` (log10 is
/// -inf) and negative precisions (log10 is NaN) give 1 significant figure in pwiz.
fn x86_double_to_int(x: f64) -> i32 {
    if x.is_finite() && x > i32::MIN as f64 - 1.0 && x < i32::MAX as f64 + 1.0 {
        x as i32
    } else {
        i32::MIN
    }
}

/// Strict floating comparison (see [`DiffConfig::strict`]): the relative
/// difference `|a-b| / max(|a|,|b|)`, 0 when within the absolute tolerance or
/// both NaN, and `f64::MAX` for NaN against a number or a non-finite ratio.
fn strict_measure(a: f64, b: f64, config: &DiffConfig) -> f64 {
    if a.is_nan() || b.is_nan() {
        return if a.is_nan() && b.is_nan() {
            0.0
        } else {
            f64::MAX
        };
    }
    if a == b {
        return 0.0;
    }
    let d = (a - b).abs();
    if d <= config.strict_absolute_tolerance {
        return 0.0;
    }
    let m = d / a.abs().max(b.abs());
    if m.is_finite() { m } else { f64::MAX }
}

/// Full-string f64 parse for strict cvParam values.
fn strict_parse(s: &str) -> Option<f64> {
    let (v, n) = strtod(s);
    (n > 0 && n == s.len() && !s.starts_with(|c: char| c.is_ascii_whitespace())).then_some(v)
}

/// `lexical_cast<int>(str, success)` (Windows `(int)strtol`).
fn int_with_success(s: &str) -> Option<i32> {
    i32::lexical_cast(s).ok()
}

/// `lexical_cast<double>(str, success)`.
fn double_with_success(s: &str) -> Option<f64> {
    let (v, n) = strtod(s);
    if v == 0.0 && n == 0 { None } else { Some(v) }
}

impl Diffable for CV {
    fn diff(a: &CV, b: &CV, a_b: &mut CV, b_a: &mut CV, config: &DiffConfig) -> Result<()> {
        diff_string(&a.uri, &b.uri, &mut a_b.uri, &mut b_a.uri);
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        diff_string(
            &a.full_name,
            &b.full_name,
            &mut a_b.full_name,
            &mut b_a.full_name,
        );
        if !config.ignore_versions {
            diff_string(&a.version, &b.version, &mut a_b.version, &mut b_a.version);
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for CVParam {
    fn diff(
        a: &CVParam,
        b: &CVParam,
        a_b: &mut CVParam,
        b_a: &mut CVParam,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_cvid(a.cvid, b.cvid, &mut a_b.cvid, &mut b_a.cvid);

        if a.value == b.value {
            a_b.value.clear();
            b_a.value.clear();
        } else if config.strict {
            match (strict_parse(&a.value), strict_parse(&b.value)) {
                (Some(x), Some(y)) => {
                    if strict_measure(x, y, config) > config.precision {
                        let d = (x - y).abs().lexical_string();
                        a_b.value = d.clone();
                        b_a.value = d;
                    } else {
                        a_b.value.clear();
                        b_a.value.clear();
                    }
                }
                _ => diff_string(&a.value, &b.value, &mut a_b.value, &mut b_a.value),
            }
        } else {
            let mut as_string = false;
            let float_like = |s: &str| s.contains(['.', 'e', 'E']);
            if !float_like(&a.value) && !float_like(&b.value) {
                // compare as ints if possible
                match (int_with_success(&a.value), int_with_success(&b.value)) {
                    (Some(ia), Some(ib)) => {
                        if ia != ib {
                            a_b.value = ia.lexical_string();
                            b_a.value = ib.lexical_string();
                        } else {
                            // watch for something like "1a" vs "1b"
                            let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
                            if digits(&a.value) && digits(&b.value) {
                                a_b.value.clear();
                                b_a.value.clear();
                            } else {
                                as_string = true;
                            }
                        }
                    }
                    _ => as_string = true,
                }
            } else if a.value.bytes().all(|c| b"01234567890.e-".contains(&c))
                && b.value.bytes().all(|c| b"01234567890.e-".contains(&c))
            {
                // use precision to compare floating point values
                match (double_with_success(&a.value), double_with_success(&b.value)) {
                    (Some(x), Some(y)) => {
                        let (ab, ba) = diff_floating(x, y, config);
                        if ab != 0.0 || ba != 0.0 {
                            a_b.value = ab.lexical_string();
                            b_a.value = ba.lexical_string();
                        } else {
                            a_b.value.clear();
                            b_a.value.clear();
                        }
                    }
                    _ => as_string = true,
                }
            } else {
                as_string = true;
            }
            if as_string {
                diff_string(&a.value, &b.value, &mut a_b.value, &mut b_a.value);
            }
        }
        diff_cvid(a.units, b.units, &mut a_b.units, &mut b_a.units);

        // provide names for context
        if !a_b.empty() && a_b.cvid == CVID_Unknown {
            a_b.cvid = a.cvid;
        }
        if !b_a.empty() && b_a.cvid == CVID_Unknown {
            b_a.cvid = b.cvid;
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for UserParam {
    fn diff(
        a: &UserParam,
        b: &UserParam,
        a_b: &mut UserParam,
        b_a: &mut UserParam,
        _config: &DiffConfig,
    ) -> Result<()> {
        diff_string(&a.name, &b.name, &mut a_b.name, &mut b_a.name);
        diff_string(&a.value, &b.value, &mut a_b.value, &mut b_a.value);
        diff_string(&a.type_, &b.type_, &mut a_b.type_, &mut b_a.type_);
        diff_cvid(a.units, b.units, &mut a_b.units, &mut b_a.units);

        // provide names for context
        if !a_b.empty() && a_b.name.is_empty() {
            a_b.name = a.name.clone();
        }
        if !b_a.empty() && b_a.name.is_empty() {
            b_a.name = b.name.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ParamContainer {
    fn diff(
        a: &ParamContainer,
        b: &ParamContainer,
        a_b: &mut ParamContainer,
        b_a: &mut ParamContainer,
        config: &DiffConfig,
    ) -> Result<()> {
        vector_diff_deep(
            &a.param_group_ptrs,
            &b.param_group_ptrs,
            &mut a_b.param_group_ptrs,
            &mut b_a.param_group_ptrs,
            config,
        )?;
        vector_diff_diff(
            &a.cv_params,
            &b.cv_params,
            &mut a_b.cv_params,
            &mut b_a.cv_params,
            config,
        )?;
        vector_diff_diff(
            &a.user_params,
            &b.user_params,
            &mut a_b.user_params,
            &mut b_a.user_params,
            config,
        )
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ParamGroup {
    fn diff(
        a: &ParamGroup,
        b: &ParamGroup,
        a_b: &mut ParamGroup,
        b_a: &mut ParamGroup,
        config: &DiffConfig,
    ) -> Result<()> {
        ParamContainer::diff(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_ids(&a.id, &b.id, &mut a_b.id, &mut b_a.id, config);
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

/// `diff(ParamContainer)` on the embedded params of a ParamContainer-derived type.
fn diff_params(
    a: &ParamContainer,
    b: &ParamContainer,
    a_b: &mut ParamContainer,
    b_a: &mut ParamContainer,
    config: &DiffConfig,
) -> Result<()> {
    ParamContainer::diff(a, b, a_b, b_a, config)
}

/// Types pwiz diffs as a plain `ParamContainer` (derived class, no own fields compared).
macro_rules! param_container_diffable {
    ($($t:ty),*) => {$(
        impl Diffable for $t {
            fn diff(a: &Self, b: &Self, a_b: &mut Self, b_a: &mut Self, config: &DiffConfig) -> Result<()> {
                diff_params(&a.params, &b.params, &mut a_b.params, &mut b_a.params, config)
            }
            fn diff_empty(&self) -> bool {
                self.params.empty()
            }
        }
    )*};
}

param_container_diffable!(
    FileContent,
    Contact,
    Target,
    SelectedIon,
    IsolationWindow,
    Activation,
    ScanWindow
);

// ---------------------------------------------------------------------------
// diff_std: containers
// ---------------------------------------------------------------------------

/// True iff `Diff<T>(a, b)` is empty (pwiz `Same`/`SameDeep`).
fn same<T: Diffable>(a: &T, b: &T, config: &DiffConfig) -> Result<bool> {
    let mut a_b = T::default();
    let mut b_a = T::default();
    T::diff(a, b, &mut a_b, &mut b_a, config)?;
    Ok(a_b.diff_empty() && b_a.diff_empty())
}

fn contains_same<T: Diffable>(x: &T, list: &[T], config: &DiffConfig) -> Result<bool> {
    for y in list {
        if same(x, y, config)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `vector_diff_diff`: set differences of two vectors, using diff on each object.
fn vector_diff_diff<T: Diffable + Clone>(
    a: &[T],
    b: &[T],
    a_b: &mut Vec<T>,
    b_a: &mut Vec<T>,
    config: &DiffConfig,
) -> Result<()> {
    a_b.clear();
    b_a.clear();
    if config.strict {
        return ordered_diff(a, b, a_b, b_a, |x, y| same(x, y, config));
    }
    for x in a {
        if !contains_same(x, b, config)? {
            a_b.push(x.clone());
        }
    }
    for y in b {
        if !contains_same(y, a, config)? {
            b_a.push(y.clone());
        }
    }
    Ok(())
}

/// Strict-mode vector comparison: position by position; unmatched positions
/// (including extra elements of the longer side) go to the results.
fn ordered_diff<T: Clone>(
    a: &[T],
    b: &[T],
    a_b: &mut Vec<T>,
    b_a: &mut Vec<T>,
    same: impl Fn(&T, &T) -> Result<bool>,
) -> Result<()> {
    for i in 0..a.len().max(b.len()) {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => {
                if !same(x, y)? {
                    a_b.push(x.clone());
                    b_a.push(y.clone());
                }
            }
            (Some(x), None) => a_b.push(x.clone()),
            (None, Some(y)) => b_a.push(y.clone()),
            (None, None) => {}
        }
    }
    Ok(())
}

/// `vector_diff_deep`: set differences of two vectors of shared pointers (deep compare).
fn vector_diff_deep<T: Diffable>(
    a: &[Arc<T>],
    b: &[Arc<T>],
    a_b: &mut Vec<Arc<T>>,
    b_a: &mut Vec<Arc<T>>,
    config: &DiffConfig,
) -> Result<()> {
    a_b.clear();
    b_a.clear();
    if config.strict {
        return ordered_diff(a, b, a_b, b_a, |x, y| same(x.as_ref(), y.as_ref(), config));
    }
    let mut quick = *config;
    quick.partial_diff_ok = true;
    let found = |x: &T, list: &[Arc<T>]| -> Result<bool> {
        for y in list {
            if same(x, y.as_ref(), &quick)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    for x in a {
        if !found(x, b)? {
            a_b.push(x.clone());
        }
    }
    for y in b {
        if !found(y, a)? {
            b_a.push(y.clone());
        }
    }
    Ok(())
}

/// `ptr_diff`: diff of two optional shared objects; a missing object is
/// compared as a default-constructed one, and an empty result is `None`.
fn ptr_diff<T: Diffable>(
    a: &Option<Arc<T>>,
    b: &Option<Arc<T>>,
    a_b: &mut Option<Arc<T>>,
    b_a: &mut Option<Arc<T>>,
    config: &DiffConfig,
) -> Result<()> {
    if a.is_none() && b.is_none() {
        return Ok(());
    }
    let default_a;
    let default_b;
    let a_ref = match a {
        Some(x) => x.as_ref(),
        None => {
            default_a = T::default();
            &default_a
        }
    };
    let b_ref = match b {
        Some(x) => x.as_ref(),
        None => {
            default_b = T::default();
            &default_b
        }
    };
    let mut ab = T::default();
    let mut ba = T::default();
    T::diff(a_ref, b_ref, &mut ab, &mut ba, config)?;
    *a_b = if ab.diff_empty() {
        None
    } else {
        Some(Arc::new(ab))
    };
    *b_a = if ba.diff_empty() {
        None
    } else {
        Some(Arc::new(ba))
    };
    Ok(())
}

// ---------------------------------------------------------------------------
// Diff.cpp: msdata types
// ---------------------------------------------------------------------------

impl Diffable for SourceFile {
    fn diff(
        a: &SourceFile,
        b: &SourceFile,
        a_b: &mut SourceFile,
        b_a: &mut SourceFile,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        diff_string(&a.name, &b.name, &mut a_b.name, &mut b_a.name);
        diff_string(
            &a.location,
            &b.location,
            &mut a_b.location,
            &mut b_a.location,
        );
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for FileDescription {
    fn diff(
        a: &FileDescription,
        b: &FileDescription,
        a_b: &mut FileDescription,
        b_a: &mut FileDescription,
        config: &DiffConfig,
    ) -> Result<()> {
        FileContent::diff(
            &a.file_content,
            &b.file_content,
            &mut a_b.file_content,
            &mut b_a.file_content,
            config,
        )?;
        vector_diff_deep(
            &a.source_file_ptrs,
            &b.source_file_ptrs,
            &mut a_b.source_file_ptrs,
            &mut b_a.source_file_ptrs,
            config,
        )?;
        vector_diff_diff(
            &a.contacts,
            &b.contacts,
            &mut a_b.contacts,
            &mut b_a.contacts,
            config,
        )
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Sample {
    fn diff(
        a: &Sample,
        b: &Sample,
        a_b: &mut Sample,
        b_a: &mut Sample,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        diff_string(&a.name, &b.name, &mut a_b.name, &mut b_a.name);
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Component {
    /// pwiz diffs the component type into discarded locals, so a type
    /// difference alone does not make components different.
    fn diff(
        a: &Component,
        b: &Component,
        a_b: &mut Component,
        b_a: &mut Component,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_integral(a.order, b.order, &mut a_b.order, &mut b_a.order);
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ComponentList {
    fn diff(
        a: &ComponentList,
        b: &ComponentList,
        a_b: &mut ComponentList,
        b_a: &mut ComponentList,
        config: &DiffConfig,
    ) -> Result<()> {
        vector_diff_diff(&a.0, &b.0, &mut a_b.0, &mut b_a.0, config)
    }
    fn diff_empty(&self) -> bool {
        self.is_empty()
    }
}

impl Diffable for Software {
    fn diff(
        a: &Software,
        b: &Software,
        a_b: &mut Software,
        b_a: &mut Software,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        if !config.ignore_versions {
            diff_string(&a.version, &b.version, &mut a_b.version, &mut b_a.version);
        }
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for InstrumentConfiguration {
    fn diff(
        a: &InstrumentConfiguration,
        b: &InstrumentConfiguration,
        a_b: &mut InstrumentConfiguration,
        b_a: &mut InstrumentConfiguration,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        ComponentList::diff(
            &a.component_list,
            &b.component_list,
            &mut a_b.component_list,
            &mut b_a.component_list,
            config,
        )?;
        ptr_diff(
            &a.software_ptr,
            &b.software_ptr,
            &mut a_b.software_ptr,
            &mut b_a.software_ptr,
            config,
        )?;
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ProcessingMethod {
    fn diff(
        a: &ProcessingMethod,
        b: &ProcessingMethod,
        a_b: &mut ProcessingMethod,
        b_a: &mut ProcessingMethod,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        diff_integral(a.order, b.order, &mut a_b.order, &mut b_a.order);
        ptr_diff(
            &a.software_ptr,
            &b.software_ptr,
            &mut a_b.software_ptr,
            &mut b_a.software_ptr,
            config,
        )
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for DataProcessing {
    fn diff(
        a: &DataProcessing,
        b: &DataProcessing,
        a_b: &mut DataProcessing,
        b_a: &mut DataProcessing,
        config: &DiffConfig,
    ) -> Result<()> {
        if config.ignore_data_processing {
            return Ok(());
        }
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        vector_diff_diff(
            &a.processing_methods,
            &b.processing_methods,
            &mut a_b.processing_methods,
            &mut b_a.processing_methods,
            config,
        )?;
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ScanSettings {
    fn diff(
        a: &ScanSettings,
        b: &ScanSettings,
        a_b: &mut ScanSettings,
        b_a: &mut ScanSettings,
        config: &DiffConfig,
    ) -> Result<()> {
        diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
        vector_diff_deep(
            &a.source_file_ptrs,
            &b.source_file_ptrs,
            &mut a_b.source_file_ptrs,
            &mut b_a.source_file_ptrs,
            config,
        )?;
        vector_diff_diff(
            &a.targets,
            &b.targets,
            &mut a_b.targets,
            &mut b_a.targets,
            config,
        )?;
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Precursor {
    fn diff(
        a: &Precursor,
        b: &Precursor,
        a_b: &mut Precursor,
        b_a: &mut Precursor,
        config: &DiffConfig,
    ) -> Result<()> {
        *a_b = Precursor::default();
        *b_a = Precursor::default();

        // important scan metadata
        vector_diff_diff(
            &a.selected_ions,
            &b.selected_ions,
            &mut a_b.selected_ions,
            &mut b_a.selected_ions,
            config,
        )?;

        if !config.ignore_metadata {
            if !config.ignore_identity {
                diff_string(
                    &a.spectrum_id,
                    &b.spectrum_id,
                    &mut a_b.spectrum_id,
                    &mut b_a.spectrum_id,
                );
            }
            IsolationWindow::diff(
                &a.isolation_window,
                &b.isolation_window,
                &mut a_b.isolation_window,
                &mut b_a.isolation_window,
                config,
            )?;
            Activation::diff(
                &a.activation,
                &b.activation,
                &mut a_b.activation,
                &mut b_a.activation,
                config,
            )?;
            diff_params(
                &a.params,
                &b.params,
                &mut a_b.params,
                &mut b_a.params,
                config,
            )?;
        }

        if !a_b.empty() || !b_a.empty() {
            a_b.spectrum_id = a.spectrum_id.clone();
            b_a.spectrum_id = b.spectrum_id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Product {
    fn diff(
        a: &Product,
        b: &Product,
        a_b: &mut Product,
        b_a: &mut Product,
        config: &DiffConfig,
    ) -> Result<()> {
        *a_b = Product::default();
        *b_a = Product::default();
        if !config.ignore_metadata {
            IsolationWindow::diff(
                &a.isolation_window,
                &b.isolation_window,
                &mut a_b.isolation_window,
                &mut b_a.isolation_window,
                config,
            )?;
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Scan {
    fn diff(a: &Scan, b: &Scan, a_b: &mut Scan, b_a: &mut Scan, config: &DiffConfig) -> Result<()> {
        ptr_diff(
            &a.instrument_configuration_ptr,
            &b.instrument_configuration_ptr,
            &mut a_b.instrument_configuration_ptr,
            &mut b_a.instrument_configuration_ptr,
            config,
        )?;
        vector_diff_diff(
            &a.scan_windows,
            &b.scan_windows,
            &mut a_b.scan_windows,
            &mut b_a.scan_windows,
            config,
        )?;
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )?;
        if !a_b.empty() || !b_a.empty() {
            a_b.instrument_configuration_ptr = a.instrument_configuration_ptr.clone();
            b_a.instrument_configuration_ptr = b.instrument_configuration_ptr.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for ScanList {
    fn diff(
        a: &ScanList,
        b: &ScanList,
        a_b: &mut ScanList,
        b_a: &mut ScanList,
        config: &DiffConfig,
    ) -> Result<()> {
        vector_diff_diff(&a.scans, &b.scans, &mut a_b.scans, &mut b_a.scans, config)?;
        diff_params(
            &a.params,
            &b.params,
            &mut a_b.params,
            &mut b_a.params,
            config,
        )
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

// ---------------------------------------------------------------------------
// Binary data arrays
// ---------------------------------------------------------------------------

const USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE: &str = "Binary data array difference";
const USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE_AT_INDEX: &str =
    "Binary data array difference at index";
const USER_PARAM_NAME_MAX_BINARY_DATA_ARRAY_DIFFERENCE: &str =
    "Maximum binary data array difference";

/// The parts of `BinaryDataArray` / `IntegerDataArray` that `diffBinaryDataArray` uses.
trait DataArray: Diffable + Clone + std::ops::DerefMut<Target = ParamContainer> {
    /// pwiz `value_type` (double or int64_t).
    type Value: Copy + PartialOrd + Default + LexicalString + LexicalCast;
    fn params(&self) -> &ParamContainer;
    fn params_mut(&mut self) -> &mut ParamContainer;
    fn dp(&self) -> &Option<DataProcessingPtr>;
    fn dp_mut(&mut self) -> &mut Option<DataProcessingPtr>;
    fn values(&self) -> &[Self::Value];
    /// `fabs(*i - *j) / denominator` assigned to `value_type`.
    fn relative(a: Self::Value, b: Self::Value, config: &DiffConfig) -> Self::Value;
    /// `value > config.precision + numeric_limits<value_type>::epsilon()`.
    fn exceeds(value: Self::Value, config: &DiffConfig) -> bool;
}

/// `std::min(a, b)`: `(b < a) ? b : a`.
fn std_min<T: PartialOrd + Copy>(a: T, b: T) -> T {
    if b < a { b } else { a }
}

impl DataArray for BinaryDataArray {
    type Value = f64;
    fn params(&self) -> &ParamContainer {
        &self.params
    }
    fn params_mut(&mut self) -> &mut ParamContainer {
        &mut self.params
    }
    fn dp(&self) -> &Option<DataProcessingPtr> {
        &self.data_processing_ptr
    }
    fn dp_mut(&mut self) -> &mut Option<DataProcessingPtr> {
        &mut self.data_processing_ptr
    }
    fn values(&self) -> &[f64] {
        &self.data
    }
    fn relative(a: f64, b: f64, config: &DiffConfig) -> f64 {
        if config.strict {
            return strict_measure(a, b, config);
        }
        let mut denominator = std_min(a, b);
        if denominator == 0.0 {
            denominator = 1.0;
        }
        (a - b).abs() / denominator
    }
    fn exceeds(value: f64, config: &DiffConfig) -> bool {
        config.exceeds(value)
    }
}

impl DataArray for IntegerDataArray {
    type Value = i64;
    fn params(&self) -> &ParamContainer {
        &self.params
    }
    fn params_mut(&mut self) -> &mut ParamContainer {
        &mut self.params
    }
    fn dp(&self) -> &Option<DataProcessingPtr> {
        &self.data_processing_ptr
    }
    fn dp_mut(&mut self) -> &mut Option<DataProcessingPtr> {
        &mut self.data_processing_ptr
    }
    fn values(&self) -> &[i64] {
        &self.data
    }
    /// Integer arithmetic as in pwiz: `fabs(int64)` promotes to double, and the
    /// quotient is truncated back to int64.
    /// Strict mode: 1 for any difference, else 0.
    fn relative(a: i64, b: i64, config: &DiffConfig) -> i64 {
        if config.strict {
            return i64::from(a != b);
        }
        let mut denominator = std_min(a, b);
        if denominator == 0 {
            denominator = 1;
        }
        ((a.wrapping_sub(b) as f64).abs() / denominator as f64) as i64
    }
    fn exceeds(value: i64, config: &DiffConfig) -> bool {
        if config.strict {
            return value > 0;
        }
        // numeric_limits<int64_t>::epsilon() is 0
        value as f64 > config.precision
    }
}

/// `maxdiff_and_index`: index and magnitude of the largest relative difference.
fn maxdiff_and_index<A: DataArray>(
    a: &[A::Value],
    b: &[A::Value],
    config: &DiffConfig,
) -> Result<(usize, A::Value)> {
    if a.len() != b.len() {
        return Err(Error::runtime("[Diff::maxdiff()] Sizes differ."));
    }
    let mut max = (0usize, A::Value::default());
    for (k, (&x, &y)) in a.iter().zip(b).enumerate() {
        let current = A::relative(x, y, config);
        if max.1 < current {
            max = (k, current);
        }
    }
    Ok(max)
}

/// `diffBinaryDataArray`.
fn diff_binary_data_array<A: DataArray>(
    a: &A,
    b: &A,
    a_b: &mut A,
    b_a: &mut A,
    config: &DiffConfig,
) -> Result<()> {
    if !config.ignore_metadata {
        ptr_diff(a.dp(), b.dp(), a_b.dp_mut(), b_a.dp_mut(), config)?;
        diff_params(
            a.params(),
            b.params(),
            a_b.params_mut(),
            b_a.params_mut(),
            config,
        )?;
    }

    if a.values().len() != b.values().len() {
        a_b.params_mut().user_params.push(UserParam::named(format!(
            "Binary data array size: {}",
            a.values().len()
        )));
        b_a.params_mut().user_params.push(UserParam::named(format!(
            "Binary data array size: {}",
            b.values().len()
        )));
    } else {
        let max = maxdiff_and_index::<A>(a.values(), b.values(), config)?;
        if A::exceeds(max.1, config) {
            push_difference(a_b, b_a, max.1.lexical_string(), max.0, "xsd:float");
        }
    }

    // provide context
    if !a_b.diff_empty() || !b_a.diff_empty() {
        a_b.params_mut().cv_params = a.params().cv_params.clone();
        b_a.params_mut().cv_params = b.params().cv_params.clone();
    }
    Ok(())
}

/// Pushes the "Binary data array difference" and "... at index" userParams to both sides.
fn push_difference<P: std::ops::DerefMut<Target = ParamContainer>>(
    a_b: &mut P,
    b_a: &mut P,
    value: String,
    index: usize,
    type_: &str,
) {
    let d = UserParam::new(
        USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE,
        value,
        type_,
        CVID_Unknown,
    );
    a_b.user_params.push(d.clone());
    b_a.user_params.push(d);
    let i = UserParam::new(
        USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE_AT_INDEX,
        index.lexical_string(),
        type_,
        CVID_Unknown,
    );
    a_b.user_params.push(i.clone());
    b_a.user_params.push(i);
}

impl Diffable for BinaryDataArray {
    fn diff(a: &Self, b: &Self, a_b: &mut Self, b_a: &mut Self, config: &DiffConfig) -> Result<()> {
        diff_binary_data_array(a, b, a_b, b_a, config)
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for IntegerDataArray {
    fn diff(a: &Self, b: &Self, a_b: &mut Self, b_a: &mut Self, config: &DiffConfig) -> Result<()> {
        diff_binary_data_array(a, b, a_b, b_a, config)
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

/// `diff(vector<BinaryDataArrayPtrType>)`: pairwise diff; tracks the largest
/// "Binary data array difference" in `max_precision_diff`.
fn diff_array_vector<A: DataArray>(
    a: &[Arc<A>],
    b: &[Arc<A>],
    a_b: &mut Vec<Arc<A>>,
    b_a: &mut Vec<Arc<A>>,
    config: &DiffConfig,
    max_precision_diff: &mut (usize, A::Value),
) -> Result<()> {
    if a.len() != b.len() {
        return Err(Error::runtime(
            "[Diff::diff(vector<BinaryDataArrayPtr>)] Sizes differ.",
        ));
    }
    a_b.clear();
    b_a.clear();
    for (x, y) in a.iter().zip(b) {
        let mut temp_a_b = A::default();
        let mut temp_b_a = A::default();
        A::diff(x, y, &mut temp_a_b, &mut temp_b_a, config)?;
        if !temp_a_b.diff_empty() || !temp_b_a.diff_empty() {
            let up = temp_a_b
                .params()
                .user_param(USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE);
            if !up.empty() {
                let max = A::Value::lexical_cast(&up.value)?;
                if max > max_precision_diff.1 {
                    let at = temp_a_b
                        .params()
                        .user_param(USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE_AT_INDEX);
                    max_precision_diff.0 = usize::lexical_cast(&at.value)?;
                    max_precision_diff.1 = max;
                }
            }
            a_b.push(Arc::new(temp_a_b));
            b_a.push(Arc::new(temp_b_a));
        }
    }
    Ok(())
}

/// `diff_index`.
fn diff_index(a: usize, b: usize, a_b: &mut usize, b_a: &mut usize) {
    if a != b {
        *a_b = a;
        *b_a = b;
    } else {
        *a_b = IDENTITY_INDEX_NONE;
        *b_a = IDENTITY_INDEX_NONE;
    }
}

/// Shared tail of `diff(Spectrum)` and `diff(Chromatogram)`: "special handling
/// for binary data arrays".
#[allow(clippy::too_many_arguments)]
fn diff_spectrum_arrays<P: std::ops::DerefMut<Target = ParamContainer>>(
    a_bda: &[BinaryDataArrayPtr],
    a_ida: &[IntegerDataArrayPtr],
    b_bda: &[BinaryDataArrayPtr],
    b_ida: &[IntegerDataArrayPtr],
    a_b: &mut P,
    b_a: &mut P,
    a_b_arrays: (&mut Vec<BinaryDataArrayPtr>, &mut Vec<IntegerDataArrayPtr>),
    b_a_arrays: (&mut Vec<BinaryDataArrayPtr>, &mut Vec<IntegerDataArrayPtr>),
    config: &DiffConfig,
) -> Result<()> {
    let a_count = a_bda.len() + a_ida.len();
    let b_count = b_bda.len() + b_ida.len();
    if (!config.ignore_extra_binary_data_arrays && a_count != b_count)
        || (config.ignore_extra_binary_data_arrays && (a_bda.len() < 2 || b_bda.len() < 2))
    {
        a_b.user_params.push(UserParam::named(format!(
            "Binary data array count: {a_count}"
        )));
        b_a.user_params.push(UserParam::named(format!(
            "Binary data array count: {b_count}"
        )));
        return Ok(());
    }

    let mut max_precision_diff: (usize, f64) = (0, 0.0);
    let mut max_precision_diff_int: (usize, i64) = (0, 0);
    if config.ignore_extra_binary_data_arrays {
        // only check 2 primary arrays
        diff_array_vector(
            &a_bda[..2],
            &b_bda[..2],
            a_b_arrays.0,
            b_a_arrays.0,
            config,
            &mut max_precision_diff,
        )?;
    } else {
        diff_array_vector(
            a_bda,
            b_bda,
            a_b_arrays.0,
            b_a_arrays.0,
            config,
            &mut max_precision_diff,
        )?;
        diff_array_vector(
            a_ida,
            b_ida,
            a_b_arrays.1,
            b_a_arrays.1,
            config,
            &mut max_precision_diff_int,
        )?;
    }

    if config.exceeds(max_precision_diff.1) {
        push_difference(
            a_b,
            b_a,
            max_precision_diff.1.lexical_string(),
            max_precision_diff.0,
            "xsd:float",
        );
    }
    if max_precision_diff_int.1 > 0 {
        push_difference(
            a_b,
            b_a,
            max_precision_diff_int.1.lexical_string(),
            max_precision_diff_int.0,
            "xsd:int",
        );
    }
    Ok(())
}

/// Wrapper giving a `DerefMut<Target = ParamContainer>` over a `&mut ParamContainer`.
struct Pc<'a>(&'a mut ParamContainer);
impl std::ops::Deref for Pc<'_> {
    type Target = ParamContainer;
    fn deref(&self) -> &ParamContainer {
        self.0
    }
}
impl std::ops::DerefMut for Pc<'_> {
    fn deref_mut(&mut self) -> &mut ParamContainer {
        self.0
    }
}

impl Diffable for Spectrum {
    fn diff(
        a: &Spectrum,
        b: &Spectrum,
        a_b: &mut Spectrum,
        b_a: &mut Spectrum,
        config: &DiffConfig,
    ) -> Result<()> {
        *a_b = Spectrum::default();
        *b_a = Spectrum::default();

        if !config.ignore_identity {
            diff_string(
                &a.identity.id,
                &b.identity.id,
                &mut a_b.identity.id,
                &mut b_a.identity.id,
            );
            diff_index(
                a.identity.index,
                b.identity.index,
                &mut a_b.identity.index,
                &mut b_a.identity.index,
            );
        }

        // important scan metadata
        diff_integral(
            a.default_array_length,
            b.default_array_length,
            &mut a_b.default_array_length,
            &mut b_a.default_array_length,
        );
        vector_diff_diff(
            &a.precursors,
            &b.precursors,
            &mut a_b.precursors,
            &mut b_a.precursors,
            config,
        )?;
        vector_diff_diff(
            &a.products,
            &b.products,
            &mut a_b.products,
            &mut b_a.products,
            config,
        )?;

        if !config.ignore_metadata {
            ptr_diff(
                &a.data_processing_ptr,
                &b.data_processing_ptr,
                &mut a_b.data_processing_ptr,
                &mut b_a.data_processing_ptr,
                config,
            )?;
            ptr_diff(
                &a.source_file_ptr,
                &b.source_file_ptr,
                &mut a_b.source_file_ptr,
                &mut b_a.source_file_ptr,
                config,
            )?;
            diff_params(
                &a.params,
                &b.params,
                &mut a_b.params,
                &mut b_a.params,
                config,
            )?;
            ScanList::diff(
                &a.scan_list,
                &b.scan_list,
                &mut a_b.scan_list,
                &mut b_a.scan_list,
                config,
            )?;
        }

        {
            let Spectrum {
                params: ab_params,
                binary_data_array_ptrs: ab_bda,
                integer_data_array_ptrs: ab_ida,
                ..
            } = a_b;
            let Spectrum {
                params: ba_params,
                binary_data_array_ptrs: ba_bda,
                integer_data_array_ptrs: ba_ida,
                ..
            } = b_a;
            diff_spectrum_arrays(
                &a.binary_data_array_ptrs,
                &a.integer_data_array_ptrs,
                &b.binary_data_array_ptrs,
                &b.integer_data_array_ptrs,
                &mut Pc(ab_params),
                &mut Pc(ba_params),
                (ab_bda, ab_ida),
                (ba_bda, ba_ida),
                config,
            )?;
        }

        // provide context
        if !a_b.empty() || !b_a.empty() {
            a_b.identity.id = a.identity.id.clone();
            b_a.identity.id = b.identity.id.clone();
            a_b.identity.index = a.identity.index;
            b_a.identity.index = b.identity.index;
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for Chromatogram {
    fn diff(
        a: &Chromatogram,
        b: &Chromatogram,
        a_b: &mut Chromatogram,
        b_a: &mut Chromatogram,
        config: &DiffConfig,
    ) -> Result<()> {
        *a_b = Chromatogram::default();
        *b_a = Chromatogram::default();

        if !config.ignore_identity {
            diff_string(
                &a.identity.id,
                &b.identity.id,
                &mut a_b.identity.id,
                &mut b_a.identity.id,
            );
            diff_index(
                a.identity.index,
                b.identity.index,
                &mut a_b.identity.index,
                &mut b_a.identity.index,
            );
        }

        // important scan metadata
        diff_integral(
            a.default_array_length,
            b.default_array_length,
            &mut a_b.default_array_length,
            &mut b_a.default_array_length,
        );

        if !config.ignore_metadata {
            ptr_diff(
                &a.data_processing_ptr,
                &b.data_processing_ptr,
                &mut a_b.data_processing_ptr,
                &mut b_a.data_processing_ptr,
                config,
            )?;
            diff_params(
                &a.params,
                &b.params,
                &mut a_b.params,
                &mut b_a.params,
                config,
            )?;
            Precursor::diff(
                &a.precursor,
                &b.precursor,
                &mut a_b.precursor,
                &mut b_a.precursor,
                config,
            )?;
            Product::diff(
                &a.product,
                &b.product,
                &mut a_b.product,
                &mut b_a.product,
                config,
            )?;
        }

        {
            let Chromatogram {
                params: ab_params,
                binary_data_array_ptrs: ab_bda,
                integer_data_array_ptrs: ab_ida,
                ..
            } = a_b;
            let Chromatogram {
                params: ba_params,
                binary_data_array_ptrs: ba_bda,
                integer_data_array_ptrs: ba_ida,
                ..
            } = b_a;
            diff_spectrum_arrays(
                &a.binary_data_array_ptrs,
                &a.integer_data_array_ptrs,
                &b.binary_data_array_ptrs,
                &b.integer_data_array_ptrs,
                &mut Pc(ab_params),
                &mut Pc(ba_params),
                (ab_bda, ab_ida),
                (ba_bda, ba_ida),
                config,
            )?;
        }

        // provide context
        if !a_b.empty() || !b_a.empty() {
            a_b.identity.id = a.identity.id.clone();
            b_a.identity.id = b.identity.id.clone();
            a_b.identity.index = a.identity.index;
            b_a.identity.index = b.identity.index;
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

// ---------------------------------------------------------------------------
// Lists, Run, MSData
// ---------------------------------------------------------------------------

/// Records `max` as the list's "Maximum binary data array difference" (in
/// the last processing method of the result's data processing).
fn set_list_max_precision_diff(dp: &mut Option<DataProcessingPtr>, max: f64) {
    let dp = Arc::make_mut(dp.get_or_insert_with(|| Arc::new(DataProcessing::default())));
    if dp.processing_methods.is_empty() {
        dp.processing_methods.push(ProcessingMethod::default());
    }
    let method = dp.processing_methods.last_mut().expect("non-empty");
    let value = max.lexical_string();
    match method
        .params
        .user_params
        .iter_mut()
        .find(|u| u.name == USER_PARAM_NAME_MAX_BINARY_DATA_ARRAY_DIFFERENCE)
    {
        Some(u) => u.value = value,
        None => method.params.user_params.push(UserParam::new(
            USER_PARAM_NAME_MAX_BINARY_DATA_ARRAY_DIFFERENCE,
            value,
            "",
            CVID_Unknown,
        )),
    }
}

/// The list's "Maximum binary data array difference", or 0.
fn list_max_precision_diff(dp: &Option<DataProcessingPtr>) -> Result<f64> {
    if let Some(dp) = dp
        && let Some(method) = dp.processing_methods.last()
    {
        let up = method
            .params
            .user_param(USER_PARAM_NAME_MAX_BINARY_DATA_ARRAY_DIFFERENCE);
        if !up.empty() {
            return f64::lexical_cast(&up.value);
        }
    }
    Ok(0.0)
}

fn cloned_dp(dp: Option<DataProcessingPtr>) -> Option<DataProcessingPtr> {
    dp.map(|d| Arc::new((*d).clone()))
}

/// pwiz `diff(SpectrumList, SpectrumList, SpectrumListSimple&, SpectrumListSimple&, config)`.
pub fn diff_spectrum_list(
    a: &dyn SpectrumList,
    b: &dyn SpectrumList,
    a_b: &mut SpectrumListSimple,
    b_a: &mut SpectrumListSimple,
    config: &DiffConfig,
) -> Result<()> {
    a_b.spectra.clear();
    b_a.spectra.clear();
    a_b.dp = None;
    b_a.dp = None;

    let temp_a_dp = cloned_dp(a.data_processing_ptr());
    let temp_b_dp = cloned_dp(b.data_processing_ptr());
    if !config.ignore_metadata && !config.ignore_data_processing {
        ptr_diff(&temp_a_dp, &temp_b_dp, &mut a_b.dp, &mut b_a.dp, config)?;
    }

    if a.size() != b.size() {
        let mut dummy = Spectrum::default();
        dummy.params.user_params.push(UserParam::named(format!(
            "SpectrumList sizes differ (expected {}, got {})",
            b.size(),
            a.size()
        )));
        a_b.spectra.push(Arc::new(dummy));
        return Ok(());
    }

    let mut max_precision_diff = 0.0f64;
    for i in 0..a.size() {
        let a_spectrum = a.spectrum(i, true)?;
        let b_spectrum = b.spectrum(i, true)?;
        let mut temp_a_b = Spectrum::default();
        let mut temp_b_a = Spectrum::default();
        Spectrum::diff(
            &a_spectrum,
            &b_spectrum,
            &mut temp_a_b,
            &mut temp_b_a,
            config,
        )?;

        // test find() if the ids are the same
        let same_id = a_spectrum.identity.id == b_spectrum.identity.id;
        let a_find = if config.ignore_identity || !same_id {
            0
        } else {
            a.find(&a_spectrum.identity.id)
        };
        let b_find = if config.ignore_identity || !same_id {
            0
        } else {
            b.find(&b_spectrum.identity.id)
        };

        if !temp_a_b.empty() || !temp_b_a.empty() || a_find != b_find {
            if a_find != b_find {
                temp_a_b.identity.index = a_spectrum.identity.index;
                temp_a_b.identity.id = a_spectrum.identity.id.clone();
                temp_b_a.identity.index = b_spectrum.identity.index;
                temp_b_a.identity.id = b_spectrum.identity.id.clone();
                temp_a_b.params.user_params.push(UserParam::new(
                    "find() result",
                    a_find.lexical_string(),
                    "",
                    CVID_Unknown,
                ));
                temp_b_a.params.user_params.push(UserParam::new(
                    "find() result",
                    b_find.lexical_string(),
                    "",
                    CVID_Unknown,
                ));
            }
            let up = temp_a_b
                .params
                .user_param(USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE);
            if !up.empty() {
                let max = f64::lexical_cast(&up.value)?;
                if max > max_precision_diff {
                    max_precision_diff = max;
                }
            }
            a_b.spectra.push(Arc::new(temp_a_b));
            b_a.spectra.push(Arc::new(temp_b_a));
        }
    }

    if max_precision_diff > 0.0 {
        set_list_max_precision_diff(&mut a_b.dp, max_precision_diff);
    }
    Ok(())
}

/// pwiz `diff(ChromatogramList, ChromatogramList, ChromatogramListSimple&, ChromatogramListSimple&, config)`.
pub fn diff_chromatogram_list(
    a: &dyn ChromatogramList,
    b: &dyn ChromatogramList,
    a_b: &mut ChromatogramListSimple,
    b_a: &mut ChromatogramListSimple,
    config: &DiffConfig,
) -> Result<()> {
    a_b.chromatograms.clear();
    b_a.chromatograms.clear();
    a_b.dp = None;
    b_a.dp = None;

    if config.ignore_chromatograms {
        return Ok(());
    }

    let temp_a_dp = cloned_dp(a.data_processing_ptr());
    let temp_b_dp = cloned_dp(b.data_processing_ptr());
    if !config.ignore_metadata && !config.ignore_data_processing {
        ptr_diff(&temp_a_dp, &temp_b_dp, &mut a_b.dp, &mut b_a.dp, config)?;
    }

    if a.size() != b.size() {
        let mut dummy = Chromatogram::default();
        dummy.params.user_params.push(UserParam::named(format!(
            "ChromatogramList sizes differ (expected {}, got {})",
            b.size(),
            a.size()
        )));
        a_b.chromatograms.push(Arc::new(dummy));
        return Ok(());
    }

    let mut max_precision_diff = 0.0f64;
    for i in 0..a.size() {
        let a_chromatogram = a.chromatogram(i, true)?;
        let b_chromatogram = b.chromatogram(i, true)?;
        let mut temp_a_b = Chromatogram::default();
        let mut temp_b_a = Chromatogram::default();
        Chromatogram::diff(
            &a_chromatogram,
            &b_chromatogram,
            &mut temp_a_b,
            &mut temp_b_a,
            config,
        )?;

        let same_id = a_chromatogram.identity.id == b_chromatogram.identity.id;
        let a_find = if config.ignore_identity || !same_id {
            0
        } else {
            a.find(&a_chromatogram.identity.id)
        };
        let b_find = if config.ignore_identity || !same_id {
            0
        } else {
            b.find(&b_chromatogram.identity.id)
        };

        if !temp_a_b.empty() || !temp_b_a.empty() || a_find != b_find {
            if a_find != b_find {
                temp_a_b.identity.index = a_chromatogram.identity.index;
                temp_a_b.identity.id = a_chromatogram.identity.id.clone();
                temp_b_a.identity.index = b_chromatogram.identity.index;
                temp_b_a.identity.id = b_chromatogram.identity.id.clone();
                temp_a_b.params.user_params.push(UserParam::new(
                    "find() result",
                    a_find.lexical_string(),
                    "",
                    CVID_Unknown,
                ));
                temp_b_a.params.user_params.push(UserParam::new(
                    "find() result",
                    b_find.lexical_string(),
                    "",
                    CVID_Unknown,
                ));
            }
            let up = temp_a_b
                .params
                .user_param(USER_PARAM_NAME_BINARY_DATA_ARRAY_DIFFERENCE);
            if !up.empty() {
                let max = f64::lexical_cast(&up.value)?;
                if max > max_precision_diff {
                    max_precision_diff = max;
                }
            }
            a_b.chromatograms.push(Arc::new(temp_a_b));
            b_a.chromatograms.push(Arc::new(temp_b_a));
        }
    }

    if max_precision_diff > 0.0 {
        set_list_max_precision_diff(&mut a_b.dp, max_precision_diff);
    }
    Ok(())
}

impl Diffable for Run {
    fn diff(a: &Run, b: &Run, a_b: &mut Run, b_a: &mut Run, config: &DiffConfig) -> Result<()> {
        if !config.ignore_metadata {
            diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
            ptr_diff(
                &a.default_instrument_configuration_ptr,
                &b.default_instrument_configuration_ptr,
                &mut a_b.default_instrument_configuration_ptr,
                &mut b_a.default_instrument_configuration_ptr,
                config,
            )?;
            ptr_diff(
                &a.sample_ptr,
                &b.sample_ptr,
                &mut a_b.sample_ptr,
                &mut b_a.sample_ptr,
                config,
            )?;
            diff_string(
                &a.start_time_stamp,
                &b.start_time_stamp,
                &mut a_b.start_time_stamp,
                &mut b_a.start_time_stamp,
            );
            ptr_diff(
                &a.default_source_file_ptr,
                &b.default_source_file_ptr,
                &mut a_b.default_source_file_ptr,
                &mut b_a.default_source_file_ptr,
                config,
            )?;
            diff_params(
                &a.params,
                &b.params,
                &mut a_b.params,
                &mut b_a.params,
                config,
            )?;
        }

        if !config.ignore_spectra {
            let empty = SpectrumListSimple::default();
            let temp_a: &dyn SpectrumList = a.spectrum_list_ptr.as_deref().unwrap_or(&empty);
            let temp_b: &dyn SpectrumList = b.spectrum_list_ptr.as_deref().unwrap_or(&empty);
            let mut temp_a_b = SpectrumListSimple::default();
            let mut temp_b_a = SpectrumListSimple::default();
            diff_spectrum_list(temp_a, temp_b, &mut temp_a_b, &mut temp_b_a, config)?;

            let max = list_max_precision_diff(&temp_a_b.dp)?;
            if config.exceeds(max) {
                for side in [&mut a_b.params, &mut b_a.params] {
                    side.user_params.push(UserParam::new(
                        "Spectrum binary data array difference",
                        max.lexical_string(),
                        "xsd:float",
                        CVID_Unknown,
                    ));
                }
            }
            a_b.spectrum_list_ptr = Some(Arc::new(temp_a_b));
            b_a.spectrum_list_ptr = Some(Arc::new(temp_b_a));
        }

        if !config.ignore_chromatograms {
            let empty = ChromatogramListSimple::default();
            let temp_a: &dyn ChromatogramList =
                a.chromatogram_list_ptr.as_deref().unwrap_or(&empty);
            let temp_b: &dyn ChromatogramList =
                b.chromatogram_list_ptr.as_deref().unwrap_or(&empty);
            let mut temp_a_b = ChromatogramListSimple::default();
            let mut temp_b_a = ChromatogramListSimple::default();
            diff_chromatogram_list(temp_a, temp_b, &mut temp_a_b, &mut temp_b_a, config)?;

            let max = list_max_precision_diff(&temp_a_b.dp)?;
            if config.exceeds(max) {
                for side in [&mut a_b.params, &mut b_a.params] {
                    side.user_params.push(UserParam::new(
                        "Chromatogram binary data array difference",
                        max.lexical_string(),
                        "xsd:float",
                        CVID_Unknown,
                    ));
                }
            }
            a_b.chromatogram_list_ptr = Some(Arc::new(temp_a_b));
            b_a.chromatogram_list_ptr = Some(Arc::new(temp_b_a));
        }

        // provide context
        if !a_b.empty() || !b_a.empty() {
            a_b.id = a.id.clone();
            b_a.id = b.id.clone();
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

impl Diffable for MSData {
    fn diff(
        a: &MSData,
        b: &MSData,
        a_b: &mut MSData,
        b_a: &mut MSData,
        config: &DiffConfig,
    ) -> Result<()> {
        let mut a_b_version = String::new();
        let mut b_a_version = String::new();

        if !config.ignore_metadata {
            diff_string(
                &a.accession,
                &b.accession,
                &mut a_b.accession,
                &mut b_a.accession,
            );
            diff_string(&a.id, &b.id, &mut a_b.id, &mut b_a.id);
            if !config.ignore_versions {
                diff_string(a.version(), b.version(), &mut a_b_version, &mut b_a_version);
            }
            vector_diff_diff(&a.cvs, &b.cvs, &mut a_b.cvs, &mut b_a.cvs, config)?;
            FileDescription::diff(
                &a.file_description,
                &b.file_description,
                &mut a_b.file_description,
                &mut b_a.file_description,
                config,
            )?;
            vector_diff_deep(
                &a.param_group_ptrs,
                &b.param_group_ptrs,
                &mut a_b.param_group_ptrs,
                &mut b_a.param_group_ptrs,
                config,
            )?;
            vector_diff_deep(
                &a.sample_ptrs,
                &b.sample_ptrs,
                &mut a_b.sample_ptrs,
                &mut b_a.sample_ptrs,
                config,
            )?;
            vector_diff_deep(
                &a.software_ptrs,
                &b.software_ptrs,
                &mut a_b.software_ptrs,
                &mut b_a.software_ptrs,
                config,
            )?;
            vector_diff_deep(
                &a.scan_settings_ptrs,
                &b.scan_settings_ptrs,
                &mut a_b.scan_settings_ptrs,
                &mut b_a.scan_settings_ptrs,
                config,
            )?;
            vector_diff_deep(
                &a.instrument_configuration_ptrs,
                &b.instrument_configuration_ptrs,
                &mut a_b.instrument_configuration_ptrs,
                &mut b_a.instrument_configuration_ptrs,
                config,
            )?;
            // do diff on full DataProcessing list
            if !config.ignore_data_processing {
                vector_diff_deep(
                    &a.all_data_processing_ptrs(),
                    &b.all_data_processing_ptrs(),
                    &mut a_b.data_processing_ptrs,
                    &mut b_a.data_processing_ptrs,
                    config,
                )?;
            }
        }

        // ignore DataProcessing in SpectrumList/ChromatogramList
        let mut config_ignore_dp = *config;
        config_ignore_dp.ignore_data_processing = true;
        Run::diff(
            &a.run,
            &b.run,
            &mut a_b.run,
            &mut b_a.run,
            &config_ignore_dp,
        )?;

        // provide context
        if !a_b.empty() || !b_a.empty() || !a_b_version.is_empty() || !b_a_version.is_empty() {
            a_b.id = if a_b_version.is_empty() {
                a.id.clone()
            } else {
                format!("{} ({})", a.id, a_b_version)
            };
            b_a.id = if b_a_version.is_empty() {
                b.id.clone()
            } else {
                format!("{} ({})", b.id, b_a_version)
            };
        }
        Ok(())
    }
    fn diff_empty(&self) -> bool {
        self.empty()
    }
}

// ---------------------------------------------------------------------------
// operator<<(ostream&, Diff<MSData, DiffConfig>)
// ---------------------------------------------------------------------------

/// pwiz `TextWriter(os, 1)` (default `arrayExampleCount` 3) appending to `out`.
fn write_text(
    out: &mut String,
    f: impl FnOnce(&mut rawbridge_formats::text::TextWriter<'_, '_>) -> Result<()>,
) -> Result<()> {
    let mut buf: Vec<u8> = Vec::new();
    {
        let mut sink = rawbridge_formats::text::Sink::new(&mut buf);
        let mut w = rawbridge_formats::text::TextWriter::new(&mut sink, 1, 3);
        f(&mut w)?;
        w.finish()
            .map_err(|e| Error::Runtime(format!("[Diff] text writer: {e}")))?;
    }
    out.push_str(&String::from_utf8_lossy(&buf));
    Ok(())
}

fn write_spectra(
    out: &mut String,
    a_b: &Option<SpectrumListPtr>,
    b_a: &Option<SpectrumListPtr>,
) -> Result<()> {
    // pwiz dereferences both unconditionally; they are null only with ignoreSpectra.
    let (Some(a_b), Some(b_a)) = (a_b, b_a) else {
        return Ok(());
    };
    if a_b.size() != b_a.size() {
        let first = a_b.spectrum(0, true)?;
        let name = first
            .params
            .user_params
            .first()
            .map(|u| u.name.as_str())
            .unwrap_or("");
        out.push_str(&format!("in SpectrumList diff: {name}\n"));
        return Ok(());
    }
    for index in 0..a_b.size() {
        out.push_str("+\n");
        write_text(out, |w| {
            w.spectrum(&*a_b.spectrum(index, true)?);
            Ok(())
        })?;
        out.push_str("-\n");
        write_text(out, |w| {
            w.spectrum(&*b_a.spectrum(index, true)?);
            Ok(())
        })?;
    }
    Ok(())
}

fn write_chromatograms(
    out: &mut String,
    a_b: &Option<ChromatogramListPtr>,
    b_a: &Option<ChromatogramListPtr>,
) -> Result<()> {
    let (a_b, b_a) = match (a_b, b_a) {
        (None, None) => return Ok(()),
        (Some(x), Some(y)) => (x, y),
        _ => {
            out.push_str(
                "in ChromatogramList diff: one of two ChromatogramList pointers is NULL\n",
            );
            return Ok(());
        }
    };
    if a_b.size() != b_a.size() {
        let first = a_b.chromatogram(0, true)?;
        let name = first
            .params
            .user_params
            .first()
            .map(|u| u.name.as_str())
            .unwrap_or("");
        out.push_str(&format!("in ChromatogramList diff: {name}\n"));
        return Ok(());
    }
    for index in 0..a_b.size() {
        out.push_str("+\n");
        write_text(out, |w| {
            w.chromatogram(&*a_b.chromatogram(index, true)?);
            Ok(())
        })?;
        out.push_str("-\n");
        write_text(out, |w| {
            w.chromatogram(&*b_a.chromatogram(index, true)?);
            Ok(())
        })?;
    }
    Ok(())
}

impl Diff<MSData> {
    /// msdiff's text report (pwiz `operator<<(ostream&, Diff<MSData, DiffConfig>)`);
    /// empty when the documents are the same.
    pub fn report(&self) -> Result<String> {
        let mut out = String::new();
        if self.is_different() {
            out.push_str("+\n");
            write_text(&mut out, |w| w.msdata(&self.a_b, true).map(|_| ()))?;
            out.push_str("-\n");
            write_text(&mut out, |w| w.msdata(&self.b_a, true).map(|_| ()))?;
            write_spectra(
                &mut out,
                &self.a_b.run.spectrum_list_ptr,
                &self.b_a.run.spectrum_list_ptr,
            )?;
            write_chromatograms(
                &mut out,
                &self.a_b.run.chromatogram_list_ptr,
                &self.b_a.run.chromatogram_list_ptr,
            )?;
        }
        Ok(out)
    }
}

impl fmt::Display for Diff<MSData> {
    /// The report, or a line naming the error if the result lists fail
    /// (never `fmt::Error`, so `to_string()` cannot panic).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.report() {
            Ok(s) => f.write_str(&s),
            Err(e) => writeln!(f, "[msdiff] error writing the diff report: {e}"),
        }
    }
}

#[cfg(test)]
mod tests;
