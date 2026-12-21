// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (parseKeyValuePair,
// findNextTokenIndex, cppTypeToNaturalLanguage, LocaleBool) and SpectrumList_Filter.cpp (FilterMode
// stream operators) at ed8dc8a (Apache-2.0). See NOTICE.

//! Shared argument parsing for filter creators.
//!
//! pwiz casts `key=value` arguments with `boost::lexical_cast`, overridden for
//! numbers and `bool` by pwiz's `optimized_lexical_cast.hpp` (strtod/strtol
//! prefix parsing; `bool` is false only for `0`/`false`). [`KvArg`] reproduces
//! each type's cast and the "natural language" type name used in errors.

use crate::error::{FilterError, Result};
use crate::istream::is_space;
use crate::mz_tolerance::MzTolerance;
use rawbridge_msdata::model::LexicalCast;
use std::fmt;

/// Include or exclude matching spectra. pwiz: `SpectrumList_Filter::Predicate::FilterMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    /// pwiz `FilterMode_Include`.
    Include,
    /// pwiz `FilterMode_Exclude`.
    Exclude,
}

impl fmt::Display for FilterMode {
    /// pwiz `operator<<`: `include` or `exclude`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FilterMode::Include => "include",
            FilterMode::Exclude => "exclude",
        })
    }
}

/// `bool` read with `std::boolalpha` (`true`/`false` only). pwiz: `LocaleBool`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocaleBool(pub bool);

/// A type `parse_key_value_pair` can produce.
pub trait KvArg: Sized {
    /// `lexical_cast<Self>(text)` as pwiz compiles it; `None` where it throws.
    fn cast(text: &str) -> Option<Self>;
    /// pwiz `cppTypeToNaturalLanguage(T)`.
    const NATURAL: &'static str;
}

impl KvArg for f64 {
    fn cast(text: &str) -> Option<Self> {
        f64::lexical_cast(text).ok()
    }
    const NATURAL: &'static str = "a real number";
}

impl KvArg for i32 {
    fn cast(text: &str) -> Option<Self> {
        i32::lexical_cast(text).ok()
    }
    const NATURAL: &'static str = "an integer";
}

impl KvArg for u32 {
    fn cast(text: &str) -> Option<Self> {
        u32::lexical_cast(text).ok()
    }
    const NATURAL: &'static str = "a positive integer";
}

impl KvArg for bool {
    fn cast(text: &str) -> Option<Self> {
        bool::lexical_cast(text).ok()
    }
    const NATURAL: &'static str = "true or false";
}

impl KvArg for LocaleBool {
    /// boost `lexical_cast` through `operator>>` with `boolalpha` and no
    /// whitespace skipping: exactly `true` or `false`.
    fn cast(text: &str) -> Option<Self> {
        match text {
            "true" => Some(LocaleBool(true)),
            "false" => Some(LocaleBool(false)),
            _ => None,
        }
    }
    // LocaleBool converts to bool, so overload resolution picks the bool text
    const NATURAL: &'static str = "true or false";
}

impl KvArg for String {
    fn cast(text: &str) -> Option<Self> {
        Some(text.to_string())
    }
    const NATURAL: &'static str = "some text";
}

impl KvArg for MzTolerance {
    fn cast(text: &str) -> Option<Self> {
        MzTolerance::parse(text).ok()
    }
    const NATURAL: &'static str = "a mass tolerance (e.g. '10 ppm', '2.5 Da')";
}

impl KvArg for FilterMode {
    /// boost `lexical_cast` through pwiz `operator>>(istream&, FilterMode&)`
    /// (no whitespace skipping, case-insensitive, whole text consumed).
    fn cast(text: &str) -> Option<Self> {
        if text.eq_ignore_ascii_case("include") {
            Some(FilterMode::Include)
        } else if text.eq_ignore_ascii_case("exclude") {
            Some(FilterMode::Exclude)
        } else {
            None
        }
    }
    const NATURAL: &'static str = "a filter mode ('include' or 'exclude')";
}

/// `std::string::npos`.
const NPOS: usize = usize::MAX;

/// `args.find(c, pos)` with `npos` for not found.
fn find_from(args: &str, c: u8, pos: usize) -> usize {
    if pos > args.len() {
        return NPOS;
    }
    args.as_bytes()[pos..]
        .iter()
        .position(|&b| b == c)
        .map_or(NPOS, |p| p + pos)
}

/// `args.substr(pos, n)` (pos must be <= len).
fn substr(args: &str, pos: usize, n: usize) -> &str {
    let end = pos.saturating_add(n).min(args.len());
    args.get(pos..end).unwrap_or("")
}

/// pwiz `findNextTokenIndex`: the next space after `current`, skipping over a
/// quoted value that starts at `current`.
fn find_next_token_index(args: &str, current: usize) -> usize {
    let bytes = args.as_bytes();
    let mut end_quote = NPOS;
    if let Some(&q) = bytes.get(current)
        && (q == b'\'' || q == b'"')
    {
        end_quote = find_from(args, q, current + 1);
    }
    find_from(
        args,
        b' ',
        if end_quote == NPOS {
            current
        } else {
            end_quote
        },
    )
}

/// pwiz `parseKeyValuePair<ArgT>(args, tokenName, defaultValue)`: finds the
/// LAST `token` in `args`, casts the text up to the next space (quotes
/// stripped) and erases `token` plus value from `args`. Missing key or no
/// text after it gives `default`. A failed cast is a `runtime_error`.
pub fn parse_key_value_pair<T: KvArg>(args: &mut String, token: &str, default: T) -> Result<T> {
    parse_key_value_pair_n(args, token, default, 1)
}

/// `parseKeyValuePair<ArgT, tokensInValue>`: a value may span up to
/// `tokens_in_value` extra space-separated tokens (2 for `MZTolerance`, so
/// `mzTol=10 ppm` works).
pub fn parse_key_value_pair_n<T: KvArg>(
    args: &mut String,
    token: &str,
    default: T,
    tokens_in_value: i32,
) -> Result<T> {
    let Some(key_index) = args.rfind(token) else {
        return Ok(default);
    };
    let value_index = key_index + token.len();
    if value_index >= args.len() {
        return Ok(default);
    }
    let mut next_token_index = find_next_token_index(args, value_index);
    let mut i = tokens_in_value;
    while i >= 0 {
        let mut value_str = substr(
            args,
            value_index,
            next_token_index.wrapping_sub(value_index),
        )
        .to_string();
        let b = value_str.as_bytes();
        if !b.is_empty() && (b[0] == b'\'' || b[0] == b'"') && b[0] == b[b.len() - 1] {
            // strip quotes if any
            value_str = substr(&value_str, 1, value_str.len().wrapping_sub(2)).to_string();
        }
        if let Some(value) = T::cast(&value_str) {
            let n = next_token_index.wrapping_sub(key_index);
            let end = key_index.saturating_add(n).min(args.len());
            args.replace_range(key_index..end, "");
            return Ok(value);
        }
        next_token_index = find_next_token_index(args, next_token_index.wrapping_add(1));
        if i > 0 {
            i -= 1;
            continue; // perhaps the value has multiple tokens in it
        }
        return Err(FilterError::runtime(format!(
            "[parseKeyValuePair] error parsing \"{value_str}\" as value for \"{token}\"; expected {}",
            T::NATURAL
        )));
    }
    Ok(default)
}

/// The older `parseKeyValuePair` in ChromatogramListFactory.cpp: the value is
/// the text up to the next space (no quote handling, no multi-token values)
/// and a failed cast is an error at once. pwiz only instantiates it for
/// `double` (chromatogram `lockmassRefiner`).
pub fn parse_key_value_pair_chromatogram<T: KvArg>(
    args: &mut String,
    token: &str,
    default: T,
) -> Result<T> {
    let Some(key_index) = args.rfind(token) else {
        return Ok(default);
    };
    let value_index = key_index + token.len();
    if value_index >= args.len() {
        return Ok(default);
    }
    let space = find_from(args, b' ', value_index);
    let value_str = substr(args, value_index, space.wrapping_sub(value_index)).to_string();
    match T::cast(&value_str) {
        Some(value) => {
            let end = key_index
                .saturating_add(space.wrapping_sub(key_index))
                .min(args.len());
            args.replace_range(key_index..end, "");
            Ok(value)
        }
        None => Err(FilterError::runtime(format!(
            "[parseKeyValuePair] error parsing \"{value_str}\" as value for \"{token}\"; expected {}",
            T::NATURAL
        ))),
    }
}

/// `bal::trim` (C-locale whitespace).
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii() && is_space(c as u8))
}

/// `bal::to_upper` (ASCII).
pub fn to_upper(s: &str) -> String {
    s.to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mz_tolerance::MzUnits;

    #[test]
    fn key_value_pairs() {
        let mut a = String::from(" low=10 high=20 extra");
        assert_eq!(parse_key_value_pair(&mut a, "low=", -1.0).unwrap(), 10.0);
        assert_eq!(a, "  high=20 extra");
        assert_eq!(parse_key_value_pair(&mut a, "high=", -1.0).unwrap(), 20.0);
        assert_eq!(a, "   extra");
        assert_eq!(parse_key_value_pair(&mut a, "missing=", 7.0).unwrap(), 7.0);

        // value at the end of the string is erased to the end
        let mut a = String::from(" [445] mzTol=1mz");
        let t = parse_key_value_pair_n(&mut a, "mzTol=", MzTolerance::new(10.0, MzUnits::Ppm), 2)
            .unwrap();
        assert_eq!(t, MzTolerance::new(1.0, MzUnits::Mz));
        assert_eq!(a, " [445] ");

        // two-token tolerance
        let mut a = String::from(" [445] mzTol=1.0 mz mode=exclude");
        let t = parse_key_value_pair_n(&mut a, "mzTol=", MzTolerance::new(10.0, MzUnits::Ppm), 2)
            .unwrap();
        assert_eq!(t, MzTolerance::new(1.0, MzUnits::Mz));
        assert_eq!(a, " [445]  mode=exclude");
        assert_eq!(
            parse_key_value_pair(&mut a, "mode=", FilterMode::Include).unwrap(),
            FilterMode::Exclude
        );

        // quoted value
        let mut a = String::from(" target='isolated' x");
        assert_eq!(
            parse_key_value_pair(&mut a, "target=", String::from("selected")).unwrap(),
            "isolated"
        );
        assert_eq!(a, "  x");

        // bad cast is a runtime error with pwiz's message
        let mut a = String::from(" low=abc high=1");
        let e = parse_key_value_pair(&mut a, "low=", -1.0).unwrap_err();
        assert_eq!(
            e,
            FilterError::runtime(
                "[parseKeyValuePair] error parsing \"abc high=1\" as value for \"low=\"; expected a real number"
            )
        );
        let mut a = String::from(" mode=maybe");
        let e = parse_key_value_pair(&mut a, "mode=", FilterMode::Include).unwrap_err();
        assert!(
            e.what()
                .ends_with("expected a filter mode ('include' or 'exclude')")
        );

        // the chromatogram variant: no quotes, single token, immediate error
        let mut a = String::from(" mz=556.27 tol=0.1 x");
        assert_eq!(
            parse_key_value_pair_chromatogram(&mut a, "mz=", 0.0).unwrap(),
            556.27
        );
        assert_eq!(a, "  tol=0.1 x");
        let mut a = String::from(" tol=abc 1");
        assert_eq!(
            parse_key_value_pair_chromatogram(&mut a, "tol=", 1.0).unwrap_err(),
            FilterError::runtime(
                "[parseKeyValuePair] error parsing \"abc\" as value for \"tol=\"; expected a real number"
            )
        );

        // pwiz's optimized bool cast accepts anything
        let mut a = String::from(" acceptNonCID=true");
        assert!(parse_key_value_pair(&mut a, "acceptNonCID=", false).unwrap());
    }
}
