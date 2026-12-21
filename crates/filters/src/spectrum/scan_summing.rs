// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ScanSummer.hpp/.cpp,
// pwiz/utility/misc/sort_together.hpp and SpectrumListFactory.cpp (filterCreator_scanSummer)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `scanSumming [precursorTol=] [scanTimeTol=] [ionMobilityTol=] [sumMs1<bool>]`:
//! sums MS2 sub-scans whose precursors agree within the m/z, scan time and ion
//! mobility tolerances (Waters DDA, Bruker PASEF).
//!
//! Grouping happens once, at construction, over every input spectrum. Each
//! group becomes one output spectrum at the position of its first member; the
//! other members disappear from the list.

use crate::args::parse_key_value_pair;
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, IterationListener, SpectrumFilterEntry};
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::append_processing_method;
use rawbridge_msdata::model::lexical::lexical_cast_string;
use rawbridge_msdata::model::{
    CVID_Unknown, DetailLevel, LexicalCast, MS_inverse_reduced_ion_mobility, MS_ms_level,
    MS_scan_start_time, MS_scan_window_lower_limit, MS_scan_window_upper_limit,
    MS_selected_ion_m_z, RealConvertPolicy, Spectrum, SpectrumIdentity, SpectrumList,
    SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam, to_string_f64,
};
use std::sync::Arc;

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "scanSumming",
    usage: "[precursorTol=<precursor tolerance>] [scanTimeTol=<scan time tolerance in seconds>] [ionMobilityTol=<ion mobility tolerance>]",
    details: "This filter sums MS2 sub-scans whose precursors are within <precursor tolerance> (default: 0.05 m/z), <scan time tolerance> (default: 10 s), and for ion mobility data, <ion mobility tolerance> (default 0.01 ms or vs/cm^2). It is intended for some Waters DDA data and Bruker PASEF data, where sub-scans should be summed together to increase the SNR.",
};

/// pwiz `precursorGroup`.
#[derive(Clone, Debug, Default)]
struct PrecursorGroup {
    precursor_mzs: Vec<f64>,
    scan_times: Vec<f64>,
    ion_mobilities: Vec<f64>,
    index_list: Vec<usize>,
}

/// pwiz anonymous `median` (sorts a copy; pwiz sorts the group's vector in
/// place, which does not change any later result).
fn median(input: &[f64]) -> f64 {
    if input.is_empty() {
        return 0.0;
    }
    let mut v = input.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let midpoint = v.len() / 2;
    if v.len().is_multiple_of(2) {
        (v[midpoint] + v[midpoint - 1]) / 2.0
    } else {
        v[midpoint]
    }
}

/// pwiz `SpectrumList_ScanSummer`.
pub struct SpectrumListScanSummer {
    base: SpectrumListWrapper,
    sum_ms1: bool,
    /// pwiz `spectrumIdentities`: local cache with fixed-up index fields.
    spectrum_identities: Vec<SpectrumIdentity>,
    /// pwiz `indexMap`: new index -> original index.
    index_map: Vec<usize>,
    /// pwiz `precursorMap`: new index -> precursor group (`None` for MS1).
    precursor_map: Vec<Option<usize>>,
    /// The groups `precursorMap` points to (pwiz holds them by shared_ptr).
    groups: Vec<PrecursorGroup>,
}

/// `std::map<double, precursorGroupPtr>::lower_bound`.
fn lower_bound(map: &[(f64, usize)], key: f64) -> usize {
    map.partition_point(|e| e.0 < key)
}

impl SpectrumListScanSummer {
    /// pwiz constructor: groups the spectra and records the processing method.
    pub fn new(
        inner: SpectrumListPtr,
        precursor_tol: f64,
        r_time_tol: f64,
        mobility_tol: f64,
        sum_ms1: bool,
        progress: Option<&dyn IterationListener>,
    ) -> Result<Self> {
        let mut list = SpectrumListScanSummer {
            base: SpectrumListWrapper::new(inner),
            sum_ms1,
            spectrum_identities: Vec::new(),
            index_map: Vec::new(),
            precursor_map: Vec::new(),
            groups: Vec::new(),
        };
        list.group(precursor_tol, r_time_tol, mobility_tol, progress)
            .map_err(|e| {
                FilterError::runtime(format!(
                    "[SpectrumList_ScanSummer::ctor()] Error grouping spectra: {}",
                    e.what()
                ))
            })?;

        // add processing methods to the copy of the inner SpectrumList's data processing
        append_processing_method(list.base.dp_mut(), |method| {
            method.user_params.push(UserParam::named(
                "summing of spectra from the same precursor adjacent in time and/or mobility space",
            ));
            for (name, value) in [
                ("m/z tolerance", precursor_tol),
                ("scan time tolerance", r_time_tol),
                ("ion mobility tolerance", mobility_tol),
            ] {
                method.user_params.push(UserParam::new(
                    name,
                    to_string_f64(value, RealConvertPolicy::AutoNotation),
                    "xsd:double",
                    CVID_Unknown,
                ));
            }
            method.user_params.push(UserParam::new(
                "sumMS1",
                if sum_ms1 { "true" } else { "false" },
                "xsd:boolean",
                CVID_Unknown,
            ));
        });
        Ok(list)
    }

    /// pwiz `pushSpectrum`.
    fn push_spectrum(&mut self, identity: &SpectrumIdentity) {
        self.index_map.push(identity.index);
        let mut id = identity.clone();
        id.index = self.spectrum_identities.len();
        self.spectrum_identities.push(id);
    }

    /// The grouping loop of the pwiz constructor.
    fn group(
        &mut self,
        precursor_tol: f64,
        r_time_tol: f64,
        mobility_tol: f64,
        progress: Option<&dyn IterationListener>,
    ) -> Result<()> {
        let inner = self.base.inner.clone();
        // pwiz `precursorList`: std::map<double, precursorGroupPtr>, kept sorted
        let mut precursor_list: Vec<(f64, usize)> = Vec::new();
        for i in 0..inner.size() {
            if let Some(listener) = progress {
                // pwiz ignores the listener's answer here
                listener.update(
                    i,
                    inner.size(),
                    "grouping spectra with similar precursor m/z, scan time, and ion mobility",
                );
            }
            let identity = inner.spectrum_identity(i)?.clone();
            let s = inner.spectrum(i, false)?;
            let precursor_mz = get_precursor_mz(&s)?;

            if precursor_mz == 0.0 {
                // ms1 scans do not need grouping
                self.push_spectrum(&identity);
                self.precursor_map.push(None);
                continue;
            }
            let Some(scan) = s.scan_list.scans.first() else {
                // pwiz reads scans[0] unchecked; fail closed
                return Err(FilterError::runtime(format!(
                    "spectrum {} has a precursor but no scan",
                    identity.id
                )));
            };
            let r_time = scan.cv_param(MS_scan_start_time).value_as::<f64>()?;
            let ion_mobility =
                scan.cv_param_value_or_default(MS_inverse_reduced_ion_mobility, 0.0)?;

            if precursor_list.is_empty() {
                // pwiz sets lowerMZlimit/upperMZlimit here (only used by commented-out
                // code); the values are still parsed, so a bad value still throws
                if let Some(window) = scan.scan_windows.first() {
                    window.cv_param_value_or_default(MS_scan_window_lower_limit, 0.0)?;
                    window.cv_param_value_or_default(MS_scan_window_upper_limit, 3000.0)?;
                }
            }

            // first element where mz >= precursorMZ - tolerance, up to precursorMZ + tolerance
            let begin = lower_bound(&precursor_list, precursor_mz - precursor_tol);
            let end = lower_bound(&precursor_list, precursor_mz + precursor_tol);
            let mut found_group = false;
            for &(_, g) in precursor_list.get(begin..end.max(begin)).unwrap_or(&[]) {
                let group = &mut self.groups[g];
                let time_diff = (r_time - group.scan_times[0]).abs();
                let im_diff = (ion_mobility - group.ion_mobilities[0]).abs();
                if (r_time_tol == 0.0 || time_diff < r_time_tol)
                    && (mobility_tol == 0.0 || im_diff < mobility_tol)
                {
                    group.precursor_mzs.push(precursor_mz);
                    group.scan_times.push(r_time);
                    group.ion_mobilities.push(ion_mobility);
                    group.index_list.push(i);
                    found_group = true;
                    break;
                }
            }

            if !found_group {
                self.push_spectrum(&identity);
                let g = self.groups.len();
                self.groups.push(PrecursorGroup {
                    precursor_mzs: vec![precursor_mz],
                    scan_times: vec![r_time],
                    ion_mobilities: vec![ion_mobility],
                    index_list: vec![i],
                });
                self.precursor_map.push(Some(g));
                // precursorList[precursorMZ] = newGroup (replaces an equal key)
                let pos = lower_bound(&precursor_list, precursor_mz);
                if pos < precursor_list.len() && precursor_list[pos].0 == precursor_mz {
                    precursor_list[pos].1 = g;
                } else {
                    precursor_list.insert(pos, (precursor_mz, g));
                }
            }
        }
        // pwiz also copies the groups into ms2RetentionTimes sorted by scan time;
        // nothing reads that vector
        Ok(())
    }

    /// pwiz `sumSubScansNaive`: merges the reference spectrum's own points that
    /// are within 1e-6 m/z, then adds the other group members' points (within
    /// 1e-2 m/z of an existing point: summed; otherwise inserted).
    fn sum_sub_scans_naive(
        &self,
        x: &mut Vec<f64>,
        y: &mut Vec<f64>,
        group: Option<&PrecursorGroup>,
    ) -> Result<()> {
        if x.len() != y.len() {
            return Err(FilterError::runtime(
                "[SpectrumList_ScanSummer::sumSubScansNaive()] x and y arrays must be the same size",
            ));
        }

        // sort_together(summedMZ, {summedIntensity}) with std::sort on indices
        let mut indices: Vec<usize> = (0..x.len()).collect();
        {
            let keys: &[f64] = x;
            msvc_sort(&mut indices, &mut |a, b| keys[*a] < keys[*b]);
        }
        let sorted_x: Vec<f64> = indices.iter().map(|&i| x[i]).collect();
        let sorted_y: Vec<f64> = indices.iter().map(|&i| y[i]).collect();
        *x = sorted_x;
        *y = sorted_y;
        let summed_mz = x;
        let summed_intensity = y;

        if summed_mz.len() > 1 {
            let mut binned_mz = Vec::with_capacity(summed_mz.len());
            let mut binned_intensity = Vec::with_capacity(summed_mz.len());
            binned_mz.push(summed_mz[0]);
            binned_intensity.push(summed_intensity[0]);
            let mut i = 1;
            while i < summed_mz.len() {
                let back = *binned_mz.last().expect("non-empty");
                if (back - summed_mz[i]).abs() < 1e-6 {
                    while i < summed_mz.len() && (back - summed_mz[i]).abs() < 1e-6 {
                        *binned_intensity.last_mut().expect("non-empty") += summed_intensity[i];
                        i += 1;
                    }
                    i -= 1;
                } else {
                    binned_mz.push(summed_mz[i]);
                    binned_intensity.push(summed_intensity[i]);
                }
                i += 1;
            }
            *summed_mz = binned_mz;
            *summed_intensity = binned_intensity;
        }

        let Some(group) = group else {
            return Ok(());
        };

        for &idx in &group.index_list[1..] {
            let s2 = self
                .base
                .inner
                .spectrum_with_detail(idx, DetailLevel::FullData)?;
            let (Some(sub_mz), Some(sub_intensity)) = (s2.get_mz_array(), s2.get_intensity_array())
            else {
                return Err(FilterError::runtime(format!(
                    "sub-scan {} has no m/z or intensity array",
                    s2.identity.id
                )));
            };
            let (sub_mz, sub_intensity) = (&sub_mz.data, &sub_intensity.data);
            if sub_intensity.len() < sub_mz.len() {
                return Err(FilterError::runtime(format!(
                    "sub-scan {} has fewer intensities than m/z values",
                    s2.identity.id
                )));
            }
            for j in 0..sub_mz.len() {
                // check if this m/z point was recorded from a previous sub-scan
                let index_mz = summed_mz.partition_point(|&v| v < sub_mz[j] - 1e-2);
                if index_mz == summed_mz.len() {
                    summed_mz.push(sub_mz[j]);
                    summed_intensity.push(sub_intensity[j]);
                } else if (summed_mz[index_mz] - sub_mz[j]).abs() > 1e-2 {
                    // the closest value is not this m/z: start a new point
                    summed_mz.insert(index_mz, sub_mz[j]);
                    summed_intensity.insert(index_mz, sub_intensity[j]);
                } else {
                    // recorded from a previous sub-scan for this precursor: sum
                    summed_intensity[index_mz] += sub_intensity[j];
                }
            }
        }
        Ok(())
    }

    /// The `try` block of pwiz `spectrum(index, DetailLevel)`.
    fn sum(&self, index: usize, ms_level: i32, summed: &mut SpectrumPtr) -> Result<()> {
        let mut group = None;
        if ms_level > 1 {
            let Some(g) = self.precursor_map[index] else {
                return Err(FilterError::runtime(
                    "ms2 index points to null precursorGroupPtr",
                ));
            };
            let g = &self.groups[g];
            group = Some(g);

            // output ms2 spectra by retention time, grab the appropriate spectrum
            *summed = self.base.inner.spectrum(g.index_list[0], true)?;
            let s = Arc::make_mut(summed);
            let Some(scan) = s.scan_list.scans.first_mut() else {
                return Err(FilterError::runtime("summed spectrum has no scan"));
            };
            for p in &mut scan.cv_params {
                if p.cvid == MS_scan_start_time {
                    p.value = lexical_cast_string(&median(&g.scan_times));
                } else if p.cvid == MS_inverse_reduced_ion_mobility {
                    p.value = lexical_cast_string(&median(&g.ion_mobilities));
                }
            }
            let Some(si) = s
                .precursors
                .first_mut()
                .and_then(|p| p.selected_ions.first_mut())
            else {
                return Err(FilterError::runtime(
                    "summed spectrum's first precursor has no selected ion",
                ));
            };
            for p in &mut si.cv_params {
                if p.cvid == MS_selected_ion_m_z {
                    p.value = lexical_cast_string(&median(&g.precursor_mzs));
                }
            }

            // keep only first scan
            s.scan_list.scans.truncate(1);
        }

        let s: &mut Spectrum = Arc::make_mut(summed);
        let arrays = &s.binary_data_array_ptrs;
        let mz_index = arrays.iter().position(|a| {
            a.has_cv_param(rawbridge_msdata::model::MS_m_z_array)
                || a.has_cv_param(rawbridge_msdata::model::MS_wavelength_array)
        });
        let intensity_index = arrays
            .iter()
            .position(|a| a.has_cv_param(rawbridge_msdata::model::MS_intensity_array));
        let (Some(mz_index), Some(intensity_index)) = (mz_index, intensity_index) else {
            return Err(FilterError::runtime(
                "spectrum has no m/z or intensity array",
            ));
        };
        if mz_index > 1 || intensity_index > 1 {
            // pwiz assumes arrays 0 and 1 are m/z and intensity and may erase the
            // real ones below; fail closed instead of guessing
            return Err(FilterError::runtime(
                "m/z and intensity arrays are not the first two binary data arrays",
            ));
        }

        // remove extra arrays that are the same length as the m/z array because
        // summing does not preserve the one-to-one correspondence
        let mz_len = s.binary_data_array_ptrs[mz_index].data.len();
        let mut i = 2;
        while i < s.binary_data_array_ptrs.len() {
            if s.binary_data_array_ptrs[i].data.len() == mz_len {
                s.binary_data_array_ptrs.remove(i);
            } else {
                i += 1;
            }
        }

        let mut mzs =
            std::mem::take(&mut Arc::make_mut(&mut s.binary_data_array_ptrs[mz_index]).data);
        let mut intensities =
            std::mem::take(&mut Arc::make_mut(&mut s.binary_data_array_ptrs[intensity_index]).data);
        let result = self.sum_sub_scans_naive(&mut mzs, &mut intensities, group);
        s.default_array_length = mzs.len();
        Arc::make_mut(&mut s.binary_data_array_ptrs[mz_index]).data = mzs;
        Arc::make_mut(&mut s.binary_data_array_ptrs[intensity_index]).data = intensities;
        result
    }
}

/// pwiz `SpectrumList_ScanSummer::getPrecursorMz`: the first selected ion m/z
/// of any precursor, else 0.
fn get_precursor_mz(spectrum: &Spectrum) -> Result<f64> {
    for precursor in &spectrum.precursors {
        for si in &precursor.selected_ions {
            let param = si.cv_param(MS_selected_ion_m_z);
            if param.cvid != CVID_Unknown {
                return Ok(f64::lexical_cast(&param.value)?);
            }
        }
    }
    Ok(0.0)
}

impl SpectrumList for SpectrumListScanSummer {
    fn size(&self) -> usize {
        self.index_map.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.spectrum_identities.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumList_ScanSummer::spectrumIdentity()] index {index} out of range"
            ))
        })
    }

    fn spectrum(
        &self,
        index: usize,
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        // pwiz spectrum(index, DetailLevel) ignores the detail level: always full data
        let Some(&summed_scan_index) = self.index_map.get(index) else {
            return Err(rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumList_ScanSummer::spectrum()] index {index} out of range"
            )));
        };
        let mut summed = self.base.inner.spectrum(summed_scan_index, true)?;

        let ms_level = summed.cv_param(MS_ms_level).value_as::<i32>()?;
        if ms_level > 1 || self.sum_ms1 {
            self.sum(index, ms_level, &mut summed).map_err(|e| {
                rawbridge_msdata::model::Error::runtime(format!(
                    "[SpectrumList_ScanSummer::spectrum()] Error summing precursor sub-scans: {}",
                    e.what()
                ))
            })?;
        }

        Arc::make_mut(&mut summed).identity.index = index; // redefine the index
        Ok(summed)
    }

    fn spectrum_with_detail(
        &self,
        index: usize,
        _detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.spectrum(index, true)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, carg: &str) -> Result<SpectrumListPtr> {
    let mut arg = carg.to_string();
    let precursor_tol = parse_key_value_pair(&mut arg, "precursorTol=", 0.05f64)?; // m/z
    let scan_time_tol = parse_key_value_pair(&mut arg, "scanTimeTol=", 10.0f64)?; // seconds
    // ms for drift time or Vs/cm^2 for TIMS
    let ion_mobility_tol = parse_key_value_pair(&mut arg, "ionMobilityTol=", 0.01f64)?;
    let sum_ms1 = parse_key_value_pair(&mut arg, "sumMs1", false)?;
    if arg.contains('=') {
        return Err(FilterError::user(format!(
            "[SpectrumList_ScanSummer] unused argument (key=value) in {arg}; supported arguments are precursorTol, scanTimeTol, ionMobilityTol, and sumMs1"
        )));
    }
    Ok(Arc::new(SpectrumListScanSummer::new(
        inner,
        precursor_tol,
        scan_time_tol,
        ion_mobility_tol,
        sum_ms1,
        ctx.progress(),
    )?))
}

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests;
