/// Thermo scan filter strings.
///
/// The filter string of a file's scan, as msconvert writes it, is
/// [`crate::RawFileReader::scan_filter`]. The [`build_filter`] functions below are
/// older and know less: they reconstruct a subset of the syntax from one event.
///
/// A Thermo scan filter is a single-line textual summary of a scan's
/// acquisition parameters. It is consumed by virtually every proteomics
/// tool (Proteome Discoverer, MSFragger, MaxQuant, DIA-NN, Skyline,
/// pyteomics, ...) and is the natural key for correlating peptide
/// identifications back to source scans.
///
/// ## Grammar
///
/// Token order follows the "filter line" that the Finnigan Perl module
/// (Gene Selkov, <https://metacpan.org/dist/Finnigan>) renders from
/// `Finnigan::ScanEventPreamble`, `Finnigan::Reaction` and
/// `Finnigan::FractionCollector`.
///
/// ```text
/// <analyzer> <polarity> <scan_mode> <ionization> [<dependent>] <scan_type>
///   ms<n>  [<precursor>@<method><energy> ...]  [<range>]
/// ```
///
/// The standalone builder omits activation. RawFileReader supplies qualified
/// activation when available.
/// These reconstructed filters are not original vendor filter strings.
///
/// An [`Activation::EThcD`] scan renders a single
/// `<precursor>@etd@hcd<supplemental energy>` clause; every other method
/// renders `<precursor>@<method><energy>`.
///
/// ## Examples
///
/// - `FTMS + p NSI Full ms [350.0000-1500.0000]`
/// - `FTMS + c NSI d Full ms2 645.8311 [150.0000-2000.0000]`
/// - `ITMS + c NSI d Full ms2 520.2400 [135.0000-1060.0000]`
/// - `ITMS + c NSI d Full ms2 467.1021@etd130.00 [50.0000-1415.0000]` (ETD)
/// - `FTMS + c NSI d Full ms2 507.8661@etd@hcd25.00 [110.0000-1026.0000]` (EThcD)
/// - `ITMS + c NSI d Full ms3 810.50 265.27 [100.0000-1000.0000]` (MS3)
use std::fmt::Write as _;

use crate::scan_event::ScanEvent;
use crate::scan_index::ScanIndexEntry;
use crate::types::{Activation, Analyzer, MsPower, ScanType};

/// Resolve the activation filter-string token for a given activation code and
/// analyzer. On FTMS instruments, both `CID` (code 4) and `HCD` (code 1) render
/// as "hcd" because they are all beam-type collisions; on ITMS, code 4 renders
/// as "cid".
pub fn activation_str(analyzer: Option<Analyzer>, act: Activation) -> &'static str {
    match act {
        Activation::CID => match analyzer {
            Some(Analyzer::FTMS) => "hcd",
            _ => "cid",
        },
        other => other.as_str(),
    }
}

/// Build the canonical Thermo scan filter string for a single scan event.
///
/// - `event` - the scan event record (provides analyzer, polarity, activation, etc.)
/// - `index_entry` - provides the authoritative m/z scan window
/// - `precursor_mz` - final-stage precursor m/z from scan_params `Monoisotopic M/Z:`
/// - `activation_energy` - primary activation energy (eV or NCE %) from scan_params
/// - `supplemental_energy` - supplemental HCD energy for EThcD scans; `None` for all other types
///
/// For MS2+ scans the function first attempts to build the full precursor chain
/// from `event.reactions` (populated for both pre-v66 and v66 files). If reactions
/// are empty, it falls back to the single `precursor_mz` / `activation_energy` pair.
pub fn build_filter(
    event: &ScanEvent,
    index_entry: &ScanIndexEntry,
    precursor_mz: Option<f64>,
    activation_energy: Option<f64>,
    supplemental_energy: Option<f64>,
) -> String {
    build_filter_with_activation(
        event,
        index_entry,
        precursor_mz,
        activation_energy,
        supplemental_energy,
        None,
        None,
    )
}

/// Build the same filter string as [`build_filter`] into `out`, reusing its
/// allocation instead of returning a new `String`. `out` is cleared first.
///
/// For a loop over many scans this renders every filter into one buffer. The
/// bytes written are exactly those [`build_filter`] returns.
pub fn build_filter_into(
    event: &ScanEvent,
    index_entry: &ScanIndexEntry,
    precursor_mz: Option<f64>,
    activation_energy: Option<f64>,
    supplemental_energy: Option<f64>,
    out: &mut String,
) {
    build_filter_with_activation_into(
        event,
        index_entry,
        precursor_mz,
        activation_energy,
        supplemental_energy,
        None,
        None,
        out,
    )
}

/// Build a filter with a qualified activation and an explicitly sourced
/// source-CID energy. Zero does not establish that source CID is off, so it
/// is omitted rather than rendered as `!sid`.
pub(crate) fn build_filter_with_activation(
    event: &ScanEvent,
    index_entry: &ScanIndexEntry,
    precursor_mz: Option<f64>,
    activation_energy: Option<f64>,
    supplemental_energy: Option<f64>,
    activation: Option<Activation>,
    source_cid_energy_ev: Option<f64>,
) -> String {
    let mut out = String::with_capacity(96);
    build_filter_with_activation_into(
        event,
        index_entry,
        precursor_mz,
        activation_energy,
        supplemental_energy,
        activation,
        source_cid_energy_ev,
        &mut out,
    );
    out
}

/// Render [`build_filter_with_activation`] into `out`, which is cleared
/// first, so a caller rendering many scans keeps one buffer.
///
/// Every field is written straight into `out`: a `write!` into a `String`
/// cannot fail, so the `Result` is discarded rather than unwrapped.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_filter_with_activation_into(
    event: &ScanEvent,
    index_entry: &ScanIndexEntry,
    precursor_mz: Option<f64>,
    activation_energy: Option<f64>,
    supplemental_energy: Option<f64>,
    activation: Option<Activation>,
    source_cid_energy_ev: Option<f64>,
    out: &mut String,
) {
    out.clear();
    // An unrecognised activation code gets no `@<method>` clause: the raw
    // byte is not a method name (upstream OpenTFRaw eb79dff).
    let activation = activation.filter(|a| !matches!(a, Activation::Unknown(_)));
    let p = &event.preamble;
    let analyzer = p.analyzer();

    // Analyzer (FTMS, ITMS, TQMS, ...)
    if let Some(a) = analyzer {
        out.push_str(a.as_str());
    } else {
        out.push_str("MS");
    }
    out.push(' ');

    // Polarity
    if let Some(pol) = p.polarity() {
        out.push(pol.symbol());
    } else {
        out.push('+');
    }
    out.push(' ');

    // Scan mode (c/p)
    if let Some(m) = p.scan_mode() {
        out.push(m.symbol());
        out.push(' ');
    }

    // Ionization
    if let Some(ion) = p.ionization() {
        out.push_str(ion.as_str());
        out.push(' ');
    }

    // Source CID follows the ionization tokens in the public filter grammar.
    if let Some(energy) = source_cid_energy_ev.filter(|e| e.is_finite() && *e > 0.0) {
        let _ = write!(out, "sid={energy:.2} ");
    }

    // Dependent-scan flag
    if p.is_dependent() {
        out.push_str("d ");
    }

    // Supplemental activation with one stored reaction: nothing else in the filter shows it
    let single_step = event.reactions.len() == 1;
    if activation == Some(Activation::ETciD) && single_step {
        out.push_str("sa ");
    }

    // Scan type
    match p.scan_type() {
        Some(ScanType::Full) => out.push_str("Full"),
        Some(ScanType::Zoom) => out.push('Z'),
        Some(ScanType::Sim) => out.push_str("SIM"),
        Some(ScanType::Srm) => out.push_str("SRM"),
        Some(ScanType::Crm) => out.push_str("CRM"),
        Some(ScanType::Q1) => out.push_str("Q1MS"),
        Some(ScanType::Q3) => out.push_str("Q3MS"),
        _ => out.push_str("Full"),
    }
    out.push(' ');

    // ms<n> level
    let n = match p.ms_power() {
        Some(MsPower::Ms1) | Some(MsPower::Undefined) | None => 1,
        Some(MsPower::Ms2) => 2,
        Some(MsPower::Ms3) => 3,
        Some(MsPower::Ms4) => 4,
        Some(MsPower::Ms5) => 5,
        Some(MsPower::Ms6) => 6,
        Some(MsPower::Ms7) => 7,
        Some(MsPower::Ms8) => 8,
    };
    if n == 1 {
        out.push_str("ms");
    } else {
        let _ = write!(out, "ms{n}");
    }

    // Preserve reaction targets without inferring energy units or method chains.
    if n >= 2 {
        // Reactions when the event has them, otherwise the single fallback
        // precursor; iterated rather than collected, to keep the render
        // allocation-free.
        let no_reactions = event.reactions.is_empty();
        let masses = event
            .reactions
            .iter()
            .map(|reaction| reaction.precursor_mz)
            .chain(precursor_mz.filter(|_| no_reactions));
        for mz in masses {
            if !mz.is_finite() || mz <= 0.0 {
                continue;
            }
            out.push(' ');
            let _ = write!(out, "{mz:.4}");
            let usable = |value: &f64| value.is_finite() && *value > 0.0;
            match activation {
                // EThcD is written as two activation clauses. The
                // electron-transfer step carries no value of its own and the
                // supplemental HCD energy follows `@hcd`. Filter readers
                // (sage among them) look for `@etd` and `@hcd` separately,
                // so a single `@ethcd` token would match neither.
                Some(Activation::EThcD) => {
                    out.push_str("@etd@hcd");
                    if let Some(energy) = supplemental_energy
                        .filter(usable)
                        .or_else(|| activation_energy.filter(usable))
                    {
                        let _ = write!(out, "{energy:.2}");
                    }
                }
                Some(Activation::ETciD) if !single_step => {
                    out.push_str("@etd@cid");
                    if let Some(energy) = supplemental_energy.filter(usable) {
                        let _ = write!(out, "{energy:.2}");
                    }
                }
                Some(method) => {
                    out.push('@');
                    out.push_str(match method {
                        Activation::ETciD => "etd",
                        other => other.as_str(),
                    });
                    if let Some(energy) = activation_energy.filter(usable) {
                        let _ = write!(out, "{energy:.2}");
                    }
                }
                None => {}
            }
        }
    }

    // Scan range [low-high]
    if index_entry.low_mz.is_finite()
        && index_entry.high_mz.is_finite()
        && index_entry.low_mz > 0.0
        && index_entry.high_mz > index_entry.low_mz
    {
        out.push(' ');
        let _ = write!(
            out,
            "[{:.4}-{:.4}]",
            index_entry.low_mz, index_entry.high_mz
        );
    } else if let Some(fc) = event.fraction_collectors.first() {
        if fc.low_mz > 0.0 && fc.high_mz > fc.low_mz {
            out.push(' ');
            let _ = write!(out, "[{:.4}-{:.4}]", fc.low_mz, fc.high_mz);
        }
    }
}

/// Renders the filter string of a scan as msconvert writes it, which is as RawFileReader renders it.
///
/// Reimplemented from msconvert's output. The tokens, in the order it writes them:
/// `<analyzer> <polarity> <c|p> <ionization> [sid=<energy>] [cv=<voltage>] [t|r] [d] [w] [sa]
/// [E] <scan type> [lock] [msx] ms[<n>] [<precursor>@<activation><energy>[@<activation><energy>] ...]
/// [<low>-<high>[, ...]]`.
/// Masses are written with the file's filter mass precision (2 or 4 decimals), energies and
/// voltages with two. Tokens whose source fields are not known (for example
/// ultra "u") are never written.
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
    use crate::scan_index::ScanIndexEntry;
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
        bytes[11] = 5; // NSI
        bytes[40] = 4; // FTMS
        ScanEventPreamble {
            bytes: bytes.into(),
        }
    }

    fn make_index(low: f64, high: f64) -> ScanIndexEntry {
        ScanIndexEntry {
            index: 0,
            scan_event: 0,
            scan_segment: 0,
            packet_type: 0,
            data_size: 0,
            start_time: 0.0,
            total_current: 0.0,
            base_intensity: 0.0,
            base_mz: 0.0,
            low_mz: low,
            high_mz: high,
            offset: 0,
        }
    }

    #[test]
    fn source_cid_token_placement_and_unknown_values() {
        let ev = ScanEvent {
            preamble: make_preamble(0, 1, 1, 2),
            reactions: vec![],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(100.0, 200.0);
        assert_eq!(
            build_filter_with_activation(&ev, &idx, None, None, None, None, Some(20.0)),
            "FTMS - p NSI sid=20.00 SIM ms [100.0000-200.0000]"
        );
        for energy in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert_eq!(
                build_filter_with_activation(&ev, &idx, None, None, None, None, energy),
                build_filter(&ev, &idx, None, None, None)
            );
        }
    }

    #[test]
    fn ms1_full_profile() {
        let ev = ScanEvent {
            preamble: make_preamble(1, 1, 1, 0),
            reactions: vec![],
            fraction_collectors: vec![FractionCollector {
                low_mz: 350.0,
                high_mz: 1500.0,
            }],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(350.0, 1500.0);
        let s = build_filter(&ev, &idx, None, None, None);
        assert_eq!(s, "FTMS + p NSI Full ms [350.0000-1500.0000]");
    }

    #[test]
    fn ms2_centroid_hcd_scan_params() {
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[24] = 1; // HCD (code 1)
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![],
            fraction_collectors: vec![FractionCollector {
                low_mz: 150.0,
                high_mz: 2000.0,
            }],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(150.0, 2000.0);
        let s = build_filter(&ev, &idx, Some(645.8311), Some(28.0), None);
        assert_eq!(s, "FTMS + c NSI d Full ms2 645.8311 [150.0000-2000.0000]");
    }

    #[test]
    fn astral_analyzer_code_renders_astms() {
        // Byte 40 = 7 on the Orbitrap Astral's MS2 events; msconvert writes
        // `ASTMS` there. Before the variant existed the filter began `MS`.
        assert_eq!(Analyzer::from_byte(7), Some(Analyzer::ASTMS));
        assert_eq!(Analyzer::from_byte(6), None);
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[40] = 7;
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let s = build_filter(&ev, &make_index(150.0, 2000.0), Some(402.0), None, None);
        assert!(s.starts_with("ASTMS + c NSI Full ms2 "), "{s}");
    }

    #[test]
    fn ms2_reactions_chain() {
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[40] = 0; // ITMS
        Arc::make_mut(&mut pre.bytes)[24] = 4; // CID
        let rxn = Reaction {
            precursor_mz: 440.254,
            unknown_double: 1.0,
            energy: 35.0,
            unknown_long1: 0,
            unknown_long2: 0,
        };
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![rxn],
            fraction_collectors: vec![FractionCollector {
                low_mz: 116.0,
                high_mz: 892.0,
            }],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(116.0, 892.0);
        let s = build_filter(&ev, &idx, Some(440.254), Some(35.0), None);
        // ITMS + CID code 4 → "cid"
        assert_eq!(s, "ITMS + c NSI d Full ms2 440.2540 [116.0000-892.0000]");
    }

    #[test]
    fn ms3_chain() {
        let mut pre = make_preamble(1, 0, 3, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[40] = 0; // ITMS
        Arc::make_mut(&mut pre.bytes)[24] = 4; // CID
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![
                Reaction {
                    precursor_mz: 810.50,
                    unknown_double: 1.0,
                    energy: 35.0,
                    unknown_long1: 0,
                    unknown_long2: 0,
                },
                Reaction {
                    precursor_mz: 265.27,
                    unknown_double: 1.0,
                    energy: 35.0,
                    unknown_long1: 0,
                    unknown_long2: 0,
                },
            ],
            fraction_collectors: vec![FractionCollector {
                low_mz: 100.0,
                high_mz: 1000.0,
            }],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(100.0, 1000.0);
        let s = build_filter(&ev, &idx, Some(265.27), Some(35.0), None);
        assert_eq!(
            s,
            "ITMS + c NSI d Full ms3 810.5000 265.2700 [100.0000-1000.0000]"
        );
    }

    #[test]
    fn ethcd_filter() {
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[40] = 4; // FTMS
        Arc::make_mut(&mut pre.bytes)[24] = 12; // EThcD
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![],
            fraction_collectors: vec![FractionCollector {
                low_mz: 150.0,
                high_mz: 2000.0,
            }],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        let idx = make_index(150.0, 2000.0);
        let s = build_filter(&ev, &idx, Some(649.12), Some(35.0), Some(28.0));
        assert_eq!(s, "FTMS + c NSI d Full ms2 649.1200 [150.0000-2000.0000]");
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
    fn single_reaction_supplemental_activation_renders_sa() {
        let ev = event(etd_preamble(0), vec![reaction(467.1021, 0)]);
        assert_eq!(ev.qualified_activation(66), Some(Activation::ETciD));
        let idx = make_index(50.0, 1415.0);
        assert_eq!(
            build_filter_with_activation(
                &ev,
                &idx,
                Some(467.1021),
                Some(130.0),
                None,
                ev.qualified_activation(66),
                None,
            ),
            "ITMS + c NSI d sa Full ms2 467.1021@etd130.00 [50.0000-1415.0000]"
        );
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
    fn ethcd_event_renders_two_activation_clauses() {
        let ev = event(
            etd_preamble(4),
            vec![reaction(507.8661, 0), reaction(0.0, 0)],
        );
        assert!(ev.has_supplemental_reaction());
        assert_eq!(ev.qualified_activation(66), Some(Activation::EThcD));
        let idx = make_index(110.0, 1026.0);
        let expected = "FTMS + c NSI d Full ms2 507.8661@etd@hcd25.00 [110.0000-1026.0000]";
        assert_eq!(
            build_filter_with_activation(
                &ev,
                &idx,
                Some(507.8661),
                None,
                Some(25.0),
                ev.qualified_activation(66),
                None,
            ),
            expected
        );
        // Without a supplemental label the primary energy fills the clause:
        // on these events it is the supplemental HCD value.
        assert_eq!(
            build_filter_with_activation(
                &ev,
                &idx,
                Some(507.8661),
                Some(25.0),
                None,
                ev.qualified_activation(66),
                None,
            ),
            expected
        );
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
            let filter = build_filter_with_activation(
                &ev,
                &make_index(110.0, 1026.0),
                None,
                Some(123.04),
                Some(35.0),
                ev.qualified_activation(66),
                None,
            );
            assert!(filter.contains("449.3022@etd@cid35.00"), "{filter}");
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
        // the raw byte, carries no method name, and renders no clause; the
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

        // The renderer omits the clause rather than writing the raw byte.
        let idx = make_index(150.0, 2000.0);
        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[40] = 4; // FTMS
        Arc::make_mut(&mut pre.bytes)[24] = 12;
        let ev = ScanEvent {
            preamble: pre,
            reactions: vec![],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };
        // This fork reports no activation from the preamble at all, and an
        // `Unknown` reaching the renderer from anywhere else is still no
        // method name.
        assert_eq!(ev.preamble.activation(), None);
        assert_eq!(
            Activation::from_byte(ev.preamble.activation_byte()),
            Some(Activation::Unknown(12))
        );
        for activation in [None, Some(Activation::Unknown(12))] {
            assert_eq!(
                build_filter_with_activation(
                    &ev,
                    &idx,
                    Some(649.12),
                    Some(35.0),
                    Some(28.0),
                    activation,
                    None,
                ),
                "FTMS + c NSI d Full ms2 649.1200 [150.0000-2000.0000]"
            );
        }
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

    #[test]
    fn cid_and_hcd_filters_are_byte_identical_whatever_byte_120_holds() {
        let idx = make_index(110.0, 1026.0);
        let render = |flag: u8, tag: u32, analyzer: u8| {
            let mut pre = etd_preamble(analyzer);
            Arc::make_mut(&mut pre.bytes)[120] = flag;
            let ev = event(pre, vec![reaction(507.8661, tag)]);
            build_filter_with_activation(
                &ev,
                &idx,
                Some(507.8661),
                Some(30.0),
                None,
                ev.qualified_activation(66),
                None,
            )
        };
        // Tag 11 on an Orbitrap: an unchanged `@hcd` clause.
        assert_eq!(
            render(0, 11, 4),
            "FTMS + c NSI d Full ms2 507.8661@hcd30.00 [110.0000-1026.0000]"
        );
        // An ion-trap CID scan the reaction tag leaves unresolved: no clause,
        // and byte 120 = 0 or 2 does not add one.
        for flag in [0u8, 2] {
            assert_eq!(
                render(flag, 7, 0),
                "ITMS + c NSI d Full ms2 507.8661 [110.0000-1026.0000]"
            );
            assert_eq!(render(flag, 11, 4), render(0, 11, 4));
        }
    }

    /// `(event, index entry, precursor, energy, supplemental, activation, sid)`
    /// for one scan of every shape the renderer branches on: an MS1 with only
    /// a collector range, a dependent FTMS MS2 with a qualified HCD clause, an
    /// ITMS MS3 chain, EThcD's two clauses, and a source-CID scan whose
    /// precursor comes from the fallback rather than a reaction.
    #[allow(clippy::type_complexity)]
    fn renderer_cases() -> Vec<(
        ScanEvent,
        ScanIndexEntry,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<Activation>,
        Option<f64>,
    )> {
        let reaction = |precursor_mz: f64| Reaction {
            precursor_mz,
            unknown_double: 1.0,
            energy: 35.0,
            unknown_long1: 0,
            unknown_long2: 0,
        };
        let collector = |low_mz: f64, high_mz: f64| FractionCollector { low_mz, high_mz };

        let ms1 = ScanEvent {
            preamble: make_preamble(1, 1, 1, 0),
            reactions: vec![],
            fraction_collectors: vec![collector(350.0, 1500.0)],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };

        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1; // dependent
        Arc::make_mut(&mut pre.bytes)[24] = 1; // HCD
        let ms2 = ScanEvent {
            preamble: pre,
            reactions: vec![reaction(645.8311)],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };

        let mut pre = make_preamble(1, 0, 3, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1;
        Arc::make_mut(&mut pre.bytes)[24] = 4; // CID
        Arc::make_mut(&mut pre.bytes)[40] = 0; // ITMS
        let ms3 = ScanEvent {
            preamble: pre,
            reactions: vec![reaction(810.50), reaction(265.27)],
            fraction_collectors: vec![collector(100.0, 1000.0)],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };

        let mut pre = make_preamble(1, 0, 2, 0);
        Arc::make_mut(&mut pre.bytes)[10] = 1;
        Arc::make_mut(&mut pre.bytes)[24] = 4;
        Arc::make_mut(&mut pre.bytes)[120] = 1; // supplemental activation
        let ethcd = ScanEvent {
            preamble: pre,
            reactions: vec![reaction(507.8661), reaction(0.0)],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };

        let mut pre = make_preamble(0, 0, 2, 2); // negative, SIM
        Arc::make_mut(&mut pre.bytes)[11] = 4; // APCI
        let fallback = ScanEvent {
            preamble: pre,
            reactions: vec![],
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        };

        vec![
            (ms1, make_index(350.0, 1500.0), None, None, None, None, None),
            (
                ms2,
                make_index(150.0, 2000.0),
                Some(645.8311),
                Some(28.0),
                None,
                Some(Activation::HCD),
                None,
            ),
            (
                ms3,
                make_index(100.0, 1000.0),
                Some(265.27),
                Some(35.0),
                None,
                Some(Activation::CID),
                None,
            ),
            (
                ethcd,
                make_index(110.0, 1026.0),
                Some(507.8661),
                Some(30.0),
                Some(25.0),
                Some(Activation::EThcD),
                None,
            ),
            (
                fallback,
                make_index(f64::NAN, f64::NAN),
                Some(500.0),
                Some(12.0),
                None,
                None,
                Some(20.0),
            ),
        ]
    }

    #[test]
    fn rendering_into_a_buffer_matches_the_owned_string() {
        for (event, index_entry, precursor, energy, supplemental, activation, sid) in
            renderer_cases()
        {
            let mut out = String::new();
            build_filter_with_activation_into(
                &event,
                &index_entry,
                precursor,
                energy,
                supplemental,
                activation,
                sid,
                &mut out,
            );
            assert_eq!(
                out,
                build_filter_with_activation(
                    &event,
                    &index_entry,
                    precursor,
                    energy,
                    supplemental,
                    activation,
                    sid,
                )
            );

            let mut public = String::new();
            build_filter_into(
                &event,
                &index_entry,
                precursor,
                energy,
                supplemental,
                &mut public,
            );
            assert_eq!(
                public,
                build_filter(&event, &index_entry, precursor, energy, supplemental)
            );
        }
    }

    #[test]
    fn one_buffer_renders_every_scan_without_reallocating() {
        let cases = renderer_cases();
        // Longest first, so every later render fits the capacity it leaves.
        let mut expected: Vec<String> = cases
            .iter()
            .map(
                |(event, index_entry, precursor, energy, supplemental, activation, sid)| {
                    build_filter_with_activation(
                        event,
                        index_entry,
                        *precursor,
                        *energy,
                        *supplemental,
                        *activation,
                        *sid,
                    )
                },
            )
            .collect();
        let longest = expected
            .iter()
            .enumerate()
            .max_by_key(|(_, filter)| filter.len())
            .map(|(i, _)| i)
            .unwrap();
        let mut out = String::with_capacity(expected[longest].len());
        let capacity = out.capacity();
        for (i, (event, index_entry, precursor, energy, supplemental, activation, sid)) in
            cases.iter().enumerate()
        {
            build_filter_with_activation_into(
                event,
                index_entry,
                *precursor,
                *energy,
                *supplemental,
                *activation,
                *sid,
                &mut out,
            );
            // No leftover bytes from the previous, longer scan.
            assert_eq!(out, std::mem::take(&mut expected[i]));
            assert_eq!(out.capacity(), capacity);
        }
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;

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
