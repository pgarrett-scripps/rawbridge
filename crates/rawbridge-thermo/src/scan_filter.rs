//! Thermo scan filter strings, as msconvert writes them: the one-line summary of a scan's acquisition
//! that search engines and viewers read and match on. [`crate::RawFileReader::scan_filter`] gives that
//! of a file's scan.
//!
//! The tokens, in the order msconvert writes them:
//!
//! ```text
//! <analyzer> <polarity> <c|p> <ionization> [sid=<energy>] [cv=<voltage>] [t|r] [d] [w] [sa] [E]
//!   <scan type> [lock] [msx] ms[<n>] [<precursor>@<activation><energy>[@<activation><energy>] ...]
//!   [<low>-<high>[, ...]]
//! ```
//!
//! Masses are written with the file's filter mass precision (2 or 4 decimals), energies and
//! voltages with two. Tokens whose source fields are not known (for example
//! ultra "u") are never written.
//!
//! - `FTMS + p NSI Full ms [350.0000-1500.0000]`
//! - `ITMS + c NSI d Full ms2 371.10@cid35.00 [90.00-385.00]`
//! - `FTMS + c NSI d sa Full ms2 766.3613@etd123.04@hcd28.00 [100.0000-1543.0000]` (EThcD)
//! - `ITMS + p NSI t Full ms3 599.77@hcd27.00 677.31@cid33.00 [107.00-605.00]` (MS3)
use std::fmt::Write as _;

use crate::scan_event::ScanEvent;
use crate::types::{Analyzer, MsPower, ScanType};

/// Renders the filter string of a scan as msconvert writes it, which is as RawFileReader renders it.
///
/// Reimplemented from msconvert's output; the module documentation has the grammar.
///
/// `lcq`: the scan is stored in an LCQ's packets. `faims_cv`: the compensation voltage, when FAIMS is
/// on. `doubt` is called with a key and a message for each doubt about how msconvert spells the string.
/// The error says which part of the event has no known spelling.
pub(crate) fn render(
    event: &ScanEvent,
    lcq: bool,
    precision: usize,
    faims_cv: Option<f64>,
    doubt: &mut dyn FnMut(&'static str, &str),
    out: &mut String,
) -> std::result::Result<(), String> {
    use crate::Ionization as I;
    out.clear();
    let p = &event.preamble;
    let byte = |i: usize| p.bytes.get(i).copied();
    let unknown = |what: &str, i: usize| {
        Err(format!(
            "unknown {what} code {} in the scan event",
            byte(i).unwrap_or(0)
        ))
    };
    let Some(ms_order) = p.ms_power().filter(|&l| l != MsPower::Undefined) else {
        return unknown("MS order", 6);
    };
    let ms_order = ms_order as u32;
    let scan_type = match p.scan_type() {
        Some(t) if t != ScanType::Undefined => t,
        _ => return unknown("scan type", 7),
    };
    match p.analyzer() {
        Some(analyzer) => out.push_str(match analyzer {
            Analyzer::Sector => "SECTOR",
            other => other.as_str(),
        }),
        // byte 40 = 6 on the SRM scans of TSQ Altis files (PXD072595, PXD064022), for which
        // the oracle writes no analyzer token ("+ c ESI SRM ms2 ..."), nor on an LCQ ("+ c NSI Full
        // ms", PXD000187)
        None if byte(40) == Some(6) && (scan_type == ScanType::Srm || lcq) => {}
        None => return unknown("mass analyzer", 40),
    }
    out.push_str(match p.polarity() {
        Some(crate::Polarity::Positive) => " +",
        Some(crate::Polarity::Negative) => " -",
        None => "",
    });
    let profile = p.scan_mode() == Some(crate::ScanMode::Profile);
    out.push_str(if profile { " p" } else { " c" });
    if let Some(ion) = p.ionization() {
        out.push(' ');
        out.push_str(match ion {
            I::FABI => "FAB",
            I::TSI => "TSP",
            I::FDI => "FD",
            I::GDI => "GD",
            other => other.as_str(),
        });
    }
    // Source CID on (preamble byte 8: 0 for every "sid=" filter token observed, 1 or 2 otherwise)
    let source_cid = byte(8) == Some(0);
    // Turbo scan rate (preamble byte 9: 0 for every "t" filter token observed, 1 on every
    // other scan; IT-HCD-SPS, source_cid_test_3scans scan 1, PXD016766 ITMS MS2)
    let turbo = byte(9) == Some(0);
    // Rapid ion-trap scan rate (preamble byte 129 of the 136-byte preamble: 1 on every "r" scan of
    // PXD016766, Orbitrap Eclipse ITMS MS2; 0 on every other Tribrid scan and 2 on every Q Exactive
    // scan observed)
    let rapid = match byte(129) {
        None | Some(0) | Some(2) => false,
        Some(1) => true,
        Some(b) => {
            doubt(
                "scan rate",
                &format!("unknown scan-rate value {b}, no token written"),
            );
            false
        }
    };
    let wideband = p.is_wideband();
    let dependent = p.is_dependent();
    // observed for EThcD: "FTMS + c NSI d sa Full ms2 ..."
    let sa = event.supplemental_activation().is_some();
    // Enhanced (preamble byte 45: 0 on the 869 MS1 scans of PXD000312 the oracle writes "E" for, 1 or
    // 2 elsewhere)
    let enhanced = byte(45) == Some(0);
    // lock mass: preamble byte 42 = 0 ("Full lock ms" on 1073 MS1 scans of MSV000096510;
    // 1 on its 122 other MS1 scans, 2 in files without lock mass)
    let lock = byte(42) == Some(0);
    let msx = event.is_multiplexed();
    if source_cid {
        if let Some(token) = unverified_with_sid(rapid, wideband, sa) {
            doubt(
                "sid order",
                &format!("the order of \"sid=\" and \"{token}\" is not known"),
            );
        }
        let Some(volts) = event.source_fragmentations.first() else {
            return Err(
                "source CID is on, but the scan event holds no source fragmentation value".into(),
            );
        };
        let _ = write!(out, " sid={}", fixed(*volts, 2));
    }
    if turbo && rapid {
        doubt("turbo and rapid", "both turbo and rapid scan rate are set");
    }
    // observed orders: "NSI t Full", "NSI r d Full", "NSI cv=-55.00 d Full" (PXD066683),
    // "NSI d sa Full", "NSI cv=-85.00 d sa Full" (PXD067389), "NSI cv=-35.00 r d Full"
    // (PXD081612: "cv=" before the scan rate), "NSI cv=-40.00 t d Full" (MSV000098360),
    // "NSI d w Full" (PXD022452), "NSI r d w Full" (PXD029089), "NSI sid=10.00 t Full"
    // (source_cid_test_3scans), "NSI sid=26.00 d Full" (PXD055586). Unobserved, written in this order with a warning:
    // "cv=" with "sid=", "w" with "t", "cv=" or "sa", and "sid=" with "r", "w" or "sa"
    // (checked above).
    if wideband && (turbo || faims_cv.is_some() || sa) {
        doubt(
            "wideband order",
            "the order of \"w\" and \"t\", \"cv=\" or \"sa\" is not known",
        );
    }
    if faims_cv.is_some() && source_cid {
        doubt(
            "sid and cv order",
            "the order of \"sid=\" and \"cv=\" is not known",
        );
    }
    if let Some(cv) = faims_cv {
        let _ = write!(out, " cv={}", fixed(cv, 2));
    }
    for (set, token) in [
        (turbo, " t"),
        (rapid, " r"),
        (dependent, " d"),
        (wideband, " w"),
        (sa, " sa"),
    ] {
        if set {
            out.push_str(token);
        }
    }
    if enhanced {
        // "ITMS + c NSI E Full ms" (PXD000312); no other token beside it is observed
        let others = source_cid || faims_cv.is_some() || turbo || rapid || dependent || lock || msx;
        if others || scan_type != ScanType::Full || ms_order != 1 {
            doubt("enhanced", "\"E\" is known on plain full MS1 scans only");
        }
        out.push_str(" E");
    }
    out.push_str(match scan_type {
        ScanType::Zoom => " Z",
        ScanType::Sim => " SIM",
        ScanType::Srm => " SRM",
        ScanType::Crm => " CRM",
        ScanType::Q1 => " Q1MS",
        ScanType::Q3 => " Q3MS",
        ScanType::Full | ScanType::Undefined => " Full",
    });
    if lock {
        if !lock_verified(scan_type, msx, ms_order) {
            doubt("lock", "\"lock\" is known on plain full MS1 scans only");
        }
        out.push_str(" lock");
    }
    if msx {
        out.push_str(" msx");
    }
    out.push_str(" ms");
    if ms_order > 1 {
        let _ = write!(out, "{ms_order}");
        for r in &event.reactions {
            // a chained activation (EThcD/ETciD supplemental step) continues the previous token:
            // "766.3613@etd123.04@hcd28.00"
            if !r.is_chained() {
                let _ = write!(out, " {}", fixed(r.precursor_mz, precision));
            }
            let token = match r.activation() {
                None if r.unknown_long1 != 12 => {
                    return Err(format!(
                        "reaction activation word {} has no known filter token",
                        r.unknown_long1
                    ))
                }
                // no activation token: the SRM reaction word 12 (TSQ Altis), written as the bare
                // precursor mass ("SRM ms2 546.593 [...]")
                None => continue,
                // RawFileReader has no name for it (MSV000099804)
                Some(crate::Activation::IRMPD) => "modeC",
                Some(activation) => activation.as_str(),
            };
            // 15-significant-digit rounding is verified on SRM scans only (PXD020246)
            let energy = if scan_type == ScanType::Srm {
                fixed_energy(r.energy)
            } else {
                fixed(r.energy, 2)
            };
            let _ = write!(out, "@{token}{energy}");
        }
    }
    for (i, range) in event.fraction_collectors.iter().enumerate() {
        let _ = write!(
            out,
            "{}{}-{}",
            if i == 0 { " [" } else { ", " },
            fixed(range.low_mz, precision),
            fixed(range.high_mz, precision)
        );
    }
    if !event.fraction_collectors.is_empty() {
        out.push(']');
    }
    // no analyzer token (TSQ SRM): the filter starts with the polarity
    if out.starts_with(' ') {
        out.remove(0);
    }
    Ok(())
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
fn lock_verified(scan_type: ScanType, is_msx: bool, ms_order: u32) -> bool {
    scan_type == ScanType::Full && !is_msx && ms_order <= 1
}

/// `value` with `decimals` fractional digits, rounding the exact binary value half away from
/// zero as RawFileReader (.NET) does: 895.28125 gives "895.2813" at 4 decimals (observed in
/// oracle output), where Rust's formatter gives "895.2812".
pub fn fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return format!("{value:.decimals$}");
    }
    // Rust prints the exact decimal expansion: 52 digits hold the fraction of any f64 from 1 on, 1100
    // that of any f64.
    let digits = if value.abs() >= 1.0 { 52 } else { 1100 };
    round_decimal(&format!("{:.digits$}", value.abs()), value < 0.0, decimals)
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
    let (int_part, frac) = exact.split_once('.').unwrap_or((exact, ""));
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
    out.extend(digits[..n_int].iter().map(|&d| char::from(d)));
    if decimals > 0 {
        out.push('.');
        out.extend(digits[n_int..].iter().map(|&d| char::from(d)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_event::{FractionCollector, Reaction, ScanEvent, ScanEventPreamble};
    use crate::types::Activation;
    use std::sync::Arc;

    fn make_preamble(
        polarity: u8,
        scan_mode: u8,
        ms_power: u8,
        scan_type: u8,
    ) -> ScanEventPreamble {
        let mut bytes = vec![0u8; 136];
        bytes[4] = polarity;
        bytes[5] = scan_mode;
        bytes[6] = ms_power;
        bytes[7] = scan_type;
        // off: source CID, turbo scan rate, lock mass, enhanced
        for i in [8, 9, 42, 45] {
            bytes[i] = 1;
        }
        bytes[11] = 5; // NSI
        bytes[40] = 4; // FTMS
        ScanEventPreamble {
            bytes: bytes.into(),
        }
    }

    #[test]
    fn astral_analyzer_code_is_named() {
        // Byte 40 = 7 on the Orbitrap Astral's MS2 events; msconvert writes
        // `ASTMS` there.
        assert_eq!(Analyzer::from_byte(7), Some(Analyzer::ASTMS));
        assert_eq!(Analyzer::from_byte(6), None);
    }

    /// v66 MS2 preamble of an electron-transfer event: dependent, a named
    /// code at byte 24, and the supplemental activation flag at byte 120.
    fn etd_preamble(analyzer: u8) -> ScanEventPreamble {
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[40] = analyzer;
        Arc::make_mut(&mut pre.bytes)[24] = 4; // named code, identical on MS1 and MS2 events
        Arc::make_mut(&mut pre.bytes)[120] = 1; // supplemental activation
        pre
    }

    fn reaction(precursor_mz: f64, tag: u32) -> Reaction {
        Reaction {
            precursor_mz,
            unknown_double: 0.0,
            energy: 0.0,
            unknown_long1: tag,
            unknown_long2: 0,
        }
    }

    fn event(preamble: ScanEventPreamble, reactions: Vec<Reaction>) -> ScanEvent {
        ScanEvent {
            preamble,
            reactions,
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        }
    }

    #[test]
    fn single_reaction_supplemental_activation_is_etcid() {
        let ev = event(etd_preamble(0), vec![reaction(467.1021, 0)]);
        assert_eq!(ev.qualified_activation(66), Some(Activation::ETciD));
    }

    #[test]
    fn supplemental_activation_flag_separates_etd_from_etcid() {
        // one ETD reaction: flag 0 in PXD070496 (66), 1 in PXD000474 (64) and PXD000192 (63)
        for (version, length) in [(63, 128), (64, 128), (66, 136)] {
            for (flag, expected) in [(0, Activation::ETD), (1, Activation::ETciD)] {
                let mut pre = etd_preamble(4);
                let mut bytes = pre.bytes.to_vec();
                bytes.resize(length, 0);
                pre.bytes = bytes.into();
                Arc::make_mut(&mut pre.bytes)[120] = flag;
                let ev = event(pre, vec![reaction(467.1021, 9)]);
                assert_eq!(ev.qualified_activation(version), Some(expected));
            }
        }
        // other tags of versions 63 and 64, and versions without the byte, stay unresolved
        let ev = event(etd_preamble(4), vec![reaction(467.1021, 1)]);
        assert_eq!(ev.qualified_activation(64), None);
        let ev = event(etd_preamble(4), vec![reaction(467.1021, 9)]);
        assert_eq!(ev.qualified_activation(62), None);
        // MSV000081157, LTQ FT: ECD has tag 5
        let ev = event(etd_preamble(4), vec![reaction(865.0, 5)]);
        assert_eq!(ev.qualified_activation(62), Some(Activation::ECD));
        assert_eq!(ev.qualified_activation(66), Some(Activation::ETciD));
    }

    #[test]
    fn hcd_with_a_second_tag_word_of_one_is_hcd() {
        // MTBLS4938 scan 2: msconvert's filter is `FTMS - p ESI Full ms2 1200.0000@hcd25.00 [...]`
        let tagged = |ms_power: u8, tag: u32, count: usize| {
            let mut pre = etd_preamble(4);
            Arc::make_mut(&mut pre.bytes)[6] = ms_power;
            Arc::make_mut(&mut pre.bytes)[120] = 2;
            let reactions = (0..count).map(|_| Reaction {
                unknown_long2: 1,
                ..reaction(1200.0, tag)
            });
            event(pre, reactions.collect()).qualified_activation(66)
        };
        assert_eq!(tagged(2, 11, 1), Some(Activation::HCD));
        // not seen with another tag or more reactions; full MS1 scans have the word too
        assert_eq!(tagged(2, 9, 1), None);
        assert_eq!(tagged(2, 11, 2), None);
        assert_eq!(tagged(1, 11, 1), None);
    }

    #[test]
    fn precursorless_second_reaction_is_ethcd() {
        let ev = event(
            etd_preamble(4),
            vec![reaction(507.8661, 0), reaction(0.0, 0)],
        );
        assert!(ev.has_supplemental_reaction());
        assert_eq!(ev.qualified_activation(66), Some(Activation::EThcD));
    }

    #[test]
    fn ethcd_with_a_shared_precursor_is_ethcd() {
        // Peng2021 Herceptin lysC scan 1719 / chymo scan 1335: instrument
        // filter `FTMS + c NSI d sa Full ms2 449.3022@etd150.00
        // 449.3022@hcd27.00`. ETD (tag 9) then the supplemental HCD (tag 11)
        // at the same precursor m/z.
        let rx = |tag: u32, energy: f64| Reaction {
            precursor_mz: 449.302185,
            unknown_double: 3.0,
            energy,
            unknown_long1: tag,
            unknown_long2: 0,
        };
        let ev = event(etd_preamble(4), vec![rx(9, 150.0), rx(11, 27.0)]);
        assert!(ev.has_supplemental_reaction());
        assert_eq!(ev.qualified_activation(66), Some(Activation::EThcD));

        // Every other shape keeps its previous answer.
        // No supplemental activation flag: unresolved.
        let mut pre = etd_preamble(4);
        Arc::make_mut(&mut pre.bytes)[120] = 0;
        assert_eq!(
            event(pre, vec![rx(9, 150.0), rx(11, 27.0)]).qualified_activation(66),
            None
        );
        // HCD first and a differing m/z stay ETD.
        let mut other = rx(11, 27.0);
        other.precursor_mz = 449.3023;
        for reactions in [
            vec![rx(11, 27.0), rx(9, 150.0)],
            vec![rx(9, 150.0), other],
            vec![rx(9, 150.0), rx(11, 27.0), rx(11, 27.0)],
        ] {
            let ev = event(etd_preamble(4), reactions);
            assert!(!ev.has_supplemental_reaction());
            assert_eq!(ev.qualified_activation(66), Some(Activation::ETD));
        }
        // PXD070496 (ProteomeTools, Fusion Lumos) scan 416: the supplemental HCD tag carries
        // flag 0x1000 (4107; instrument filter `766.3613@etd123.04@hcd28.00`): EThcD. A
        // CID tag second, 1 or 4097 with the flag (scan 417), is ETciD.
        let ev = event(etd_preamble(4), vec![rx(9, 123.04), rx(0x100B, 28.0)]);
        assert!(ev.has_supplemental_reaction());
        assert_eq!(ev.qualified_activation(66), Some(Activation::EThcD));
        for tag in [1, 0x1001] {
            let ev = event(etd_preamble(4), vec![rx(9, 123.04), rx(tag, 35.0)]);
            assert!(!ev.has_supplemental_reaction());
            assert_eq!(ev.qualified_activation(66), Some(Activation::ETciD));
        }
        // A non-zero second tag word is not the qualified shape either.
        let mut flagged = rx(11, 27.0);
        flagged.unknown_long2 = 1;
        let ev = event(etd_preamble(4), vec![rx(9, 150.0), flagged]);
        assert_eq!(ev.qualified_activation(66), Some(Activation::ETD));
    }

    #[test]
    fn etd_flag_needs_a_v66_msn_event_and_a_named_code() {
        // One reaction, so EThcD cannot apply; only the ETD decision varies.
        let reactions = || vec![reaction(467.1021, 0)];
        // Version 63 and 64 preambles are not read for the flag.
        let mut pre = etd_preamble(0);
        let mut bytes = pre.bytes.to_vec();
        bytes.truncate(128);
        pre.bytes = bytes.into();
        assert_eq!(event(pre, reactions()).qualified_activation(66), None);
        // MS1 event.
        let mut pre = etd_preamble(0);
        Arc::make_mut(&mut pre.bytes)[6] = 1;
        assert_eq!(event(pre, reactions()).qualified_activation(66), None);
        // Byte 24 zero or out of range, as on misread scan events.
        for code in [0u8, 11, 200] {
            let mut pre = etd_preamble(0);
            Arc::make_mut(&mut pre.bytes)[24] = code;
            assert_eq!(event(pre, reactions()).qualified_activation(66), None);
        }
        // Byte 120 = 2 (Q Exactive, Exploris, Astral) is not electron transfer.
        let mut pre = etd_preamble(0);
        Arc::make_mut(&mut pre.bytes)[120] = 2;
        assert_eq!(event(pre, reactions()).qualified_activation(66), None);
        // A pre-v66 file is not read for the flag either.
        assert_eq!(
            event(etd_preamble(0), reactions()).qualified_activation(64),
            None
        );
    }

    #[test]
    fn only_the_two_corpus_attested_codes_are_named_methods() {
        // Byte 24 names HCD (1) and CID (4). Every other non-zero code is
        // the raw byte, carries no method name, and the
        // electron-transfer flag is not read for one either.
        assert_eq!(Activation::from_byte(0), None);
        assert_eq!(Activation::from_byte(1), Some(Activation::HCD));
        assert_eq!(Activation::from_byte(4), Some(Activation::CID));
        for code in [2u8, 3, 5, 6, 7, 8, 9, 10, 12, 200, 255] {
            let decoded = Activation::from_byte(code);
            assert_eq!(decoded, Some(Activation::Unknown(code)));
            assert_eq!(decoded.unwrap().as_str(), "unknown");
            assert!(!decoded.unwrap().is_named_code());
            let mut pre = etd_preamble(4);
            Arc::make_mut(&mut pre.bytes)[24] = code;
            let ev = event(pre, vec![reaction(467.1021, 0)]);
            assert_eq!(ev.qualified_activation(66), None);
        }
        assert!(Activation::HCD.is_named_code());
        assert!(Activation::CID.is_named_code());
        assert!(!Activation::ETD.is_named_code());
        assert!(!Activation::EThcD.is_named_code());
        // This fork reports no activation from the preamble at all.
        assert_eq!(etd_preamble(4).activation(), None);
    }

    #[test]
    fn the_reaction_tag_outranks_the_electron_transfer_flag() {
        // Tag 11 stays HCD and tag 9 stays ETD whatever byte 120 holds, even
        // in the two-reaction shape that would otherwise read as EThcD.
        for (tag, expected) in [(11u32, Activation::HCD), (9, Activation::ETD)] {
            for flag in [0u8, 1, 2] {
                let mut pre = etd_preamble(4);
                Arc::make_mut(&mut pre.bytes)[120] = flag;
                let ev = event(pre, vec![reaction(507.8661, tag), reaction(0.0, tag)]);
                assert_eq!(ev.qualified_activation(66), Some(expected));
            }
        }
    }

    /// `reactions`: (precursor m/z, reaction word, energy).
    fn scan(
        preamble: ScanEventPreamble,
        set: &[(usize, u8)],
        reactions: &[(f64, u32, f64)],
        ranges: &[(f64, f64)],
    ) -> ScanEvent {
        let mut bytes = preamble.bytes.to_vec();
        for &(at, value) in set {
            bytes[at] = value;
        }
        let bytes = bytes.into();
        let reactions = reactions.iter().map(|&(mz, word, energy)| Reaction {
            energy,
            ..reaction(mz, word)
        });
        let mut event = event(ScanEventPreamble { bytes }, reactions.collect());
        event.fraction_collectors = ranges
            .iter()
            .map(|&(low_mz, high_mz)| FractionCollector { low_mz, high_mz })
            .collect();
        event
    }

    /// One scan of every shape the renderer branches on, all into one buffer. The strings are
    /// msconvert's for the files named, with other numbers in places.
    #[test]
    fn every_token_is_written_in_its_place() {
        let full = |level| make_preamble(1, 0, level, 0);
        let (itms, dependent) = ((40, 0), (10, 1));
        let ms1 = [(350.0, 1500.0)];
        let ms2 = [(110.0, 1026.0)];
        let mut sid = scan(make_preamble(0, 1, 1, 2), &[(8, 0)], &[], &[(100.0, 200.0)]);
        sid.source_fragmentations = vec![20.0];
        let cases = [
            (scan(make_preamble(1, 1, 1, 0), &[], &[], &ms1), 4, None,
                "FTMS + p NSI Full ms [350.0000-1500.0000]"),
            (sid, 4, None, "FTMS - p NSI sid=20.00 SIM ms [100.0000-200.0000]"),
            // Orbitrap Astral (PXD066701)
            (scan(full(2), &[(40, 7)], &[(402.0, 11, 25.0)], &ms2), 4, None,
                "ASTMS + c NSI Full ms2 402.0000@hcd25.00 [110.0000-1026.0000]"),
            (scan(full(2), &[itms, dependent], &[(440.254, 1, 35.0)], &ms2), 2, None,
                "ITMS + c NSI d Full ms2 440.25@cid35.00 [110.00-1026.00]"),
            // the turbo, rapid and wideband flags; FAIMS (MSV000098360, PXD081612, PXD022452)
            (scan(full(2), &[itms, dependent, (9, 0)], &[(440.254, 1, 35.0)], &ms2), 2, Some(-40.0),
                "ITMS + c NSI cv=-40.00 t d Full ms2 440.25@cid35.00 [110.00-1026.00]"),
            (scan(full(2), &[itms, dependent, (129, 1)], &[(440.254, 1, 35.0)], &ms2), 2, Some(-35.0),
                "ITMS + c NSI cv=-35.00 r d Full ms2 440.25@cid35.00 [110.00-1026.00]"),
            (scan(full(2), &[itms, dependent, (32, 1)], &[(440.254, 1, 35.0)], &ms2), 2, None,
                "ITMS + c NSI d w Full ms2 440.25@cid35.00 [110.00-1026.00]"),
            (scan(full(3), &[itms, dependent], &[(810.5, 1, 35.0), (265.27, 11, 65.0)], &ms2), 4, None,
                "ITMS + c NSI d Full ms3 810.5000@cid35.00 265.2700@hcd65.00 [110.0000-1026.0000]"),
            // ETD, with the supplemental activation flag (PXD000312), and a second reaction, chained
            // (PXD070496) or not (Peng2021 Herceptin)
            (scan(full(2), &[itms, dependent], &[(467.1021, 9, 130.0)], &ms2), 4, None,
                "ITMS + c NSI d Full ms2 467.1021@etd130.00 [110.0000-1026.0000]"),
            (scan(full(2), &[itms, dependent, (120, 1)], &[(467.1021, 9, 130.0)], &ms2), 4, None,
                "ITMS + c NSI d sa Full ms2 467.1021@etd130.00 [110.0000-1026.0000]"),
            (scan(full(2), &[dependent, (120, 1)], &[(766.3613, 9, 123.04), (766.3613, 0x100B, 28.0)], &ms2), 4, None,
                "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@hcd28.00 [110.0000-1026.0000]"),
            (scan(full(2), &[dependent, (120, 1)], &[(766.3613, 9, 123.04), (766.3613, 0x1001, 35.0)], &ms2), 4, None,
                "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@cid35.00 [110.0000-1026.0000]"),
            (scan(full(2), &[dependent, (120, 1)], &[(449.3022, 9, 150.0), (449.3022, 11, 27.0)], &ms2), 4, None,
                "FTMS + c NSI d sa Full ms2 449.3022@etd150.00 449.3022@hcd27.00 [110.0000-1026.0000]"),
            // ECD, PTR, UVPD and IRMPD (MSV000081157, MSV000092002, MSV000102883, MSV000099804)
            (scan(full(2), &[], &[(865.0, 5, 1.8)], &ms2), 2, None,
                "FTMS + c NSI Full ms2 865.00@ecd1.80 [110.00-1026.00]"),
            (scan(full(2), &[], &[(5500.0, 17, 10.0)], &ms2), 2, None,
                "FTMS + c NSI Full ms2 5500.00@ptr10.00 [110.00-1026.00]"),
            (scan(full(2), &[], &[(1689.0, 23, 2.0)], &ms2), 2, None,
                "FTMS + c NSI Full ms2 1689.00@uvpd2.00 [110.00-1026.00]"),
            (scan(full(2), &[], &[(5900.5, 29, 19.0)], &ms2), 2, None,
                "FTMS + c NSI Full ms2 5900.50@modeC19.00 [110.00-1026.00]"),
            // multiplexed (FT-HCD-MSX, PXD015669), lock mass (MSV000096510), enhanced (PXD000312)
            (scan(full(2), &[], &[(522.99, 11, 27.0), (698.07, 11, 27.0)], &ms2), 2, None,
                "FTMS + c NSI Full msx ms2 522.99@hcd27.00 698.07@hcd27.00 [110.00-1026.00]"),
            (scan(full(1), &[(124, 1)], &[], &ms1), 2, None,
                "FTMS + c NSI Full msx ms [350.00-1500.00]"),
            (scan(full(1), &[(42, 0)], &[], &ms1), 2, None,
                "FTMS + c NSI Full lock ms [350.00-1500.00]"),
            (scan(full(1), &[itms, (45, 0)], &[], &ms1), 2, None,
                "ITMS + c NSI E Full ms [350.00-1500.00]"),
            // SRM of a TSQ (PXD072595): no analyzer and no activation, several ranges
            (scan(full(2), &[(40, 6), (7, 3), (11, 3)], &[(546.593, 12, 20.0)], &[(100.0, 100.5), (200.0, 200.5)]), 3, None,
                "+ c ESI SRM ms2 546.593 [100.000-100.500, 200.000-200.500]"),
            (scan(full(1), &[], &[], &[]), 2, None, "FTMS + c NSI Full ms"),
        ];
        let mut out = String::new();
        for (event, precision, faims_cv, expected) in &cases {
            let mut doubts = Vec::new();
            let mut doubt = |key, _: &str| doubts.push(key);
            render(event, false, *precision, *faims_cv, &mut doubt, &mut out).unwrap();
            assert_eq!(&out, expected);
            assert!(doubts.is_empty(), "{expected}: {doubts:?}");
        }
        // an LCQ names no analyzer (PXD000187)
        let lcq = scan(full(1), &[(40, 6)], &[], &ms1);
        render(&lcq, true, 2, None, &mut |_, _| (), &mut out).unwrap();
        assert_eq!(out, "+ c NSI Full ms [350.00-1500.00]");
    }

    #[test]
    fn a_part_without_a_known_spelling_is_an_error() {
        let ms2 = |set: &[(usize, u8)], word: u32| {
            scan(make_preamble(1, 0, 2, 0), set, &[(500.0, word, 30.0)], &[])
        };
        for (event, part) in [
            (ms2(&[], 999), "word 999"),
            // the SRM word is known on its own, its analyzer code on SRM scans and an LCQ only
            (ms2(&[(40, 6)], 11), "mass analyzer code 6"),
            (ms2(&[(6, 0)], 11), "MS order code 0"),
            (ms2(&[(6, 200)], 11), "MS order code 200"),
            (ms2(&[(7, 5)], 11), "scan type code 5"),
            // source CID on, without its voltage
            (ms2(&[(8, 0)], 11), "source fragmentation"),
        ] {
            let mut out = String::new();
            let error = render(&event, false, 2, None, &mut |_, _| (), &mut out).unwrap_err();
            assert!(error.contains(part), "{part}: {error}");
        }
    }

    #[test]
    fn a_doubt_is_reported_and_the_string_still_written() {
        let event = scan(
            make_preamble(1, 0, 2, 0),
            &[(40, 0), (9, 0), (32, 1)],
            &[(500.0, 1, 35.0)],
            &[],
        );
        let (mut out, mut doubts) = (String::new(), Vec::new());
        let mut doubt = |key, _: &str| doubts.push(key);
        render(&event, false, 2, None, &mut doubt, &mut out).unwrap();
        assert_eq!(out, "ITMS + c NSI t w Full ms2 500.00@cid35.00");
        assert_eq!(doubts, ["wideband order"]);
    }

    #[test]
    fn energy_rounds_from_15_significant_digits() {
        assert_eq!(fixed_energy(19.915), "19.92");
        assert_eq!(fixed_energy(35.0), "35.00");
        assert_eq!(fixed_energy(14.557), "14.56");
        assert_eq!(fixed_energy(0.5), "0.50");
        assert_eq!(fixed(19.915, 2), "19.91");
    }

    /// Token combinations no oracle file shows are reported instead of guessing an order.
    #[test]
    fn unverified_sid_and_lock_combinations_are_named() {
        assert_eq!(unverified_with_sid(false, false, false), None);
        assert_eq!(unverified_with_sid(true, false, false), Some("r"));
        assert_eq!(unverified_with_sid(false, true, false), Some("w"));
        assert_eq!(unverified_with_sid(false, false, true), Some("sa"));
        assert!(lock_verified(ScanType::Full, false, 1));
        assert!(!lock_verified(ScanType::Sim, false, 1));
        assert!(!lock_verified(ScanType::Zoom, false, 1));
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
