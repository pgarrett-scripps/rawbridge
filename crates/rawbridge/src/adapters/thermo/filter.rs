// Original work for msconvert-rs (Apache-2.0). Reimplements, from oracle output, the scan
// filter text that pwiz copies from Thermo's RawFileReader (`ScanInfo::filter`); no pwiz or
// vendor code is ported here. pwiz's own filter parser (ScanFilter.cpp) is LGPL and not used.

//! Thermo scan filter strings.
//!
//! Grammar, in the order the oracle writes the tokens:
//! `<analyzer> <polarity> <c|p> <ionization> [sid=<energy>] [cv=<voltage>] [t|r] [d] [w] [sa]
//! [E] <scan type> [lock] [msx] ms[<n>] [<precursor>@<activation><energy>[@<activation><energy>] ...]
//! [<low>-<high>[, ...]]`.
//! Masses are written with the file's filter mass precision (2 or 4 decimals), energies and
//! voltages with two. Tokens whose source fields are not known (for example
//! ultra "u") are never written.

use crate::adapters::thermo::detail::ScanType;
use crate::adapters::thermo::raw::ScanInfo;
use rawbridge_msdata::io::{Error, Result};
use std::fmt::Write;

/// `value` with `decimals` fractional digits, rounding the exact binary value half away from
/// zero as RawFileReader (.NET) does: 895.28125 gives "895.2813" at 4 decimals (observed in
/// oracle output), where Rust's formatter gives "895.2812".
pub fn fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return format!("{value:.decimals$}");
    }
    // Rust prints the exact decimal expansion; 1100 digits cover any f64 fraction.
    round_decimal(&format!("{:.1100}", value.abs()), value < 0.0, decimals)
}

/// An activation energy with two decimals, rounded from its value at 15 significant digits:
/// the f64 nearest 19.915 is 19.91499..., which the oracle prints "@cid19.92" (PXD020246
/// scan 30), as .NET formats from 15 significant digits.
fn fixed_energy(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return fixed(value, 2);
    }
    let sci = format!("{:.14e}", value.abs());
    let Some((mantissa, exp)) = sci.split_once('e') else {
        return fixed(value, 2);
    };
    let Ok(exp) = exp.parse::<i32>() else {
        return fixed(value, 2);
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    // place the decimal point: digits holds d.dddd... x 10^exp
    let plain = if exp >= 0 {
        let point = exp as usize + 1;
        if point >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point - digits.len()))
        } else {
            format!("{}.{}", &digits[..point], &digits[point..])
        }
    } else {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    };
    round_decimal(&plain, value < 0.0, 2)
}

/// Rounds a plain decimal string (digits, a point, digits) half up to `decimals` places.
fn round_decimal(exact: &str, negative: bool, decimals: usize) -> String {
    let (int_part, frac) = exact.split_once('.').expect("fixed notation");
    let mut digits: Vec<u8> = int_part
        .bytes()
        .chain(frac.bytes().take(decimals))
        .collect();
    let round_up = frac.as_bytes().get(decimals).is_some_and(|&d| d >= b'5');
    if round_up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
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
    let n_int = digits.len() - decimals;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(std::str::from_utf8(&digits[..n_int]).expect("ascii"));
    if decimals > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&digits[n_int..]).expect("ascii"));
    }
    out
}

#[cfg(test)]
mod energy_tests {
    #[test]
    fn energy_rounds_from_15_significant_digits() {
        assert_eq!(super::fixed_energy(19.915), "19.92");
        assert_eq!(super::fixed_energy(35.0), "35.00");
        assert_eq!(super::fixed_energy(14.557), "14.56");
        assert_eq!(super::fixed_energy(0.5), "0.50");
        assert_eq!(super::fixed(19.915, 2), "19.91");
    }
}

/// Renders the filter string of a scan.
pub fn render(info: &ScanInfo, precision: usize) -> Result<String> {
    use rawbridge_thermo::Analyzer as A;
    let p = &info.event.preamble;
    let mut out = String::with_capacity(96);
    out.push_str(match p.analyzer() {
        // byte 40 = 6 on the SRM scans of TSQ Altis files (PXD072595, PXD064022), for which
        // the oracle writes no analyzer token ("+ c ESI SRM ms2 ...")
        None if p.bytes.get(40) == Some(&6) && info.scan_type == ScanType::Srm => "",
        // nor on an LCQ ("+ c NSI Full ms", PXD000187)
        None if p.bytes.get(40) == Some(&6) && super::raw::is_lcq(info.entry) => "",
        Some(A::ITMS) => "ITMS",
        Some(A::TQMS) => "TQMS",
        Some(A::SQMS) => "SQMS",
        Some(A::TOFMS) => "TOFMS",
        Some(A::FTMS) => "FTMS",
        Some(A::Sector) => "SECTOR",
        Some(A::ASTMS) => "ASTMS",
        None | Some(_) => {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {}: unknown mass analyzer code {} in the scan event",
                info.scan,
                p.bytes.get(40).copied().unwrap_or(0)
            )));
        }
    });
    out.push_str(match p.polarity() {
        Some(rawbridge_thermo::Polarity::Positive) => " +",
        Some(rawbridge_thermo::Polarity::Negative) => " -",
        None => "",
        Some(_) => {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {}: unknown polarity code {} in the scan event",
                info.scan,
                p.bytes.get(4).copied().unwrap_or(0)
            )));
        }
    });
    out.push_str(if info.is_profile_scan() { " p" } else { " c" });
    use rawbridge_thermo::Ionization as I;
    if let Some(ion) = p.ionization() {
        out.push(' ');
        out.push_str(match ion {
            I::EI => "EI",
            I::CI => "CI",
            I::FABI => "FAB",
            I::ESI => "ESI",
            I::APCI => "APCI",
            I::NSI => "NSI",
            I::TSI => "TSP",
            I::FDI => "FD",
            I::MALDI => "MALDI",
            I::GDI => "GD",
            _ => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Thermo] scan {}: unknown ionization code {} in the scan event",
                    info.scan,
                    p.bytes.get(11).copied().unwrap_or(0)
                )));
            }
        });
    }
    let rapid = info.rapid_scan()?;
    if info.source_cid_on() {
        if let Some(token) = unverified_with_sid(rapid, info.wideband(), has_sa(info)) {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {}: the filter order of \"sid=\" against \"{token}\" is not verified",
                info.scan
            )));
        }
        let _ = write!(out, " sid={}", fixed(info.source_offset_voltage()?, 2));
    }
    if info.turbo_scan() && rapid {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {}: both turbo and rapid scan rate are set",
            info.scan
        )));
    }
    let faims_cv = if info.faims_on() {
        info.compensation_voltage()
    } else {
        None
    };
    // observed orders: "NSI t Full", "NSI r d Full", "NSI cv=-55.00 d Full" (PXD066683),
    // "NSI d sa Full", "NSI cv=-85.00 d sa Full" (PXD067389), "NSI cv=-35.00 r d Full"
    // (PXD081612: "cv=" before the scan rate), "NSI cv=-40.00 t d Full" (MSV000098360),
    // "NSI d w Full" (PXD022452), "NSI r d w Full" (PXD029089), "NSI sid=10.00 t Full"
    // (source_cid_test_3scans), "NSI sid=26.00 d Full" (PXD055586). Unobserved, refused:
    // "cv=" with "sid=", "w" with "t", "cv=" or "sa", and "sid=" with "r", "w" or "sa"
    // (checked above).
    if info.wideband() && (info.turbo_scan() || faims_cv.is_some() || has_sa(info)) {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {}: the filter order of the wideband token \"w\" against \"t\", \"cv=\" or \"sa\" is not verified",
            info.scan
        )));
    }
    if faims_cv.is_some() && info.source_cid_on() {
        return Err(Error::Unsupported(format!(
            "[Reader_Thermo] scan {}: the filter order of \"sid=\" against \"cv=\" is not verified",
            info.scan
        )));
    }
    if let Some(cv) = faims_cv {
        let _ = write!(out, " cv={}", fixed(cv, 2));
    }
    if info.turbo_scan() {
        out.push_str(" t");
    }
    if rapid {
        out.push_str(" r");
    }
    if info.is_dependent() {
        out.push_str(" d");
    }
    if info.wideband() {
        out.push_str(" w");
    }
    if has_sa(info) {
        // observed for EThcD: "FTMS + c NSI d sa Full ms2 ..."
        out.push_str(" sa");
    }
    if info.enhanced() {
        // "ITMS + c NSI E Full ms" (PXD000312); no other token beside it is observed
        let plain = !(info.source_cid_on()
            || faims_cv.is_some()
            || info.turbo_scan()
            || rapid
            || info.is_dependent()
            || info.lock_mass()
            || info.is_msx);
        if !plain || info.scan_type != ScanType::Full || info.ms_order != 1 {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {}: the enhanced token \"E\" is verified on plain full MS1 scans only",
                info.scan
            )));
        }
        out.push_str(" E");
    }
    out.push(' ');
    out.push_str(match info.scan_type {
        ScanType::Full => "Full",
        ScanType::Zoom => "Z",
        ScanType::Sim => "SIM",
        ScanType::Srm => "SRM",
        ScanType::Crm => "CRM",
        ScanType::Q1 => "Q1MS",
        ScanType::Q3 => "Q3MS",
        ScanType::Unknown => "Full",
    });
    // lock mass: preamble byte 42 = 0 ("Full lock ms" on 1073 MS1 scans of MSV000096510;
    // 1 on its 122 other MS1 scans, 2 in files without lock mass)
    if info.lock_mass() {
        if !lock_verified(info.scan_type, info.is_msx, info.ms_order) {
            return Err(Error::Unsupported(format!(
                "[Reader_Thermo] scan {}: the lock mass token \"lock\" is verified on plain full MS1 scans only",
                info.scan
            )));
        }
        out.push_str(" lock");
    }
    if info.is_msx {
        out.push_str(" msx");
    }
    if info.ms_order == 1 {
        out.push_str(" ms");
    } else {
        let _ = write!(out, " ms{}", info.ms_order);
    }
    let reactions = if info.ms_order > 1 {
        &info.event.reactions[..]
    } else {
        &[]
    };
    for r in reactions {
        let token = crate::adapters::thermo::raw::PrecursorInfo::token(r.unknown_long1);
        // a chained activation (EThcD/ETciD supplemental step, validated when the precursors
        // were built) continues the previous token: "766.3613@etd123.04@hcd28.00"
        if !crate::adapters::thermo::raw::is_chained(r.unknown_long1) {
            let _ = write!(out, " {}", fixed(r.precursor_mz, precision));
        }
        // no activation token: the SRM reaction word 12 (TSQ Altis), written as the bare
        // precursor mass ("SRM ms2 546.593 [...]")
        if !token.is_empty() {
            // 15-significant-digit rounding is verified on SRM scans only (PXD020246)
            let energy = if info.scan_type == ScanType::Srm {
                fixed_energy(r.energy)
            } else {
                fixed(r.energy, 2)
            };
            let _ = write!(out, "@{}{}", token, energy);
        }
    }
    let ranges = info.scan_ranges();
    if !ranges.is_empty() {
        out.push_str(" [");
        for (i, (lo, hi)) in ranges.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{}-{}", fixed(*lo, precision), fixed(*hi, precision));
        }
        out.push(']');
    }
    // no analyzer token (TSQ SRM): the filter starts with the polarity
    if out.starts_with(' ') {
        out.remove(0);
    }
    Ok(out)
}

/// The token among "r", "w" and "sa" whose order against "sid=" no fixture shows. "sid=" is
/// observed with "t" (source_cid_test_3scans) and "d" (PXD055586) only.
fn unverified_with_sid(rapid: bool, wideband: bool, sa: bool) -> Option<&'static str> {
    if rapid {
        Some("r")
    } else if wideband {
        Some("w")
    } else if sa {
        Some("sa")
    } else {
        None
    }
}

/// "lock" is observed on full MS1 scans only ("Full lock ms", MSV000096510).
fn lock_verified(scan_type: ScanType, is_msx: bool, ms_order: i32) -> bool {
    scan_type == ScanType::Full && !is_msx && ms_order <= 1
}

/// The scan has a supplemental activation, the filter token "sa".
fn has_sa(info: &ScanInfo) -> bool {
    info.supplemental_activation_type != crate::adapters::thermo::detail::activation::UNKNOWN
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Token combinations no oracle file shows fail closed instead of guessing an order.
    #[test]
    fn unverified_sid_and_lock_combinations_fail_closed() {
        assert_eq!(unverified_with_sid(false, false, false), None);
        assert_eq!(unverified_with_sid(true, false, false), Some("r"));
        assert_eq!(unverified_with_sid(false, true, false), Some("w"));
        assert_eq!(unverified_with_sid(false, false, true), Some("sa"));
        assert!(lock_verified(ScanType::Full, false, 1));
        assert!(!lock_verified(ScanType::Sim, false, 1));
        assert!(!lock_verified(ScanType::Zoom, false, 1));
        assert!(!lock_verified(ScanType::Unknown, false, 1));
        assert!(!lock_verified(ScanType::Full, true, 1));
        assert!(!lock_verified(ScanType::Full, false, 2));
    }

    #[test]
    fn number_formatting() {
        assert_eq!(fixed(722.32421875, 2), "722.32");
        assert_eq!(fixed(419.3155517578125, 4), "419.3156");
        assert_eq!(fixed(111.3924789428711, 2), "111.39");
        assert_eq!(fixed(895.28125, 4), "895.2813");
        assert_eq!(fixed(-50.0, 2), "-50.00");
        assert_eq!(fixed(9.995, 2), "9.99"); // 9.995 is below the tie in binary
        assert_eq!(fixed("99.995000000000005".parse().unwrap(), 2), "100.00");
        assert_eq!(fixed(0.125, 2), "0.13");
        assert_eq!(fixed(-0.001, 2), "-0.00"); // .NET Core keeps the sign
    }
}
