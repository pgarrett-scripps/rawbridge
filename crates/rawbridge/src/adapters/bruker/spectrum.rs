// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/SpectrumList_Bruker.cpp
// (SpectrumList_Bruker::spectrum, TDF/TSF paths) at ed8dc8a (Apache-2.0). See NOTICE.

//! Spectrum construction. The structure follows pwiz line by line; what pwiz asks the vendor
//! `MSSpectrum` for comes from [`VendorSpectrum`], built from the TDF/TSF tables.

use crate::adapters::bruker::spectrum_list::SpectrumListBruker;
use crate::adapters::bruker::tims::{
    Backend, CompassData, Isolation, PasefKind, one_over_k0_to_ccs,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::*;

/// What pwiz reads from the vendor `MSSpectrum` for one spectrum.
struct VendorSpectrum {
    ms_level: i32,
    retention_time: f64,
    scan_range: (f64, f64),
    polarity: Option<bool>,
    tic: f64,
    bpi: f64,
    one_over_k0: f64,
    window_group: u32,
    /// In-source or broad-band CID.
    in_source: bool,
    isolation: Option<Isolation>,
    maldi: bool,
}

pub(crate) fn build(
    list: &SpectrumListBruker,
    index: usize,
    detail_level: DetailLevel,
    ms_levels_to_centroid: &dyn Fn(i32) -> bool,
) -> Result<Spectrum> {
    if index >= list.size() {
        return Err(Error::Malformed(format!(
            "[SpectrumList_Bruker::spectrum()] Bad index: {index}"
        )));
    }
    let data = &*list.data;
    let config = list.config();
    let combine = data.combine && matches!(data.backend, Backend::Tdf(_));

    let mut result = Spectrum {
        identity: list
            .make_spectrum_identity(index)
            .map_err(|e| Error::Malformed(e.to_string()))?,
        ..Default::default()
    };

    let mut scan = Scan {
        instrument_configuration_ptr: list.default_ic(),
        ..Default::default()
    };

    let v = vendor_spectrum(list, index)?;
    let ms_level = v.ms_level;
    result.set(MS_ms_level, ms_level, CVID_Unknown);
    if ms_level == 1 {
        result.set_cv(MS_MS1_spectrum);
    } else {
        result.set_cv(MS_MSn_spectrum);
    }

    if v.retention_time > 0.0 {
        scan.set(MS_scan_start_time, v.retention_time, UO_second);
    }
    if v.scan_range.0 > 0.0 && v.scan_range.1 > 0.0 {
        scan.scan_windows
            .push(ScanWindow::new(v.scan_range.0, v.scan_range.1, MS_m_z));
    }
    match v.polarity {
        Some(false) => result.set_cv(MS_negative_scan),
        Some(true) => result.set_cv(MS_positive_scan),
        None => {}
    }
    let _ = v.maldi;

    if v.tic > 0.0 {
        result.set(MS_base_peak_intensity, v.bpi, CVID_Unknown);
        result.set(MS_total_ion_current, v.tic, CVID_Unknown);
    }

    let window_group = if ms_level > 1 { v.window_group } else { 0 };
    if v.one_over_k0 > 0.0 {
        if !config.combine_ion_mobility_spectra {
            scan.set(MS_inverse_reduced_ion_mobility, v.one_over_k0, MS_Vs_cm_2);
        }
        if window_group > 0 {
            scan.user_params.push(UserParam::new(
                "windowGroup",
                window_group.to_string(),
                "",
                CVID_Unknown,
            ));
        }
    }

    if detail_level == DetailLevel::InstantMetadata {
        result.scan_list.scans.push(scan);
        return Ok(result);
    }

    let mut precursor = Precursor::default();
    // Whole diaPASEF frames: no selected ion, no collision energy, and the isolation window
    // is the group's whole m/z range (stored as the frame's one window by Tdf::open).
    let is_pass_entire_dia_pasef_frame =
        window_group > 0 && matches!(&data.backend, Backend::Tdf(t) if t.pass_entire);
    if ms_level > 1
        && let Some(iso) = &v.isolation
    {
        // getFragmentationData returns one fragment m/z, CID.
        if iso.selected_mz > 0.0 {
            let mut selected_ion = SelectedIon::new(iso.selected_mz);
            let charge = iso.charge;
            if charge > 0 {
                selected_ion.set(MS_charge_state, charge, CVID_Unknown);
            }
            if iso.intensity > 0.0 {
                selected_ion.set(
                    MS_peak_intensity,
                    iso.intensity,
                    MS_number_of_detector_counts,
                );
            }
            let can_ccs = matches!(data.backend, Backend::Tdf(_));
            if v.one_over_k0 > 0.0 && charge > 0 && can_ccs {
                selected_ion.set(
                    MS_collisional_cross_sectional_area,
                    one_over_k0_to_ccs(v.one_over_k0, iso.selected_mz, charge),
                    UO_square_angstrom,
                );
            }
            if config.selected_ion_mobility
                && let Some(k) = precursor_one_over_k0(data, index, iso)?
            {
                // all digits: `set` keeps the 12 that pwiz writes of a double
                let k = lexical::lexical_cast_string(&k);
                selected_ion.set(MS_inverse_reduced_ion_mobility, k, MS_Vs_cm_2);
            }
            precursor.activation.set_cv(if v.in_source {
                MS_in_source_collision_induced_dissociation
            } else {
                MS_CID
            });
            if !is_pass_entire_dia_pasef_frame {
                precursor.selected_ions.push(selected_ion);
            }
        }
        if iso.isolation_mz > 0.0 {
            let isolation_width = iso.isolation_width;
            precursor.isolation_window.set(
                MS_isolation_window_target_m_z,
                iso.isolation_mz,
                MS_m_z,
            );
            if isolation_width > 0.0 {
                precursor.isolation_window.set(
                    MS_isolation_window_lower_offset,
                    isolation_width / 2.0,
                    MS_m_z,
                );
                precursor.isolation_window.set(
                    MS_isolation_window_upper_offset,
                    isolation_width / 2.0,
                    MS_m_z,
                );
            }
            if iso.collision_energy.abs() > 0.0 && !is_pass_entire_dia_pasef_frame {
                precursor.activation.set(
                    MS_collision_energy,
                    iso.collision_energy.abs(),
                    CVID_Unknown,
                );
            }
        }
        if !precursor.selected_ions.is_empty() || !precursor.isolation_window.empty() {
            result.precursors.push(precursor);
        }
    }

    if detail_level == DetailLevel::FastMetadata {
        result.scan_list.scans.push(scan);
        return Ok(result);
    }

    let mut extra_scans = Vec::new();
    if combine {
        let Backend::Tdf(t) = &data.backend else {
            unreachable!()
        };
        let c = t.combined[index];
        // getIonMobilityRange: 1/K0 of the first and last scan of the range.
        let upper = t.one_over_k0(c.frame, f64::from(c.begin))?;
        let lower = t.one_over_k0(c.frame, f64::from(c.end.saturating_sub(1)))?;
        result.user_params.push(UserParam::new(
            "ion mobility lower limit",
            lexical::lexical_cast_string(&lower),
            "xsd:double",
            MS_Vs_cm_2,
        ));
        result.user_params.push(UserParam::new(
            "ion mobility upper limit",
            lexical::lexical_cast_string(&upper),
            "xsd:double",
            MS_Vs_cm_2,
        ));
        result.scan_list.set_cv(MS_sum_of_spectra);
        let n = c.end - c.begin;
        if n < 100 {
            let frame = t.frames[c.frame as usize].info.id;
            scan.spectrum_id = format!("frame={frame} scan={}", c.begin);
            for s in c.begin + 1..c.end {
                extra_scans.push(Scan {
                    instrument_configuration_ptr: list.default_ic(),
                    spectrum_id: format!("frame={frame} scan={s}"),
                    ..Default::default()
                });
            }
        }
    } else {
        result.scan_list.set_cv(MS_no_combination);
    }
    result.scan_list.scans.push(scan);
    result.scan_list.scans.extend(extra_scans);

    if detail_level == DetailLevel::FullData {
        let mut get_line_data = ms_levels_to_centroid(ms_level);
        let mut mz: Vec<f64> = Vec::new();
        let mut intensity: Vec<f64> = Vec::new();
        if combine {
            result.set_cv(MS_centroid_spectrum);
            let mut mobility = Vec::new();
            let mut isolation = (Vec::new(), Vec::new());
            let whole = is_pass_entire_dia_pasef_frame && config.include_isolation_arrays;
            combined_data(
                list,
                index,
                &mut mz,
                &mut intensity,
                &mut mobility,
                whole.then_some(&mut isolation),
            )?;
            if config.sort_and_jitter {
                sort_and_jitter(
                    &mut mz,
                    &mut [
                        &mut intensity,
                        &mut mobility,
                        &mut isolation.0,
                        &mut isolation.1,
                    ],
                );
            }
            result
                .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
                .map_err(|e| Error::Malformed(e.to_string()))?;
            let mut arrays = vec![(
                MS_mean_inverse_reduced_ion_mobility_array,
                MS_Vs_cm_2,
                mobility,
            )];
            if whole {
                // Each point has [m/z, intensity, 1/K0, isolation low, isolation high].
                arrays.push((
                    MS_scanning_quadrupole_position_lower_bound_m_z_array,
                    MS_m_z,
                    isolation.0,
                ));
                arrays.push((
                    MS_scanning_quadrupole_position_upper_bound_m_z_array,
                    MS_m_z,
                    isolation.1,
                ));
            }
            for (cv, units, data) in arrays {
                let mut array = BinaryDataArray::default();
                let mut p = CVParam::new(cv);
                p.units = units;
                array.params.cv_params.push(p);
                array.data = data;
                result
                    .binary_data_array_ptrs
                    .push(std::sync::Arc::new(array));
            }
        } else {
            if !get_line_data {
                if profile_data(list, index, &mut mz, &mut intensity)? {
                    result.set_cv(MS_profile_spectrum);
                } else {
                    get_line_data = true;
                }
            }
            if get_line_data {
                result.set_cv(MS_centroid_spectrum);
                line_data(list, index, &mut mz, &mut intensity)?;
                if !mz.is_empty() && ms_levels_to_centroid(ms_level) {
                    result.set_cv(MS_profile_spectrum);
                }
            }
            result
                .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
                .map_err(|e| Error::Malformed(e.to_string()))?;
        }
        result.default_array_length = mz.len();
    } else if detail_level == DetailLevel::FullMetadata {
        if combine {
            result.default_array_length = combined_size(list, index)?;
            result.set_cv(MS_centroid_spectrum);
        } else {
            let get_line_data = ms_levels_to_centroid(ms_level);
            let mut n = 0;
            let mut has_profile = false;
            if !get_line_data && let Some(size) = profile_size(list, index)? {
                n = size;
                has_profile = size > 0;
            }
            if get_line_data || !has_profile {
                result.default_array_length = line_size(list, index)?;
                result.set_cv(MS_centroid_spectrum);
            } else {
                result.default_array_length = n;
                result.set_cv(MS_profile_spectrum);
            }
        }
    }
    Ok(result)
}

/// 1/K0 of the precursor, where the file has one: that of the ddaPASEF precursor's apex
/// (`Precursors.ScanNumber`, through the calibration of the spectrum's frame), or the one the method
/// states for a prm-PASEF target. diaPASEF windows and MS/MS without PASEF have none.
fn precursor_one_over_k0(data: &CompassData, index: usize, iso: &Isolation) -> Result<Option<f64>> {
    let Backend::Tdf(t) = &data.backend else {
        return Ok(None);
    };
    if t.kind == PasefKind::Prm {
        return Ok(iso.target_one_over_k0);
    }
    let Some(scan) = iso.precursor_scan else {
        return Ok(None);
    };
    let frame = if data.combine {
        t.combined[index].frame
    } else {
        t.scan_window_at(index)
            .ok_or_else(|| crate::adapters::bruker::tims::bad_index(index))?
            .0
    };
    Ok(Some(t.one_over_k0(frame, scan)?).filter(|k| *k > 0.0))
}

fn vendor_spectrum(list: &SpectrumListBruker, index: usize) -> Result<VendorSpectrum> {
    let data = &*list.data;
    let scan_range = data.scan_range();
    match &data.backend {
        Backend::Tdf(t) => {
            let (pos, scan0, isolation, one_over_k0) = if data.combine {
                let c = t.combined[index];
                let f = &t.frames[c.frame as usize];
                let iso = match c.window {
                    Some(k) => Some(f.windows[k as usize].isolation.clone()),
                    None => f.whole_frame_isolation.clone(),
                };
                // The combined spectrum's 1/K0 is that of the ddaPASEF precursor apex; for
                // other spectra it only gates the windowGroup user param (never written).
                let scan = iso
                    .as_ref()
                    .and_then(|i| i.precursor_scan)
                    .unwrap_or(f64::from(c.begin));
                let k = t.one_over_k0(c.frame, scan)?;
                (c.frame, c.begin, iso, k)
            } else {
                let (pos, scan0, window) = t
                    .scan_window_at(index)
                    .ok_or_else(|| crate::adapters::bruker::tims::bad_index(index))?;
                let iso = t.isolation_at(pos, scan0, window).cloned();
                let k = t.one_over_k0(pos, f64::from(scan0))?;
                (pos, scan0, iso, k)
            };
            let _ = scan0;
            let f = &t.frames[pos as usize];
            Ok(VendorSpectrum {
                ms_level: f.ms_level,
                retention_time: f.info.retention_time_seconds,
                scan_range,
                polarity: polarity(f.info.polarity),
                tic: f.info.summed_intensities.unwrap_or(0) as f64,
                bpi: f.info.max_intensity.unwrap_or(0) as f64,
                one_over_k0,
                window_group: f.window_group,
                isolation,
                // TimsData.cpp translateScanMode: in-source or broad-band CID
                in_source: matches!(f.info.scan_mode, Some(3..=5)),
                maldi: false,
            })
        }
        Backend::Tsf(t) => {
            let pos = t.spectra[index];
            let f = &t.frames[pos as usize];
            Ok(VendorSpectrum {
                ms_level: i32::from(f.ms_level()),
                retention_time: f.retention_time_seconds,
                scan_range,
                polarity: polarity(f.polarity),
                tic: f.summed_intensities.unwrap_or(0.0),
                bpi: f.max_intensity.unwrap_or(0.0),
                one_over_k0: 0.0,
                window_group: 0,
                isolation: t.msms.get(&f.id).cloned(),
                in_source: false,
                maldi: t.maldi.contains_key(&f.id),
            })
        }
    }
}

/// `Frames.Polarity`: `+`/`-` set the scan polarity; anything else (NULL, no column, other
/// text, all `Polarity::Unknown`) writes none. pwiz writes a negative
/// scan for anything but `+`; Bruker's schema allows only `+` and `-`.
fn polarity(p: rawbridge_bruker::tdf::Polarity) -> Option<bool> {
    match p {
        rawbridge_bruker::tdf::Polarity::Positive => Some(true),
        rawbridge_bruker::tdf::Polarity::Negative => Some(false),
        rawbridge_bruker::tdf::Polarity::Unknown => None,
    }
}

/// Profile data (`getProfileData`): TDF has none; TSF acquisitions with `HasProfileSpectra=1`
/// read the frame's profile spectrum (see `Tsf::profile_spectrum`). Returns whether profile data
/// was produced.
fn profile_data(
    list: &SpectrumListBruker,
    index: usize,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<f64>,
) -> Result<bool> {
    match &list.data.backend {
        Backend::Tsf(t) if t.has_profile => {
            let (m, i) = t.profile_spectrum(t.spectra[index])?;
            *mz = m;
            *intensity = i;
            Ok(!mz.is_empty())
        }
        _ => Ok(false),
    }
}

/// `getProfileDataSize`. The SDK's own count is not observable in any reference (msconvert writes
/// full data); this is the length `getProfileData` gives, so metadata and data agree.
fn profile_size(list: &SpectrumListBruker, index: usize) -> Result<Option<usize>> {
    match &list.data.backend {
        Backend::Tsf(t) if t.has_profile => Ok(Some(t.profile_spectrum(t.spectra[index])?.0.len())),
        _ => Ok(None),
    }
}

fn line_data(
    list: &SpectrumListBruker,
    index: usize,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<f64>,
) -> Result<()> {
    match &list.data.backend {
        Backend::Tdf(t) => {
            let (pos, scan0) = t
                .scan_at(index)
                .ok_or_else(|| crate::adapters::bruker::tims::bad_index(index))?;
            let d = t.decoded(pos)?;
            let (a, b) = (
                d.scan_offsets[scan0 as usize],
                d.scan_offsets[scan0 as usize + 1],
            );
            mz.clear();
            mz.extend_from_slice(&d.mz[a..b]);
            intensity.clear();
            intensity.extend_from_slice(&d.intensity[a..b]);
            Ok(())
        }
        Backend::Tsf(t) => {
            if !t.has_line {
                return Ok(());
            }
            let (m, i) = t.line_spectrum(t.spectra[index])?;
            *mz = m;
            *intensity = i;
            Ok(())
        }
    }
}

fn line_size(list: &SpectrumListBruker, index: usize) -> Result<usize> {
    match &list.data.backend {
        Backend::Tdf(t) => {
            let (pos, scan0) = t
                .scan_at(index)
                .ok_or_else(|| crate::adapters::bruker::tims::bad_index(index))?;
            let d = t.decoded(pos)?;
            Ok(d.scan_offsets[scan0 as usize + 1] - d.scan_offsets[scan0 as usize])
        }
        Backend::Tsf(t) => {
            if !t.has_line {
                return Ok(0);
            }
            Ok(t.frames[t.spectra[index] as usize].peak_count.unwrap_or(0))
        }
    }
}

/// `getCombinedSpectrumData` with sortAndJitter: `sort_together` orders the points by m/z with
/// MSVC's (unstable) `std::sort` over their indices, so points with equal m/z keep the order
/// pwiz's build gives them; then each run of equal m/z values is spread, the k-th repeat
/// raised by `1e-8 * k`. Verified against pwiz's `-combineIMS` references
/// (`tests/bruker_reference.rs`), which the pwiz test writes with sortAndJitter on.
fn sort_and_jitter(mz: &mut Vec<f64>, others: &mut [&mut Vec<f64>]) {
    let mut order: Vec<usize> = (0..mz.len()).collect();
    {
        let key: &[f64] = mz;
        rawbridge_filters::msvc_sort::msvc_sort(&mut order, &mut |a: &usize, b: &usize| {
            key[*a] < key[*b]
        });
    }
    let permute = |v: &[f64]| -> Vec<f64> { order.iter().map(|&i| v[i]).collect() };
    *mz = permute(mz);
    for v in others.iter_mut().filter(|v| !v.is_empty()) {
        **v = permute(v);
    }
    // add jitter to identical m/z values (which come from different mobility bins)
    let mut i = 1;
    while i < mz.len() {
        if mz[i - 1] == mz[i] {
            let start = i - 1;
            while i < mz.len() && mz[start] == mz[i] {
                mz[i] += 1e-8 * (i - start) as f64;
                i += 1;
            }
            // pwiz's outer loop then steps past the first value after the run.
            i += 1;
        } else {
            i += 1;
        }
    }
}

/// Scans whose peaks a combined spectrum holds, in order: every scan of the range, or for a
/// whole diaPASEF frame the active scans of its window group (`activeScansOnly`).
fn combined_scans(t: &crate::adapters::bruker::tims::Tdf, index: usize) -> Vec<(u32, f64, f64)> {
    let c = t.combined[index];
    let f = &t.frames[c.frame as usize];
    if t.pass_entire && f.ms_level > 1 && f.window_group > 0 {
        t.active_scans
            .get(&f.window_group)
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(|a| (a.scan, a.low, a.high))
            .collect()
    } else {
        (c.begin..c.end).map(|s| (s, 0.0, 0.0)).collect()
    }
}

/// `getCombinedSpectrumData`: the peaks of each scan in [`combined_scans`] order, each with its
/// scan's 1/K0, and for whole diaPASEF frames its scan's isolation bounds when asked.
fn combined_data(
    list: &SpectrumListBruker,
    index: usize,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<f64>,
    mobility: &mut Vec<f64>,
    mut isolation: Option<&mut (Vec<f64>, Vec<f64>)>,
) -> Result<()> {
    let Backend::Tdf(t) = &list.data.backend else {
        unreachable!()
    };
    let c = t.combined[index];
    let d = t.decoded(c.frame)?;
    let model = t.mobility_model(c.frame)?;
    for (s, low, high) in combined_scans(t, index) {
        if s >= c.end || s < c.begin {
            return Err(Error::Malformed(format!(
                "[Reader_Bruker] diaPASEF window scan {s} is outside the frame's scans {}..{}",
                c.begin, c.end
            )));
        }
        let (a, b) = (d.scan_offsets[s as usize], d.scan_offsets[s as usize + 1]);
        if a == b {
            continue;
        }
        let k = model
            .one_over_k0(f64::from(s))
            .map_err(crate::adapters::bruker::tims::tdf_err)?;
        mz.extend_from_slice(&d.mz[a..b]);
        intensity.extend_from_slice(&d.intensity[a..b]);
        mobility.extend(std::iter::repeat_n(k, b - a));
        if let Some((lo, hi)) = isolation.as_deref_mut() {
            lo.extend(std::iter::repeat_n(low, b - a));
            hi.extend(std::iter::repeat_n(high, b - a));
        }
    }
    Ok(())
}

fn combined_size(list: &SpectrumListBruker, index: usize) -> Result<usize> {
    let Backend::Tdf(t) = &list.data.backend else {
        unreachable!()
    };
    let c = t.combined[index];
    let d = t.decoded(c.frame)?;
    Ok(combined_scans(t, index)
        .iter()
        .filter(|(s, _, _)| *s >= c.begin && *s < c.end)
        .map(|(s, _, _)| d.scan_offsets[*s as usize + 1] - d.scan_offsets[*s as usize])
        .sum())
}
