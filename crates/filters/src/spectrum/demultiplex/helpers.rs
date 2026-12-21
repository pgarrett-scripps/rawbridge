// Ported from ProteoWizard pwiz/analysis/demux/DemuxHelpers.hpp/.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Helpers for demultiplexing: spectrum id tokens, MS level, start time, isolation window
//! boundaries and the search for nearby MS2 spectra. pwiz: `DemuxHelpers`.

use rawbridge_msdata::model::{
    Error, MS_isolation_window_lower_offset, MS_isolation_window_target_m_z,
    MS_isolation_window_upper_offset, MS_mass_spectrum, MS_ms_level, MS_scan_start_time,
    MS_spectrum_type, Precursor, Result, Spectrum, SpectrumList, cv_is_a,
};

/// pwiz `ScanIdTokenizer` + `boost::split(attrs, token, is_any_of("="))`: the space-separated
/// tokens of an id (empty tokens dropped), each split on every `=`.
pub(super) fn id_tokens(id: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
    id.split(' ')
        .filter(|t| !t.is_empty())
        .map(|t| (t, t.split('=').collect()))
}

/// pwiz `TryGetScanIDToken`.
#[cfg(test)]
pub(super) fn try_get_scan_id_token(id: &str, token_name: &str) -> Option<String> {
    id_tokens(id)
        .find(|(_, attrs)| attrs.len() == 2 && attrs[0] == token_name)
        .map(|(_, attrs)| attrs[1].to_string())
}

/// `std::stoi` (leading whitespace, optional sign, digits; throws without digits).
#[cfg(test)]
fn stoi(s: &str) -> Result<usize> {
    let t = s.trim_start();
    let digits: String = t
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '+' || c == '-')))
        .map(|(_, c)| c)
        .collect();
    digits
        .parse::<i64>()
        .map(|v| v as usize)
        .map_err(|_| Error::runtime("stoi"))
}

/// pwiz `TryGetScanIndex` (`scan=` token).
#[cfg(test)]
pub(super) fn try_get_scan_index(id: &str) -> Result<Option<usize>> {
    try_get_scan_id_token(id, "scan")
        .map(|v| stoi(&v))
        .transpose()
}

/// pwiz `TryGetDemuxIndex` (`demux=` token).
#[cfg(test)]
pub(super) fn try_get_demux_index(id: &str) -> Result<Option<usize>> {
    try_get_scan_id_token(id, "demux")
        .map(|v| stoi(&v))
        .transpose()
}

/// pwiz `TryGetOriginalIndex` (`originalScan=` token).
#[cfg(test)]
pub(super) fn try_get_original_index(id: &str) -> Result<Option<usize>> {
    try_get_scan_id_token(id, "originalScan")
        .map(|v| stoi(&v))
        .transpose()
}

/// pwiz `TryGetMSLevel`: false without a spectrum type or (for mass spectra) an `ms level`.
/// Spectra that are not mass spectra report success and leave `ms_level` unchanged (pwiz
/// returns `1` without assigning it).
pub(super) fn try_get_ms_level(spectrum: &Spectrum, ms_level: &mut i32) -> Result<bool> {
    let param = spectrum.cv_param_child(MS_spectrum_type);
    if param.cvid == rawbridge_msdata::model::CVID_Unknown {
        return Ok(false);
    }
    if !cv_is_a(param.cvid, MS_mass_spectrum) {
        return Ok(true);
    }
    let param = spectrum.cv_param(MS_ms_level);
    if param.cvid == rawbridge_msdata::model::CVID_Unknown {
        return Ok(false);
    }
    *ms_level = param.value_as::<i32>()?;
    Ok(true)
}

/// pwiz `TryGetNumPrecursors`.
#[cfg(test)]
pub(super) fn try_get_num_precursors(spectrum: &Spectrum) -> Result<Option<usize>> {
    let mut ms_level = 0;
    if !try_get_ms_level(spectrum, &mut ms_level)? {
        return Ok(None);
    }
    let mut n = 0;
    if ms_level == 2 {
        n = spectrum.precursors.len();
        if n == 0 {
            return Ok(None);
        }
    }
    Ok(Some(n))
}

/// pwiz `TryGetStartTime`: the first scan's `scan start time` value (no unit conversion).
pub(super) fn try_get_start_time(spectrum: &Spectrum) -> Result<Option<f64>> {
    let Some(scan) = spectrum.scan_list.scans.first() else {
        return Ok(None);
    };
    let param = scan.cv_param(MS_scan_start_time);
    if param.cvid == rawbridge_msdata::model::CVID_Unknown {
        return Ok(None);
    }
    Ok(Some(param.value_as::<f64>()?))
}

/// `spec->cvParam(MS_ms_level).valueAs<int>()`.
pub(super) fn ms_level_of(spectrum: &Spectrum) -> Result<i32> {
    spectrum.cv_param(MS_ms_level).value_as::<i32>()
}

/// pwiz `FindNearbySpectra`: `num_spectra_to_find` MS2 spectra around `center_index` (every
/// `stride`-th MS2 spectrum), preferring earlier ones for the odd half, borrowing from the other
/// side at the file edges. Returns false (indices unsorted) if not enough were found.
pub(super) fn find_nearby_spectra(
    spectra_indices: &mut Vec<usize>,
    sl: &dyn SpectrumList,
    center_index: usize,
    num_spectra_to_find: usize,
    stride: usize,
) -> Result<bool> {
    if center_index >= sl.size() {
        return Err(Error::runtime(
            "Spectrum index not in range of the given spectrum list",
        ));
    }
    let spec = sl.spectrum(center_index, true)?;
    if ms_level_of(&spec)? != 2 {
        return Err(Error::runtime("Center index must be an MS2 spectrum"));
    }
    spectra_indices.clear();
    spectra_indices.push(center_index);
    // size_t(round((numSpectraToFind - 1) / 2.0)), size_t arithmetic
    let mut backwards_needed = (num_spectra_to_find.wrapping_sub(1) as f64 / 2.0).round() as usize;
    let mut after_needed = num_spectra_to_find
        .wrapping_sub(1)
        .wrapping_sub(backwards_needed);
    let mut index_loc = center_index;

    let mut step_count = 0;
    while backwards_needed > 0 && index_loc != 0 {
        index_loc -= 1;
        let spec = sl.spectrum(index_loc, true)?;
        if ms_level_of(&spec)? == 2 {
            step_count += 1;
            if step_count == stride {
                spectra_indices.push(index_loc);
                backwards_needed -= 1;
                step_count = 0;
            }
        }
    }

    after_needed = after_needed.wrapping_add(backwards_needed);
    index_loc = center_index + 1;
    step_count = 0;
    while index_loc < sl.size() && after_needed > 0 {
        let spec = sl.spectrum(index_loc, true)?;
        if ms_level_of(&spec)? == 2 {
            step_count += 1;
            if step_count == stride {
                spectra_indices.push(index_loc);
                after_needed -= 1;
                step_count = 0;
            }
        }
        index_loc += 1;
    }

    if after_needed > 0 {
        index_loc = *spectra_indices.iter().min().expect("center pushed");
    }
    while after_needed > 0 && index_loc != 0 {
        index_loc -= 1;
        let spec = sl.spectrum(index_loc, true)?;
        if ms_level_of(&spec)? == 2 {
            step_count += 1;
            if step_count == stride {
                spectra_indices.push(index_loc);
                after_needed -= 1;
                step_count = 0;
            }
        }
    }

    if spectra_indices.len() != num_spectra_to_find {
        return Ok(false);
    }
    spectra_indices.sort_unstable();
    Ok(true)
}

/// pwiz `precursor_upper_offset`.
pub(super) fn precursor_upper_offset(p: &Precursor) -> Result<f64> {
    let param = p
        .isolation_window
        .cv_param(MS_isolation_window_upper_offset);
    if param.value.is_empty() {
        return Err(Error::runtime(
            "precursor_upper_offset() No isolation window upper offset m/z specified",
        ));
    }
    let upper = param.value_as::<f64>()?;
    if upper <= 0.0 {
        return Err(Error::runtime(
            "precursor_upper_offset() Positive values expected for isolation window m/z offsets",
        ));
    }
    Ok(upper)
}

/// pwiz `precursor_lower_offset`.
pub(super) fn precursor_lower_offset(p: &Precursor) -> Result<f64> {
    let param = p
        .isolation_window
        .cv_param(MS_isolation_window_lower_offset);
    if param.value.is_empty() {
        return Err(Error::runtime(
            "precursor_lower_offset() No isolation window lower offset m/z specified",
        ));
    }
    let lower = param.value_as::<f64>()?;
    if lower <= 0.0 {
        return Err(Error::runtime(
            "precursor_lower_offset() Positive values expected for isolation window m/z offsets",
        ));
    }
    Ok(lower)
}

/// pwiz `precursor_target`.
pub(super) fn precursor_target(p: &Precursor) -> Result<f64> {
    let param = p.isolation_window.cv_param(MS_isolation_window_target_m_z);
    if param.value.is_empty() {
        return Err(Error::runtime(
            "precursor_target() No isolation window target m/z specified",
        ));
    }
    param.value_as::<f64>()
}

/// pwiz `precursor_mz_low`.
pub(super) fn precursor_mz_low(p: &Precursor) -> Result<f64> {
    Ok(precursor_target(p)? - precursor_lower_offset(p)?)
}

/// pwiz `precursor_mz_high`.
pub(super) fn precursor_mz_high(p: &Precursor) -> Result<f64> {
    Ok(precursor_target(p)? + precursor_upper_offset(p)?)
}

/// pwiz `precursor_iso_center`.
pub(super) fn precursor_iso_center(p: &Precursor) -> Result<f64> {
    let target = precursor_target(p)?;
    let mz_low = target - precursor_lower_offset(p)?;
    let mz_high = target + precursor_upper_offset(p)?;
    Ok((mz_low + mz_high) / 2.0)
}

/// pwiz `prec_to_string`: `boost::format("%.2f")` of the isolation window center, rounded the
/// way the MSVC CRT does (exact decimal value, ties away from zero).
pub(super) fn prec_to_string(p: &Precursor) -> Result<String> {
    Ok(format_fixed2_msvc(precursor_iso_center(p)?))
}

/// `printf("%.2f", x)` as the Windows UCRT prints it.
pub(super) fn format_fixed2_msvc(x: f64) -> String {
    if !x.is_finite() {
        return format!("{x:.2}");
    }
    // Rust prints the exact binary value with enough digits; a value has at most 1074 fractional
    // digits, so a tie at the third decimal is visible in the exact expansion.
    let exact = format!("{:.1100}", x.abs());
    let (int_part, frac) = exact.split_once('.').expect("fixed notation");
    let frac_bytes = frac.as_bytes();
    let tail = &frac_bytes[2..];
    let round_up = matches!(tail.first(), Some(b'5'..=b'9'));
    let mut digits: Vec<u8> = int_part
        .bytes()
        .chain(frac_bytes[..2].iter().copied())
        .collect();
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
    let n = digits.len();
    let s = format!(
        "{}.{}",
        std::str::from_utf8(&digits[..n - 2]).expect("ascii"),
        std::str::from_utf8(&digits[n - 2..]).expect("ascii")
    );
    if x.is_sign_negative() {
        format!("-{s}")
    } else {
        s
    }
}

/// pwiz `stringToFloatCompare`: `stof(i) < stof(j)`.
pub(super) fn string_to_float_less(a: &str, b: &str) -> bool {
    let fa = a.trim_start().parse::<f32>().unwrap_or(f32::NAN);
    let fb = b.trim_start().parse::<f32>().unwrap_or(f32::NAN);
    fa < fb
}
