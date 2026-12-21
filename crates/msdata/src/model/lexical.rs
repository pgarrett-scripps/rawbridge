// Ported from ProteoWizard pwiz/utility/misc/optimized_lexical_cast.hpp and pwiz/utility/misc/String.cpp at ed8dc8a (Apache-2.0). See NOTICE.
// The real-number formatter reproduces boost::spirit::karma::real_inserter (Boost Software License 1.0),
// reimplemented from its documented algorithm in boost 1.86 karma/numeric/detail/real_utils.hpp.
// The MSVC printf emulation (`format_g_msvc`, `format_f_msvc`) is not ported code: it is
// reimplemented from oracle output (Windows UCRT tie rounding and NaN spellings).

//! String/number conversions with pwiz's exact semantics.
//!
//! pwiz stores every cvParam value as text, so how numbers become text (and
//! back) decides parity. Three pwiz conversions matter:
//!
//! - [`LexicalCast`]: `boost::lexical_cast<T>(std::string)` as overridden by
//!   pwiz `optimized_lexical_cast.hpp`, i.e. C `strtod`/`strtol` prefix
//!   parsing (`"1.9"` as `int` is `1`, trailing junk is ignored, failure only
//!   when nothing at all was parsed or an integer overflows). Integer widths
//!   follow the Windows build (the oracle): `long` is 32-bit.
//! - [`lexical_cast_string`] / [`CvParamValue`]: `boost::lexical_cast<std::string>(T)`,
//!   which prints doubles with `snprintf("%.17g")` and floats with `%.9g`.
//!   Used by the pwiz `CVParam(cvid, value)` constructors.
//! - [`format_g_msvc`] / [`format_f_msvc`]: C `%.*g` / `%.*f` (and `ostream << double`)
//!   as the oracle's MSVC runtime prints them: exact decimal ties round away from
//!   zero, where Rust and glibc round them to even. Every CRT path above uses it.
//! - [`to_string_f64`] / [`SetValue`]: `pwiz::util::toString(double)`, a
//!   boost::spirit::karma generator with 12 fractional digits (5 for float),
//!   used by `ParamContainer::set(cvid, double)`. Examples: `5.0`, `0.1`,
//!   `123456.0` prints as `1.23456e05`.

use crate::model::error::{Error, Result};
use std::sync::OnceLock;

// ---------------------------------------------------------------------------
// C library prefix parsers
// ---------------------------------------------------------------------------

fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// C `strtod` in the "C" locale. Returns the value and the number of bytes
/// consumed (0 when no conversion could be performed, value 0).
pub fn strtod(s: &str) -> (f64, usize) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && is_c_space(b[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    let rest = &b[i..];
    let starts_ci =
        |pat: &[u8]| rest.len() >= pat.len() && rest[..pat.len()].eq_ignore_ascii_case(pat);
    let sign = |v: f64| if neg { -v } else { v };

    if starts_ci(b"inf") {
        let n = if starts_ci(b"infinity") { 8 } else { 3 };
        return (sign(f64::INFINITY), i + n);
    }
    if starts_ci(b"nan") {
        let mut j = 3;
        if rest.get(3) == Some(&b'(') {
            let mut k = 4;
            while k < rest.len() && (rest[k].is_ascii_alphanumeric() || rest[k] == b'_') {
                k += 1;
            }
            if rest.get(k) == Some(&b')') {
                j = k + 1;
            }
        }
        return (sign(f64::NAN), i + j);
    }
    // hexadecimal floating point
    if rest.len() >= 2 && rest[0] == b'0' && (rest[1] == b'x' || rest[1] == b'X') {
        let h = &rest[2..];
        let has_digit = h.first().is_some_and(|c| c.is_ascii_hexdigit())
            || (h.first() == Some(&b'.') && h.get(1).is_some_and(|c| c.is_ascii_hexdigit()));
        if has_digit {
            let (v, n) = parse_hex_float(h);
            return (sign(v), i + 2 + n);
        }
        // "0x" without digits parses as "0"
        return (sign(0.0), i + 1);
    }
    // decimal
    let mut j = 0;
    let mut mant = String::new();
    while j < rest.len() && rest[j].is_ascii_digit() {
        mant.push(rest[j] as char);
        j += 1;
    }
    let int_digits = mant.len();
    let mut frac = String::new();
    if j < rest.len() && rest[j] == b'.' {
        let mut k = j + 1;
        while k < rest.len() && rest[k].is_ascii_digit() {
            frac.push(rest[k] as char);
            k += 1;
        }
        if int_digits > 0 || !frac.is_empty() {
            j = k;
        }
    }
    if int_digits == 0 && frac.is_empty() {
        return (0.0, 0);
    }
    let mut exp = String::new();
    if j < rest.len() && (rest[j] == b'e' || rest[j] == b'E') {
        let mut k = j + 1;
        let mut e = String::new();
        if k < rest.len() && (rest[k] == b'+' || rest[k] == b'-') {
            e.push(rest[k] as char);
            k += 1;
        }
        let start = k;
        while k < rest.len() && rest[k].is_ascii_digit() {
            e.push(rest[k] as char);
            k += 1;
        }
        if k > start {
            exp = e;
            j = k;
        }
    }
    let text = format!(
        "{}.{}e{}",
        if mant.is_empty() { "0" } else { &mant },
        if frac.is_empty() { "0" } else { &frac },
        if exp.is_empty() { "0" } else { &exp }
    );
    let v: f64 = text.parse().unwrap_or_else(|_| {
        // exponent text too long for the std parser: saturate like strtod
        let exp_neg = exp.starts_with('-');
        let all_zero = mant.bytes().chain(frac.bytes()).all(|c| c == b'0');
        if all_zero || exp_neg {
            0.0
        } else {
            f64::INFINITY
        }
    });
    (sign(v), i + j)
}

fn parse_hex_float(h: &[u8]) -> (f64, usize) {
    let mut j = 0;
    let mut mant: u128 = 0;
    let mut exp2: i64 = 0;
    let mut seen_point = false;
    while j < h.len() {
        let c = h[j];
        if c == b'.' && !seen_point {
            seen_point = true;
            j += 1;
            continue;
        }
        let Some(d) = (c as char).to_digit(16) else {
            break;
        };
        if mant >> 120 == 0 {
            mant = (mant << 4) | d as u128;
            if seen_point {
                exp2 -= 4;
            }
        } else if !seen_point {
            exp2 += 4;
        }
        j += 1;
    }
    if j < h.len() && (h[j] == b'p' || h[j] == b'P') {
        let mut k = j + 1;
        let mut eneg = false;
        if k < h.len() && (h[k] == b'+' || h[k] == b'-') {
            eneg = h[k] == b'-';
            k += 1;
        }
        let start = k;
        let mut e: i64 = 0;
        while k < h.len() && h[k].is_ascii_digit() {
            e = e.saturating_mul(10).saturating_add((h[k] - b'0') as i64);
            k += 1;
        }
        if k > start {
            exp2 = exp2.saturating_add(if eneg { -e } else { e });
            j = k;
        }
    }
    let v = (mant as f64) * 2f64.powi(exp2.clamp(-2000, 2000) as i32);
    (v, j)
}

/// C `strtol`/`strtoll`/`strtoul`/`strtoull` (base 10) over a signed or
/// unsigned range. Returns (value, consumed, overflow).
fn strtoint(s: &str, min: i128, max: i128, unsigned: bool) -> (i128, usize, bool) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && is_c_space(b[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    let start = i;
    let mut mag: i128 = 0;
    let mut overflow = false;
    while i < b.len() && b[i].is_ascii_digit() {
        if !overflow {
            mag = mag * 10 + (b[i] - b'0') as i128;
            if mag > (1i128 << 100) {
                overflow = true;
            }
        }
        i += 1;
    }
    if i == start {
        return (0, 0, false);
    }
    if unsigned {
        // strtoul negates the magnitude in the unsigned type
        if overflow || mag > max {
            return (max, i, true);
        }
        let v = if neg && mag != 0 { max + 1 - mag } else { mag };
        (v, i, false)
    } else {
        let v = if neg { -mag } else { mag };
        if overflow || v > max {
            (max, i, true)
        } else if v < min {
            (min, i, true)
        } else {
            (v, i, false)
        }
    }
}

// ---------------------------------------------------------------------------
// string -> value
// ---------------------------------------------------------------------------

/// `boost::lexical_cast<T>(const std::string&)` with pwiz's
/// `optimized_lexical_cast.hpp` overrides.
pub trait LexicalCast: Sized {
    /// Converts text to `Self`; `Err(BadLexicalCast)` where pwiz throws `bad_lexical_cast`.
    fn lexical_cast(s: &str) -> Result<Self>;

    /// `boost::lexical_cast<T>(0)`: the value pwiz `valueAs<T>()` returns for an empty value.
    fn lexical_zero() -> Self;

    /// `CVParam::valueAs<T>()` / `UserParam::valueAs<T>()`: empty text gives
    /// `lexical_cast<T>(0)`, otherwise `lexical_cast<T>(value)`; `bool` is
    /// specialised to `value == "true"`.
    fn param_value_as(s: &str) -> Result<Self> {
        if s.is_empty() {
            Ok(Self::lexical_zero())
        } else {
            Self::lexical_cast(s)
        }
    }
}

fn bad(s: &str) -> Error {
    Error::BadLexicalCast(s.to_string())
}

impl LexicalCast for f64 {
    fn lexical_cast(s: &str) -> Result<Self> {
        let (v, n) = strtod(s);
        if v == 0.0 && n == 0 {
            Err(bad(s))
        } else {
            Ok(v)
        }
    }
    fn lexical_zero() -> Self {
        0.0
    }
}

impl LexicalCast for f32 {
    fn lexical_cast(s: &str) -> Result<Self> {
        let (v, n) = strtod(s);
        let v = v as f32;
        if v == 0.0 && n == 0 {
            Err(bad(s))
        } else {
            Ok(v)
        }
    }
    fn lexical_zero() -> Self {
        0.0
    }
}

macro_rules! int_lexical {
    ($t:ty, $min:expr, $max:expr, $unsigned:expr, $doc:literal) => {
        #[doc = $doc]
        impl LexicalCast for $t {
            fn lexical_cast(s: &str) -> Result<Self> {
                let (v, n, overflow) = strtoint(s, $min as i128, $max as i128, $unsigned);
                if (v == 0 && n == 0) || overflow {
                    Err(bad(s))
                } else {
                    Ok(v as $t)
                }
            }
            fn lexical_zero() -> Self {
                0
            }
        }
    };
}

int_lexical!(
    i32,
    i32::MIN,
    i32::MAX,
    false,
    "`int` and Windows `long` (`(int)strtol`)."
);
int_lexical!(i64, i64::MIN, i64::MAX, false, "`long long` (`strtoll`).");
int_lexical!(
    u32,
    0,
    u32::MAX,
    true,
    "`unsigned int` and Windows `unsigned long` (`strtoul`)."
);
int_lexical!(u64, 0, u64::MAX, true, "`unsigned long long` (`strtoull`).");
int_lexical!(
    usize,
    0,
    usize::MAX,
    true,
    "`size_t` (Windows x64: `unsigned long long`, `strtoull`)."
);

impl LexicalCast for bool {
    /// pwiz: false iff the text is `"0"` or case-insensitive `"false"`; everything else is true.
    fn lexical_cast(s: &str) -> Result<Self> {
        Ok(!(s == "0" || (s.len() == 5 && s.eq_ignore_ascii_case("false"))))
    }
    fn lexical_zero() -> Self {
        false
    }
    /// `CVParam::valueAs<bool>()` specialisation: `value == "true"`.
    fn param_value_as(s: &str) -> Result<Self> {
        Ok(s == "true")
    }
}

impl LexicalCast for String {
    fn lexical_cast(s: &str) -> Result<Self> {
        Ok(s.to_string())
    }
    /// `lexical_cast<std::string>(0)` is `"0"`.
    fn lexical_zero() -> Self {
        "0".to_string()
    }
}

/// `boost::logic::tribool`: empty text is indeterminate (`None`).
impl LexicalCast for Option<bool> {
    fn lexical_cast(s: &str) -> Result<Self> {
        if s.is_empty() {
            Ok(None)
        } else {
            Ok(Some(bool::lexical_cast(s)?))
        }
    }
    fn lexical_zero() -> Self {
        Some(false)
    }
}

// ---------------------------------------------------------------------------
// value -> string: boost::lexical_cast<std::string>
// ---------------------------------------------------------------------------

/// `printf("%.*g", precision, v)` as the oracle's MSVC runtime prints it, with the special
/// values spelled the way boost `lexical_cast` writes them (`nan`, `-nan`, `inf`, `-inf`).
///
/// Finite values are [`format_g_msvc`]: exact decimal ties round away from zero. Use this
/// for `boost::lexical_cast<std::string>`, which handles NaN and infinity itself before it
/// calls the CRT; use [`format_g_msvc`] for `ostream << double` and `printf`.
pub fn format_g(v: f64, precision: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() {
            "-nan".into()
        } else {
            "nan".into()
        };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    format_g_msvc(v, precision)
}

// ---------------------------------------------------------------------------
// MSVC (UCRT) printf
// ---------------------------------------------------------------------------
//
// The oracle is a Windows build. Every pwiz path that prints a double through the C runtime
// (`ostream << double`, `printf`, `boost::lexical_cast<std::string>` via `snprintf("%.*g")`)
// goes to the UCRT, which rounds the exact binary value correctly but breaks exact decimal
// ties away from zero. glibc and Rust's formatter break ties to even, so `52.890625` at
// `%.7g` is `52.89063` in the oracle and `52.89062` with `format!`. Ties are common when
// 32-bit floats are widened to double. `pwiz::util::toString` (boost::spirit::karma) does
// not use the CRT; see [`to_string_f64`].

/// UCRT spelling of a NaN: `nan`, `-nan(ind)` for the default indeterminate NaN (negative
/// sign, empty payload), `nan(snan)` for a signalling NaN, sign-prefixed otherwise.
fn ucrt_nan(v: f64) -> String {
    let bits = v.to_bits();
    let quiet = bits & (1u64 << 51) != 0;
    let payload = bits & ((1u64 << 51) - 1);
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if !quiet {
        format!("{sign}nan(snan)")
    } else if v.is_sign_negative() && payload == 0 {
        "-nan(ind)".into()
    } else {
        format!("{sign}nan")
    }
}

/// The first `n` significant decimal digits of finite, positive `a` and the decimal exponent
/// of the first digit, rounded from the exact binary value with ties away from zero.
fn round_significant_msvc(a: f64, n: usize) -> (Vec<u8>, i32) {
    // Rust's `{:e}` is exact at any precision. Look GUARD digits past the cut. A shown tail
    // above "5000..." is exactly above the tie and one below it is exactly below, because
    // `wide` is correctly rounded at a later digit. A shown "5000..." may be a tie, just
    // above it, or just below it (rounded up into it): decide on the exact expansion (a
    // double has at most 767 significant digits). If rounding at the guard digit carried
    // into the kept digits, the tail is all zeros and the kept digits are already right.
    const GUARD: usize = 25;
    let split = |s: String| -> (Vec<u8>, i32) {
        let (m, e) = s.split_once('e').expect("exponent");
        let digits = m.bytes().filter(u8::is_ascii_digit).collect();
        (digits, e.parse().expect("exponent value"))
    };
    let (all, mut exp) = split(format!("{:.*e}", n - 1 + GUARD, a));
    let (keep, tail) = all.split_at(n);
    let round_up = if tail[0] == b'5' && tail[1..].iter().all(|&d| d == b'0') {
        let (exact, _) = split(format!("{a:.800e}"));
        exact[n] >= b'5'
    } else {
        tail[0] >= b'5'
    };
    let mut digits = keep.to_vec();
    if round_up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                digits.truncate(n);
                exp += 1;
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    (digits, exp)
}

fn push_digits(out: &mut String, d: &[u8]) {
    out.push_str(std::str::from_utf8(d).expect("ascii digits"));
}

/// C `printf("%.*g", precision, v)` as the MSVC UCRT prints it (also `ostream << double`
/// with `precision(p)` and the default float field).
///
/// Exact decimal ties round away from zero (`52.890625` at precision 7 is `52.89063`,
/// `340.00390625` at 10 is `340.0039063`, `26488.14453125` at 12 is `26488.1445313`).
/// Precision 0 means 1, as in C. NaN uses the UCRT spellings (`nan`, `-nan(ind)`,
/// `nan(snan)`); infinities are `inf` and `-inf`; negative zero is `-0`.
pub fn format_g_msvc(v: f64, precision: usize) -> String {
    if v.is_nan() {
        return ucrt_nan(v);
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if v.is_infinite() {
        return format!("{sign}inf");
    }
    let p = precision.max(1);
    if v == 0.0 {
        return format!("{sign}0");
    }
    let (digits, exp) = round_significant_msvc(v.abs(), p);
    let mut out = String::from(sign);
    if exp < -4 || exp >= p as i32 {
        push_digits(&mut out, &digits[..1]);
        let frac = trim_zero_digits(&digits[1..]);
        if !frac.is_empty() {
            out.push('.');
            push_digits(&mut out, frac);
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exp.unsigned_abs()));
    } else if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        push_digits(&mut out, trim_zero_digits(&digits));
    } else {
        let int_len = exp as usize + 1;
        push_digits(&mut out, &digits[..int_len]);
        let frac = trim_zero_digits(&digits[int_len..]);
        if !frac.is_empty() {
            out.push('.');
            push_digits(&mut out, frac);
        }
    }
    out
}

fn trim_zero_digits(d: &[u8]) -> &[u8] {
    let end = d.iter().rposition(|&c| c != b'0').map_or(0, |i| i + 1);
    &d[..end]
}

/// C `printf("%.*f", precision, v)` as the MSVC UCRT prints it (also `ostream << fixed <<
/// setprecision(p) << double`): exact decimal ties round away from zero (`0.125` at
/// precision 2 is `0.13`, `2.5` at 0 is `3`). Specials as in [`format_g_msvc`].
pub fn format_f_msvc(v: f64, precision: usize) -> String {
    if v.is_nan() {
        return ucrt_nan(v);
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if v.is_infinite() {
        return format!("{sign}inf");
    }
    let mut out = String::from(sign);
    let zero = |out: &mut String, int: &str| {
        out.push_str(int);
        if precision > 0 {
            out.push('.');
            out.push_str(&"0".repeat(precision));
        }
    };
    if v == 0.0 {
        zero(&mut out, "0");
        return out;
    }
    let a = v.abs();
    // Decimal exponent of the first significant digit, from the shortest round-trip digits
    // (exact: a decimal at or above the next power of ten cannot round-trip to `a`).
    let e10: i64 = format!("{a:e}")
        .split_once('e')
        .expect("exponent")
        .1
        .parse()
        .expect("exponent value");
    let n = e10 + 1 + precision as i64;
    if n <= 0 {
        // Below every kept digit. n == 0: `a` is in [0.1, 1) units of the last place and
        // rounds to one unit iff it is at least half of one (a tie rounds up).
        let up = n == 0 && format!("{a:.800e}").as_bytes()[0] >= b'5';
        if up {
            let mut d = vec![b'0'; precision.max(1)];
            *d.last_mut().expect("digit") = b'1';
            if precision == 0 {
                out.push('1');
            } else {
                out.push_str("0.");
                push_digits(&mut out, &d);
            }
        } else {
            zero(&mut out, "0");
        }
        return out;
    }
    let (digits, exp) = round_significant_msvc(a, n as usize);
    // A carry may have moved the first digit up one decade: keep `precision` fractional
    // digits by appending a zero.
    let mut digits = digits;
    if exp as i64 > e10 {
        digits.push(b'0');
    }
    let int_len = exp as i64 + 1;
    if int_len <= 0 {
        out.push('0');
        if precision > 0 {
            out.push('.');
            for _ in 0..(-int_len) {
                out.push('0');
            }
            push_digits(&mut out, &digits);
        }
    } else {
        let int_len = int_len as usize;
        push_digits(&mut out, &digits[..int_len]);
        if precision > 0 {
            out.push('.');
            push_digits(&mut out, &digits[int_len..]);
        }
    }
    out
}

/// `boost::lexical_cast<std::string>(T)`.
pub trait LexicalString {
    /// Converts `self` the way `boost::lexical_cast<std::string>` does.
    fn lexical_string(&self) -> String;
}

impl LexicalString for f64 {
    /// boost `snprintf("%.17g")` (`max_digits10`) through the MSVC CRT; see [`format_g`].
    fn lexical_string(&self) -> String {
        format_g(*self, 17)
    }
}

impl LexicalString for f32 {
    /// boost `snprintf("%.9g", double(v))` (`max_digits10`) through the MSVC CRT.
    fn lexical_string(&self) -> String {
        format_g(*self as f64, 9)
    }
}

macro_rules! int_lexical_string {
    ($($t:ty),*) => {$(
        impl LexicalString for $t {
            fn lexical_string(&self) -> String {
                self.to_string()
            }
        }
    )*};
}
int_lexical_string!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

impl LexicalString for bool {
    /// `lexical_cast<std::string>(bool)` is `"1"`/`"0"`.
    fn lexical_string(&self) -> String {
        if *self { "1".into() } else { "0".into() }
    }
}

impl LexicalString for str {
    fn lexical_string(&self) -> String {
        self.to_string()
    }
}

impl LexicalString for String {
    fn lexical_string(&self) -> String {
        self.clone()
    }
}

/// Free-function form of [`LexicalString`].
pub fn lexical_cast_string<T: LexicalString + ?Sized>(v: &T) -> String {
    v.lexical_string()
}

// ---------------------------------------------------------------------------
// value -> string: pwiz::util::toString (boost::spirit::karma)
// ---------------------------------------------------------------------------

/// pwiz `pwiz::util::RealConvertPolicy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RealConvertPolicy {
    /// Fixed notation for 1e-3 <= |x| < 1e5 (and 0), scientific otherwise.
    AutoNotation,
    /// Always fixed notation.
    FixedNotation,
    /// Always scientific notation.
    ScientificNotation,
}

fn pow10_table() -> &'static [f64] {
    static T: OnceLock<Vec<f64>> = OnceLock::new();
    T.get_or_init(|| {
        (0..=308)
            .map(|i| format!("1e{i}").parse::<f64>().expect("pow10"))
            .collect()
    })
}

macro_rules! karma_real {
    ($name:ident, $t:ty, $max_exp10:expr) => {
        fn $name(value: $t, precision: u32, policy: RealConvertPolicy) -> String {
            #[inline]
            fn pow10(dim: i64) -> $t {
                pow10_table()[dim as usize] as $t
            }
            #[inline]
            fn trunc_to_long(n: $t) -> i64 {
                if n.is_sign_negative() {
                    n.ceil() as i64
                } else {
                    n.floor() as i64
                }
            }
            fn int_inserter(n: $t) -> String {
                if n.abs() < (i64::MAX as $t) {
                    return (n as i64).to_string();
                }
                let num = n;
                let mut n = n;
                let mut exp = 0i64;
                let mut digits = Vec::new();
                loop {
                    let d = (n % 10.0).floor() as i64;
                    digits.push(char::from(b'0' + d as u8));
                    exp += 1;
                    n = (num / pow10(exp)).floor();
                    if n == 0.0 {
                        break;
                    }
                }
                digits.iter().rev().collect()
            }

            let mut out = String::new();
            if value.is_nan() || value.is_infinite() {
                if value.is_sign_negative() {
                    out.push('-');
                }
                out.push_str(if value.is_nan() { "nan" } else { "inf" });
                return out;
            }
            let fixed = match policy {
                RealConvertPolicy::FixedNotation => true,
                RealConvertPolicy::ScientificNotation => false,
                RealConvertPolicy::AutoNotation => {
                    if value == 0.0 {
                        true
                    } else {
                        let a = value.abs() as f64;
                        (1e-3..1e5).contains(&a)
                    }
                }
            };
            let mut n = value;
            let mut sign_val = false;
            if n.is_sign_negative() {
                n = -n;
                sign_val = true;
            }
            let mut precexp_offset = false;
            let mut dim: $t = 0.0;
            if !fixed && n != 0.0 {
                dim = n.log10();
                if dim > 0.0 {
                    n /= pow10(trunc_to_long(dim));
                } else if n < 1.0 {
                    let exp = trunc_to_long(-dim);
                    dim = -(exp as $t);
                    if exp > $max_exp10 {
                        n *= pow10($max_exp10);
                        n *= pow10(exp - $max_exp10);
                    } else {
                        n *= pow10(exp);
                    }
                    if n < 1.0 {
                        n *= 10.0;
                        dim -= 1.0;
                        precexp_offset = true;
                    }
                }
            }
            let precexp = pow10(precision as i64);
            let mut integer_part = n.trunc();
            let mut fractional_part = n - integer_part;
            if precexp_offset {
                fractional_part = ((fractional_part * precexp + 0.5) * 10.0).floor() / 10.0;
            } else {
                fractional_part = (fractional_part * precexp + 0.5).floor();
            }
            if fractional_part >= precexp {
                fractional_part = (fractional_part - precexp).floor();
                integer_part += 1.0;
                if integer_part >= 10.0 && !fixed {
                    integer_part /= 10.0;
                    dim += 1.0;
                }
            }
            let long_int_part = integer_part.floor();
            let mut long_frac_part = fractional_part;
            let mut prec = precision;
            {
                let frac_part_floor = long_frac_part;
                if long_frac_part != 0.0 {
                    while prec != 0 && (long_frac_part % 10.0).floor() as i64 == 0 {
                        long_frac_part = (long_frac_part / 10.0).floor();
                        prec -= 1;
                    }
                } else {
                    prec = 0;
                }
                if precision != prec {
                    long_frac_part = frac_part_floor / pow10((precision - prec) as i64);
                }
            }
            if sign_val && long_int_part == 0.0 && long_frac_part == 0.0 {
                sign_val = false;
            }
            if sign_val {
                out.push('-');
            }
            out.push_str(&int_inserter(long_int_part));
            out.push('.');
            // fraction_part(sink, long_frac_part, prec, precision)
            let mut digits: $t = if long_frac_part == 0.0 {
                1.0
            } else {
                (long_frac_part + 1.0).log10().ceil()
            };
            while digits < prec as $t {
                out.push('0');
                digits += 1.0;
            }
            if precision != 0 {
                out.push_str(&int_inserter(long_frac_part));
            }
            if !fixed {
                let e = trunc_to_long(dim);
                out.push('e');
                if e < 0 {
                    out.push('-');
                }
                if e.abs() < 10 {
                    out.push('0');
                }
                out.push_str(&e.abs().to_string());
            }
            out
        }
    };
}

karma_real!(karma_f64, f64, 308);
karma_real!(karma_f32, f32, 38);

/// `pwiz::util::toString(double, policy)`: karma real generator with 12 fractional digits.
pub fn to_string_f64(value: f64, policy: RealConvertPolicy) -> String {
    // pwiz HACK: karma overflows on subnormals, so pwiz clamps to the normal range
    let v = if value > 0.0 {
        value.max(f64::MIN_POSITIVE)
    } else if value < 0.0 {
        value.min(-f64::MIN_POSITIVE)
    } else {
        value
    };
    karma_f64(v, 12, policy)
}

/// `pwiz::util::toString(float, policy)`: karma real generator with 5 fractional digits.
pub fn to_string_f32(value: f32, policy: RealConvertPolicy) -> String {
    let v = if value > 0.0 {
        value.max(f32::MIN_POSITIVE)
    } else if value < 0.0 {
        value.min(-f32::MIN_POSITIVE)
    } else {
        value
    };
    karma_f32(v, 5, policy)
}

/// Value conversion used by `ParamContainer::set` (pwiz `toString` overloads,
/// templated `set` falls back to `lexical_cast<std::string>`).
pub trait SetValue {
    /// Text pwiz would store for this value.
    fn set_value_string(&self) -> String;
}

impl SetValue for f64 {
    /// `set(cvid, double)` -> `toString(double)` (karma, 12 fractional digits).
    fn set_value_string(&self) -> String {
        to_string_f64(*self, RealConvertPolicy::AutoNotation)
    }
}

impl SetValue for f32 {
    /// `set(cvid, float)` -> `toString(float)` (karma, 5 fractional digits).
    fn set_value_string(&self) -> String {
        to_string_f32(*self, RealConvertPolicy::AutoNotation)
    }
}

impl SetValue for bool {
    /// `set<bool>` specialisation: `"true"`/`"false"`.
    fn set_value_string(&self) -> String {
        if *self { "true".into() } else { "false".into() }
    }
}

macro_rules! int_set_value {
    ($($t:ty),*) => {$(
        impl SetValue for $t {
            fn set_value_string(&self) -> String {
                self.to_string()
            }
        }
    )*};
}
int_set_value!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

impl SetValue for &str {
    fn set_value_string(&self) -> String {
        (*self).to_string()
    }
}

impl SetValue for String {
    fn set_value_string(&self) -> String {
        self.clone()
    }
}

impl SetValue for &String {
    fn set_value_string(&self) -> String {
        (*self).clone()
    }
}

/// Value conversion used by the pwiz `CVParam(cvid, value, units)` constructors
/// (`boost::lexical_cast<std::string>`, `bool` specialised to `"true"`/`"false"`).
pub trait CvParamValue {
    /// Text pwiz's CVParam constructor stores for this value.
    fn cv_param_value_string(&self) -> String;
}

impl CvParamValue for f64 {
    fn cv_param_value_string(&self) -> String {
        self.lexical_string()
    }
}

impl CvParamValue for f32 {
    fn cv_param_value_string(&self) -> String {
        self.lexical_string()
    }
}

impl CvParamValue for bool {
    fn cv_param_value_string(&self) -> String {
        if *self { "true".into() } else { "false".into() }
    }
}

macro_rules! int_cv_param_value {
    ($($t:ty),*) => {$(
        impl CvParamValue for $t {
            fn cv_param_value_string(&self) -> String {
                self.to_string()
            }
        }
    )*};
}
int_cv_param_value!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

impl CvParamValue for &str {
    fn cv_param_value_string(&self) -> String {
        (*self).to_string()
    }
}

impl CvParamValue for String {
    fn cv_param_value_string(&self) -> String {
        self.clone()
    }
}

impl CvParamValue for &String {
    fn cv_param_value_string(&self) -> String {
        (*self).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strtod_prefix_rules() {
        assert_eq!(strtod("1.5abc"), (1.5, 3));
        assert_eq!(strtod("  -2e3x"), (-2000.0, 6));
        assert_eq!(strtod("1e"), (1.0, 1));
        assert_eq!(strtod(".5"), (0.5, 2));
        assert_eq!(strtod("5."), (5.0, 2));
        assert_eq!(strtod("."), (0.0, 0));
        assert_eq!(strtod("abc"), (0.0, 0));
        assert_eq!(strtod("0x10"), (16.0, 4));
        assert_eq!(strtod("0x"), (0.0, 1));
        assert_eq!(strtod("INFINITY").0, f64::INFINITY);
        assert!(strtod("nan(123)").0.is_nan());
        assert_eq!(strtod("nan(123)").1, 8);
        assert_eq!(strtod("1e400").0, f64::INFINITY);
    }

    #[test]
    fn lexical_cast_rules() {
        assert_eq!(i32::lexical_cast("1.9").unwrap(), 1);
        assert_eq!(i32::lexical_cast(" 42 ").unwrap(), 42);
        assert!(i32::lexical_cast("abc").is_err());
        assert!(i32::lexical_cast("3000000000").is_err());
        assert_eq!(i64::lexical_cast("3000000000").unwrap(), 3_000_000_000);
        assert_eq!(u32::lexical_cast("-1").unwrap(), u32::MAX);
        assert_eq!(f64::lexical_cast("2000.012345").unwrap(), 2000.012345);
        assert!(f64::lexical_cast("x").is_err());
        assert_eq!(f64::lexical_cast("0").unwrap(), 0.0);
        assert!(bool::lexical_cast("1").unwrap());
        assert!(!bool::lexical_cast("FALSE").unwrap());
        assert!(bool::lexical_cast("no").unwrap());
        assert!(!bool::param_value_as("1").unwrap());
        assert_eq!(String::param_value_as("").unwrap(), "0");
        assert_eq!(i32::param_value_as("").unwrap(), 0);
    }

    #[test]
    fn lexical_string_double() {
        assert_eq!(2000.012345f64.lexical_string(), "2000.0123450000001");
        assert_eq!(0.1f64.lexical_string(), "0.10000000000000001");
        assert_eq!(420.0f64.lexical_string(), "420");
        assert_eq!(5.8905f64.lexical_string(), "5.8905000000000003");
        assert_eq!(1e20f64.lexical_string(), "1e+20");
        assert_eq!(1.5e-5f64.lexical_string(), "1.5e-05");
        assert_eq!(1.5f32.lexical_string(), "1.5");
        assert_eq!(0.1f32.lexical_string(), "0.100000001");
    }

    #[test]
    fn msvc_g_ties_round_away_from_zero() {
        // oracle values (msconvert 3.0.26121, MSVC UCRT)
        assert_eq!(format_g_msvc(26488.14453125, 12), "26488.1445313");
        assert_eq!(format_g_msvc(340.00390625, 10), "340.0039063");
        assert_eq!(format_g_msvc(1443.3203125, 10), "1443.320313");
        assert_eq!(format_g_msvc(65.658203125, 10), "65.65820313");
        assert_eq!(format_g_msvc(52.890625, 7), "52.89063");
        assert_eq!(format_g_msvc(30680.625, 7), "30680.63");
        assert_eq!(format_g_msvc(369351.25, 7), "369351.3");
        assert_eq!(format_g_msvc(-52.890625, 7), "-52.89063");
        // carries
        assert_eq!(format_g_msvc(9999999.5, 7), "1e+07");
        assert_eq!(format_g_msvc(9.5, 1), "1e+01");
        assert_eq!(format_g_msvc(99.95, 3), "100");
        assert_eq!(format_g_msvc(2.5, 1), "3");
        assert_eq!(format_g_msvc(0.125, 2), "0.13");
        assert_eq!(format_g_msvc(0.0625, 2), "0.063");
        // just off a tie
        assert_eq!(format_g_msvc(2.499_999_999_999_999_6, 1), "2");
        assert_eq!(format_g_msvc(2.500_000_000_000_000_4, 1), "3");
        // layout
        assert_eq!(format_g_msvc(0.1, 7), "0.1");
        assert_eq!(format_g_msvc(110.0, 7), "110");
        assert_eq!(format_g_msvc(1.364412e8, 7), "1.364412e+08");
        assert_eq!(format_g_msvc(0.000_123_4, 12), "0.0001234");
        assert_eq!(format_g_msvc(0.000_012_34, 12), "1.234e-05");
        assert_eq!(format_g_msvc(1e-300, 12), "1e-300");
        assert_eq!(format_g_msvc(f64::MAX, 12), "1.79769313486e+308");
        assert_eq!(format_g_msvc(5e-324, 12), "4.94065645841e-324");
        assert_eq!(format_g_msvc(12345678901.0, 10), "1.23456789e+10");
        assert_eq!(format_g_msvc(1.0, 0), "1");
        // specials: UCRT spellings
        assert_eq!(format_g_msvc(0.0, 7), "0");
        assert_eq!(format_g_msvc(-0.0, 7), "-0");
        assert_eq!(format_g_msvc(f64::INFINITY, 7), "inf");
        assert_eq!(format_g_msvc(f64::NEG_INFINITY, 7), "-inf");
        assert_eq!(
            format_g_msvc(f64::from_bits(0xfff8_0000_0000_0000), 7),
            "-nan(ind)"
        );
        assert_eq!(
            format_g_msvc(f64::from_bits(0x7ff8_0000_0000_0000), 7),
            "nan"
        );
        assert_eq!(
            format_g_msvc(f64::from_bits(0x7ff0_0000_0000_0001), 7),
            "nan(snan)"
        );
        // boost lexical_cast spellings
        assert_eq!(format_g(f64::from_bits(0xfff8_0000_0000_0000), 17), "-nan");
        assert_eq!(format_g(f64::NEG_INFINITY, 17), "-inf");
        // a 17-digit tie through lexical_cast<string> (glibc: 1000000000000000.2)
        assert_eq!((1e15f64 + 0.25).lexical_string(), "1000000000000000.3");
        assert_eq!((1e15f64 + 0.75).lexical_string(), "1000000000000000.8");
        assert_eq!(1.5f32.lexical_string(), "1.5");
    }

    #[test]
    fn msvc_f() {
        assert_eq!(format_f_msvc(0.125, 2), "0.13");
        assert_eq!(format_f_msvc(-0.125, 2), "-0.13");
        assert_eq!(format_f_msvc(2.5, 0), "3");
        assert_eq!(format_f_msvc(0.5, 0), "1");
        assert_eq!(format_f_msvc(0.4, 0), "0");
        assert_eq!(format_f_msvc(0.05, 1), "0.1"); // 0.05000000000000000277 > tie
        assert_eq!(format_f_msvc(0.0625, 3), "0.063");
        assert_eq!(format_f_msvc(0.00625, 1), "0.0");
        assert_eq!(format_f_msvc(0.96, 1), "1.0");
        assert_eq!(format_f_msvc(9.995, 2), "9.99"); // 9.9949999999999992184
        assert_eq!(format_f_msvc(99.5, 0), "100");
        assert_eq!(format_f_msvc(1234.5678, 3), "1234.568");
        assert_eq!(format_f_msvc(0.0, 3), "0.000");
        assert_eq!(format_f_msvc(-0.0, 1), "-0.0");
        assert_eq!(format_f_msvc(-0.001, 1), "-0.0");
        assert_eq!(format_f_msvc(1e20, 1), "100000000000000000000.0");
        assert_eq!(format_f_msvc(f64::NEG_INFINITY, 3), "-inf");
    }

    /// Exact decimal expansion, half away from zero: the definition `format_g_msvc` implements.
    fn reference_g(v: f64, p: usize) -> String {
        let s = format!("{:.800e}", v.abs());
        let (m, e) = s.split_once('e').unwrap();
        let mut d: Vec<u8> = m.bytes().filter(u8::is_ascii_digit).collect();
        let mut exp: i32 = e.parse().unwrap();
        let up = d[p] >= b'5';
        d.truncate(p);
        if up {
            let mut i = p;
            loop {
                if i == 0 {
                    d.insert(0, b'1');
                    d.truncate(p);
                    exp += 1;
                    break;
                }
                i -= 1;
                if d[i] == b'9' {
                    d[i] = b'0';
                } else {
                    d[i] += 1;
                    break;
                }
            }
        }
        // these p digits are not a tie at p digits: the half-even Rust formatter lays them out
        let text = format!(
            "{}{}.{}e{}",
            if v < 0.0 { "-" } else { "" },
            d[0] as char,
            std::str::from_utf8(&d[1..]).unwrap(),
            exp
        );
        let w: f64 = text.parse().unwrap();
        let ew = format!("{:.*e}", p - 1, w.abs());
        let (wm, we) = ew.split_once('e').unwrap();
        let wd: Vec<u8> = wm.bytes().filter(u8::is_ascii_digit).collect();
        if wd == d && we.parse::<i32>().unwrap() == exp {
            format_g_msvc(w, p)
        } else {
            // the decimal is not representable closely enough at this precision (p > 15);
            // compare digits only
            panic!("reference could not lay out {v:e} at {p}")
        }
    }

    #[test]
    fn msvc_g_matches_exact_reference() {
        let mut x: u64 = 0x2545_f491_4f6c_dd1d;
        for i in 0..100_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let v = match i % 3 {
                // float32 widened: frequent exact ties
                0 => f32::from_bits(0x4000_0000 | (x as u32 & 0x0fff_ffff)) as f64,
                // n / 2^j: exact expansions ending in 5
                1 => ((x >> 11) | 1) as f64 / 2f64.powi((x >> 58) as i32),
                _ => f64::from_bits((x & 0x000f_ffff_ffff_ffff) | 0x4070_0000_0000_0000),
            };
            let v = if x & 2 == 0 { v } else { -v };
            let p = 1 + (x >> 20) as usize % 12;
            assert_eq!(format_g_msvc(v, p), reference_g(v, p), "{v:e} at {p}");
        }
    }

    #[test]
    fn karma_to_string() {
        let t = |v: f64| to_string_f64(v, RealConvertPolicy::AutoNotation);
        assert_eq!(t(0.0), "0.0");
        assert_eq!(t(5.0), "5.0");
        assert_eq!(t(0.1), "0.1");
        assert_eq!(t(0.05), "0.05");
        assert_eq!(t(123.4), "123.4");
        assert_eq!(t(-123.4), "-123.4");
        assert_eq!(t(2000.012345), "2000.012345");
        assert_eq!(t(1.0 / 3.0), "0.333333333333");
        assert_eq!(t(100000.0), "1.0e05");
        assert_eq!(t(123456.789), "1.23456789e05");
        assert_eq!(t(0.0005), "5.0e-04");
        assert_eq!(t(0.000123), "1.23e-04");
        assert_eq!(t(1e300), "1.0e300");
        assert_eq!(t(f64::NAN), "nan");
        assert_eq!(t(f64::NEG_INFINITY), "-inf");
        assert_eq!(
            to_string_f64(1234567.5, RealConvertPolicy::FixedNotation),
            "1234567.5"
        );
        assert_eq!(
            to_string_f64(1.5, RealConvertPolicy::ScientificNotation),
            "1.5e00"
        );
        assert_eq!(to_string_f32(0.1, RealConvertPolicy::AutoNotation), "0.1");
        assert_eq!(
            to_string_f32(1.0 / 3.0, RealConvertPolicy::AutoNotation),
            "0.33333"
        );
    }
}
