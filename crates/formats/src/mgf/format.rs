// Ported from ProteoWizard pwiz/data/msdata/Serializer_MGF.cpp (nosci10_policy) at ed8dc8a (Apache-2.0). See NOTICE.
// The fixed-notation real generator reproduces boost::spirit::karma::real_inserter (Boost Software
// License 1.0) as already reimplemented in rawbridge_msdata::model's `lexical` module (karma_real), specialised
// here to the MGF writer's policy: fixed notation, at most 10 fractional digits.

//! Number formatting used by the MGF writer.
//!
//! - [`nosci10`]: `karma::real_generator<double, nosci10_policy<double>>` (peak intensities).
//! - [`ostream_g10`]: `os << double` after `os << std::setprecision(10)` (`%.10g`; peak m/z and
//!   `RTINSECONDS`).

/// `os << double` with `setprecision(10)` and the default float field: `printf("%.10g")` as the
/// oracle's MSVC runtime does it.
///
/// MSVC rounds an exact decimal tie half away from zero (`340.00390625` gives `340.0039063`),
/// where Rust and glibc round half to even (`340.0039062`). Float32 m/z values widened to double
/// hit such ties often, so this matters for byte parity. See [`rawbridge_msdata::model::lexical::format_g_msvc`].
pub fn ostream_g10(v: f64) -> String {
    rawbridge_msdata::model::lexical::format_g_msvc(v, 10)
}

fn pow10(dim: u32) -> f64 {
    10f64.powi(dim as i32)
}

/// karma `int_inserter` for a non-negative integral double.
fn int_inserter(n: f64) -> String {
    if n.abs() < (i64::MAX as f64) {
        return (n as i64).to_string();
    }
    let num = n;
    let mut n = n;
    let mut exp = 0i32;
    let mut digits = Vec::new();
    loop {
        let d = (n % 10.0).floor() as i64;
        digits.push(char::from(b'0' + d as u8));
        exp += 1;
        n = (num / 10f64.powi(exp)).floor();
        if n == 0.0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// `nosci10`: karma real generator, fixed notation, up to 10 fractional digits with trailing
/// zeros trimmed but at least one fractional digit (`72.0`, `1818.6374511719`).
pub fn nosci10(value: f64) -> String {
    const PRECISION: u32 = 10;
    let mut out = String::new();
    if value.is_nan() || value.is_infinite() {
        if value.is_sign_negative() {
            out.push('-');
        }
        out.push_str(if value.is_nan() { "nan" } else { "inf" });
        return out;
    }
    let mut n = value;
    let mut sign_val = false;
    if n.is_sign_negative() {
        n = -n;
        sign_val = true;
    }
    let precexp = pow10(PRECISION);
    let mut integer_part = n.trunc();
    let mut fractional_part = ((n - integer_part) * precexp + 0.5).floor();
    if fractional_part >= precexp {
        fractional_part = (fractional_part - precexp).floor();
        integer_part += 1.0;
    }
    let long_int_part = integer_part.floor();
    let mut long_frac_part = fractional_part;
    let mut prec = PRECISION;
    let frac_part_floor = long_frac_part;
    if long_frac_part != 0.0 {
        while prec != 0 && (long_frac_part % 10.0).floor() as i64 == 0 {
            long_frac_part = (long_frac_part / 10.0).floor();
            prec -= 1;
        }
    } else {
        prec = 0;
    }
    if PRECISION != prec {
        long_frac_part = frac_part_floor / pow10(PRECISION - prec);
    }
    if sign_val && long_int_part == 0.0 && long_frac_part == 0.0 {
        sign_val = false;
    }
    if sign_val {
        out.push('-');
    }
    out.push_str(&int_inserter(long_int_part));
    out.push('.');
    let mut digits: f64 = if long_frac_part == 0.0 {
        1.0
    } else {
        (long_frac_part + 1.0).log10().ceil()
    };
    while digits < prec as f64 {
        out.push('0');
        digits += 1.0;
    }
    out.push_str(&int_inserter(long_frac_part));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nosci10_matches_oracle_text() {
        // Values seen in oracle MGF output (3.0.26121).
        assert_eq!(nosci10(72.0), "72.0");
        assert_eq!(nosci10(0.0), "0.0");
        assert_eq!(nosci10(-0.0), "0.0");
        assert_eq!(nosci10(1818.6374511719), "1818.6374511719");
        assert_eq!(nosci10(1818.637451171875), "1818.6374511719");
        assert_eq!(nosci10(0.05), "0.05");
        assert_eq!(nosci10(1e-11), "0.0");
        assert_eq!(nosci10(0.00000000006), "0.0000000001");
        assert_eq!(nosci10(123456789012.5), "123456789012.5");
        assert_eq!(nosci10(-2.5), "-2.5");
        assert_eq!(nosci10(0.99999999999), "1.0");
        assert_eq!(nosci10(f64::NAN), "nan");
        assert_eq!(nosci10(f64::NEG_INFINITY), "-inf");
    }

    #[test]
    fn g10() {
        assert_eq!(ostream_g10(129.0984344), "129.0984344");
        assert_eq!(ostream_g10(963.637533935), "963.6375339");
        assert_eq!(ostream_g10(60.0), "60");
        assert_eq!(ostream_g10(1e-5), "1e-05");
        assert_eq!(ostream_g10(12345678901.0), "1.23456789e+10");
        // exact ties round half away from zero (oracle: 340.0039063, 1443.320313, 65.65820313)
        assert_eq!(ostream_g10(340.00390625), "340.0039063");
        assert_eq!(ostream_g10(1443.3203125), "1443.320313");
        assert_eq!(ostream_g10(65.658203125), "65.65820313");
        assert_eq!(ostream_g10(-340.00390625), "-340.0039063");
        assert_eq!(ostream_g10(9999999999.5), "1e+10");
        assert_eq!(ostream_g10(0.00012207031250), "0.0001220703125");
        assert_eq!(ostream_g10(1.00000000005), "1");
    }
}
