// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PeakPicker.hpp/.cpp,
// SpectrumListFactory.cpp (filterCreator_nativeCentroid) and pwiz/analysis/common/PeakDetector.hpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `peakPicking`: replaces profile data with picked peaks (centroiding).
//!
//! Picker types: no type or legacy `true`/`false` (local maximum, window 3)
//! and `cwt` (CantWaiT wavelet picker). `vendor`, msconvert's most common
//! spelling, returns the centroids the file stores, for the reader lists
//! registered with [`register_stored_centroids`]; pwiz calls the vendor DLLs,
//! which rawbridge does not have. Where the file stores none, `vendor` runs
//! the default open picker ([`DEFAULT_PICKER`]) and prints one warning naming
//! it. The processing method names what ran: the vendor's centroids, the open
//! picker, or both; with both, every open-picked spectrum carries a
//! [`OPEN_PICKED_PARAM`] userParam.
//!
//! `gaussian` is a rawbridge extension, not in pwiz: [`GaussianFitPeakDetector`].

mod cwt;
mod gaussian_fit;
mod local_maximum;
pub(crate) mod stored;
mod zero_sample_filler;

#[cfg(test)]
mod tests;

pub use cwt::CwtPeakDetector;
pub use gaussian_fit::{GaussianFitPeakDetector, PeakIntensity};
pub use local_maximum::LocalMaximumPeakDetector;
pub use stored::{StoredCentroidCoverage, StoredCentroids, register_stored_centroids};

use crate::args::parse_key_value_pair;
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::integer_set::IntegerSet;
use crate::istream::is_space;
use crate::peak_filter::append_processing_method;
use rawbridge_msdata::model::{
    BinaryDataArrayPtr, CVParam, DetailLevel, LexicalCast, MS_EMR_spectrum, MS_absorption_spectrum,
    MS_centroid_spectrum, MS_emission_spectrum, MS_ion_mobility_array, MS_ms_level,
    MS_peak_picking, MS_profile_spectrum, MS_scanning_quadrupole_position_lower_bound_m_z_array,
    MS_scanning_quadrupole_position_upper_bound_m_z_array, MS_spectrum_representation,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
};
use rawbridge_msdata::warning::warn;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// Finds peaks in a profile signal. pwiz: `PeakDetector`.
pub trait PeakDetector: Send + Sync {
    /// Appends the picked peaks of the signal `(x, y)` to the output vectors.
    /// Errors carry pwiz's exception text. pwiz: `detect(x, y, xPeakValues, yPeakValues)`.
    fn detect(
        &self,
        x: &[f64],
        y: &[f64],
        x_peak_values: &mut Vec<f64>,
        y_peak_values: &mut Vec<f64>,
    ) -> std::result::Result<(), String>;

    /// [`detect`](Self::detect), also appending for each peak the index of the sample it is: its
    /// highest one, or for a zero that is not in the signal the one next to it. `None` for a picker
    /// whose peaks are not single samples.
    fn detect_samples(
        &self,
        _x: &[f64],
        _y: &[f64],
        _x_peak_values: &mut Vec<f64>,
        _y_peak_values: &mut Vec<f64>,
        _samples: &mut Vec<usize>,
    ) -> Option<std::result::Result<(), String>> {
        None
    }

    /// Whether the detector picks each mobility scan of a combined spectrum on its own, so that no
    /// peak joins two scans. pwiz's pickers do not: they see the frame as one profile.
    fn picks_mobility_scans_apart(&self) -> bool {
        false
    }

    /// Name recorded in the processing method. pwiz: `name()`.
    fn name(&self) -> &'static str;

    /// Settings recorded in the processing method after the name. Empty for pwiz's pickers, which
    /// record none.
    fn settings(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}

/// Shared peak detector. pwiz: `PeakDetectorPtr`.
pub type PeakDetectorPtr = Arc<dyn PeakDetector>;

fn detail_from_u8(v: u8) -> DetailLevel {
    match v {
        0 => DetailLevel::InstantMetadata,
        1 => DetailLevel::FastMetadata,
        2 => DetailLevel::FullMetadata,
        _ => DetailLevel::FullData,
    }
}

fn detail_to_u8(d: DetailLevel) -> u8 {
    match d {
        DetailLevel::InstantMetadata => 0,
        DetailLevel::FastMetadata => 1,
        DetailLevel::FullMetadata => 2,
        DetailLevel::FullData => 3,
    }
}

/// Spectrum list replacing peak profiles with picked peaks. pwiz: `SpectrumList_PeakPicker`.
pub struct SpectrumListPeakPicker {
    base: SpectrumListWrapper,
    algorithm: Option<PeakDetectorPtr>,
    ms_levels_to_peak_pick: IntegerSet,
    /// pwiz `mutable minDetailLevel_`.
    min_detail_level: AtomicU8,
    /// `peakPicking vendor` over a list with stored centroids (pwiz `mode_` 1-7).
    stored: Option<StoredMode>,
    /// [`FilterContext::keep_ion_mobility`].
    keep_ion_mobility: bool,
    /// [`FilterContext::unstated_ms_level_is_1`].
    unstated_ms_level_is_1: bool,
}

/// How a [`SpectrumListPeakPicker`] gets stored centroids.
struct StoredMode {
    downcast: stored::Downcast,
    /// Some selected profile spectra store none: the open picker runs on those.
    mixed: bool,
}

/// userParam on a spectrum the open picker centroided in a file whose other spectra have
/// stored vendor centroids; its value is the picker's name.
pub const OPEN_PICKED_PARAM: &str = "peak picker";

impl SpectrumListPeakPicker {
    /// pwiz constructor, pwiz algorithm mode (`mode_` 0): `algorithm` picks every profile
    /// spectrum at the selected levels.
    pub fn new(
        inner: SpectrumListPtr,
        algorithm: Option<PeakDetectorPtr>,
        ms_levels_to_peak_pick: IntegerSet,
    ) -> Self {
        let names = algorithm.iter().map(|a| a.name()).collect::<Vec<_>>();
        Self::build(
            inner,
            algorithm.clone(),
            ms_levels_to_peak_pick,
            &names,
            None,
        )
    }

    /// `peakPicking vendor`: the stored centroids of the list directly below (pwiz's
    /// `dynamic_cast` on `&*inner`; lists further down are not searched), and `algorithm` for
    /// the profile spectra that store none. Second value: for which spectra centroids are
    /// stored, [`StoredCentroidCoverage::None`] when the list is not registered.
    pub fn with_stored_centroids(
        inner: SpectrumListPtr,
        algorithm: PeakDetectorPtr,
        ms_levels_to_peak_pick: IntegerSet,
    ) -> (Self, StoredCentroidCoverage) {
        let found = stored::detect(inner.as_ref()).and_then(|downcast| {
            let list = downcast(inner.as_ref())?;
            Some((
                downcast,
                list.processing_method_name(),
                list.coverage(&ms_levels_to_peak_pick),
            ))
        });
        let (names, mode, coverage) = match found {
            Some((downcast, vendor, StoredCentroidCoverage::All)) => (
                vec![vendor],
                Some(StoredMode {
                    downcast,
                    mixed: false,
                }),
                StoredCentroidCoverage::All,
            ),
            Some((downcast, vendor, StoredCentroidCoverage::Some)) => (
                vec![vendor, algorithm.name()],
                Some(StoredMode {
                    downcast,
                    mixed: true,
                }),
                StoredCentroidCoverage::Some,
            ),
            Some((_, _, StoredCentroidCoverage::None)) | None => {
                (vec![algorithm.name()], None, StoredCentroidCoverage::None)
            }
        };
        (
            Self::build(inner, Some(algorithm), ms_levels_to_peak_pick, &names, mode),
            coverage,
        )
    }

    fn build(
        inner: SpectrumListPtr,
        algorithm: Option<PeakDetectorPtr>,
        ms_levels_to_peak_pick: IntegerSet,
        names: &[&'static str],
        stored: Option<StoredMode>,
    ) -> Self {
        let mut base = SpectrumListWrapper::new(inner);
        let ms_levels_str = ms_levels_to_peak_pick.to_string();
        append_processing_method(base.dp_mut(), |method| {
            method.set_cv(MS_peak_picking);
            for name in names {
                method.user_params.push(UserParam::named(*name));
            }
            // settings of an open picker that ran (pwiz's pickers have none)
            if let Some(a) = algorithm.as_ref().filter(|a| names.contains(&a.name())) {
                for (name, value) in a.settings() {
                    method
                        .user_params
                        .push(UserParam::new(name, value, "", Default::default()));
                }
            }
            if ms_levels_str != "1-" {
                method.user_params.push(UserParam::new(
                    "ms levels",
                    ms_levels_str.clone(),
                    "",
                    Default::default(),
                ));
            }
        });

        SpectrumListPeakPicker {
            base,
            algorithm,
            ms_levels_to_peak_pick,
            min_detail_level: AtomicU8::new(detail_to_u8(DetailLevel::InstantMetadata)),
            stored,
            keep_ion_mobility: false,
            unstated_ms_level_is_1: false,
        }
    }

    /// Returns the ion mobility and the scanning quadrupole range of the picked peaks, where the
    /// spectrum has them per point: the picked spectrum is then in m/z order, points of equal m/z in
    /// the order they had. Warns once where it cannot.
    /// Without this, as in pwiz, all of them are dropped without notice.
    #[must_use]
    pub fn keeping_ion_mobility(mut self, keep: bool) -> Self {
        self.keep_ion_mobility = keep;
        self
    }

    /// Picks a mass spectrum whose file states no MS level, or 0, as MS level 1, the level the
    /// library gives it. pwiz does not pick it.
    #[must_use]
    pub fn taking_unstated_ms_level_as_1(mut self, yes: bool) -> Self {
        self.unstated_ms_level_is_1 = yes;
        self
    }

    /// [`PeakDetector::detect_samples`] for the per-point arrays `per_point`, one range of
    /// `scans` at a time: the picked peaks in m/z order, with those arrays cut down to them.
    /// `None` when the picker cannot tell.
    #[allow(clippy::type_complexity)]
    fn detect_with_arrays(
        algorithm: &dyn PeakDetector,
        x: &[f64],
        y: &[f64],
        scans: &[std::ops::Range<usize>],
        per_point: &mut [BinaryDataArrayPtr],
    ) -> Option<std::result::Result<(Vec<f64>, Vec<f64>), String>> {
        let (mut xp, mut yp, mut samples) = (Vec::new(), Vec::new(), Vec::new());
        for scan in scans {
            let first = samples.len();
            let whole = *scan == (0..x.len());
            if let Err(e) = algorithm.detect_samples(
                if whole { x } else { &x[scan.clone()] },
                if whole { y } else { &y[scan.clone()] },
                &mut xp,
                &mut yp,
                &mut samples,
            )? {
                return Some(Err(e));
            }
            for sample in &mut samples[first..] {
                *sample += scan.start;
            }
        }
        let mut order: Vec<usize> = (0..xp.len()).collect();
        order.sort_by(|&a, &b| xp[a].total_cmp(&xp[b])); // stable
        for array in per_point {
            let data = order.iter().map(|&i| array.data[samples[i]]).collect();
            Arc::make_mut(array).data = data;
        }
        let ordered = |values: &[f64]| order.iter().map(|&i| values[i]).collect();
        Some(Ok((ordered(&xp), ordered(&yp))))
    }

    /// pwiz `accept(inner)`: always true.
    pub fn accept(_inner: &SpectrumListPtr) -> bool {
        true
    }

    /// pwiz `spectrum(index, detailLevel)` source switch on `mode_`.
    fn fetch(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        if let Some(mode) = &self.stored
            && let Some(list) = (mode.downcast)(self.base.inner.as_ref())
        {
            return list.spectrum_with_stored_centroids(
                index,
                detail_level,
                &self.ms_levels_to_peak_pick,
            );
        }
        // mode 0; pwiz notes "you'd think this would be detailLevel instead of true but
        // that breaks SpectrumListFactoryTest"
        self.base.inner.spectrum(index, true)
    }

    /// pwiz `msLevels()`.
    pub fn ms_levels(&self) -> &IntegerSet {
        &self.ms_levels_to_peak_pick
    }
}

/// The mobility scans of a combined spectrum: the runs of points with the same value in its first
/// ion mobility array of `len` values. One range of all points without one.
fn mobility_scans(arrays: &[BinaryDataArrayPtr], len: usize) -> Vec<std::ops::Range<usize>> {
    let Some(mobility) = arrays.iter().find(|a| {
        a.data.len() == len
            && (a.has_cv_param(MS_ion_mobility_array)
                || a.has_cv_param_child(MS_ion_mobility_array))
    }) else {
        return std::iter::once(0..len).collect();
    };
    let mut scans = Vec::new();
    let mut start = 0;
    for end in 1..=len {
        if end == len || mobility.data[end].to_bits() != mobility.data[end - 1].to_bits() {
            scans.push(start..end);
            start = end;
        }
    }
    scans
}

fn runtime(msg: impl Into<String>) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::runtime(msg.into())
}

impl SpectrumList for SpectrumListPeakPicker {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<SpectrumIdentity> {
        self.base.inner.make_spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.spectrum_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn spectrum_with_detail(
        &self,
        index: usize,
        mut detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let min_detail = detail_from_u8(self.min_detail_level.load(Ordering::Relaxed));
        if min_detail > detail_level {
            detail_level = min_detail;
        }

        let mut s = self.fetch(index, detail_level)?;

        let mut ms_level: i32 = s.cv_param(MS_ms_level).value_as()?;
        let light = [
            MS_EMR_spectrum,
            MS_absorption_spectrum,
            MS_emission_spectrum,
        ];
        if self.unstated_ms_level_is_1 && ms_level <= 0 && !light.iter().any(|&t| s.has_cv_param(t))
        {
            ms_level = 1;
        }
        if !self.ms_levels_to_peak_pick.contains(ms_level) {
            return Ok(s);
        }

        let has_spectrum_representation = s.has_cv_param_child(MS_spectrum_representation);
        if !has_spectrum_representation && detail_level < DetailLevel::FullMetadata {
            let next = detail_from_u8(detail_to_u8(detail_level) + 1);
            self.min_detail_level
                .store(detail_to_u8(next), Ordering::Relaxed);
            return self.spectrum_with_detail(index, next);
        }

        let is_centroided = s.has_cv_param(MS_centroid_spectrum);

        // return non-profile spectra as-is
        // (could have been acquired as centroid, or vendor may have done the centroiding)
        if is_centroided {
            // the vendor spectrum lists must put "profile spectrum" if they actually
            // performed centroiding. pwiz remove_if + single-element erase: exact for
            // the one profile term a spectrum can carry.
            if let Some(pos) = s
                .cv_params
                .iter()
                .position(|p| p.cvid == MS_profile_spectrum)
            {
                Arc::make_mut(&mut s).cv_params.remove(pos);
            }
            return Ok(s);
        }

        // is this declared as profile?
        let is_profile = s.has_cv_param(MS_profile_spectrum);
        // index into the spectrum's own cvParams of the term to replace (pwiz `itr`)
        let mut itr: Option<usize>;
        // index into paramGroupPtrs of the group holding the profile term
        let mut spec_rep_param_group: Option<usize> = None;
        if !is_profile {
            self.warn_once("[SpectrumList_PeakPicker]: one or more spectra have undeclared profile/centroid status, assuming profile data and that peakpicking is needed");
            itr = s
                .cv_params
                .iter()
                .position(|p| *p == MS_spectrum_representation); // this should be there if nothing else
            if itr.is_none() && !s.has_cv_param(MS_spectrum_representation) {
                self.warn_once(
                    "[SpectrumList_PeakPicker]: spectrum representation cvParam is missing completely",
                );
            }
        } else {
            itr = s.cv_params.iter().position(|p| *p == MS_profile_spectrum);
            if itr.is_none() {
                // we know spectrum is profile, so find it in paramGroups
                spec_rep_param_group = s
                    .param_group_ptrs
                    .iter()
                    .position(|pg| pg.cv_params.iter().any(|p| *p == MS_profile_spectrum));
                if spec_rep_param_group.is_none() {
                    return Err(runtime(
                        "[SpectrumList_PeakPicker]: spectrum isProfile==true but could not find profile cvParam (report this bug)",
                    ));
                }
            }
        }

        // make sure the spectrum has binary data (mode 0 already asked for it, so
        // pwiz's re-fetch returns the same arrays). A vendor list may return a
        // spectrum without arrays below DetailLevel_FullData; pwiz then re-fetches
        // the uncentroided spectrum and keeps its iterator into the old spectrum's
        // cvParams (a write to a released object). Here the term is looked up
        // again in the re-fetched spectrum.
        if s.get_mz_array().is_none() || s.get_intensity_array().is_none() {
            s = self.fetch(index, DetailLevel::FullData)?;
            if spec_rep_param_group.is_none() {
                itr = if is_profile {
                    s.cv_params.iter().position(|p| *p == MS_profile_spectrum)
                } else {
                    s.cv_params
                        .iter()
                        .position(|p| *p == MS_spectrum_representation)
                };
            }
        }
        let has_arrays = s.get_mz_array().is_some() && s.get_intensity_array().is_some();

        let spectrum = Arc::make_mut(&mut s);

        // replace profile or nonspecific term with centroid term; if spectrum
        // representation is in a paramGroup, migrate its parameters to the spectrum
        if let Some(g) = spec_rep_param_group {
            let pg = spectrum.param_group_ptrs[g].clone();
            spectrum.cv_params.extend(pg.cv_params.iter().cloned());
            itr = spectrum
                .cv_params
                .iter()
                .position(|p| *p == MS_profile_spectrum);
            // pwiz calls boost::range::remove without erase: the vector keeps its
            // size. With the group last, nothing moves and the reference stays; a
            // later group would leave a null ParamGroupPtr behind (the oracle
            // cannot write that), so fail closed.
            let pg_ptr = Arc::as_ptr(&pg);
            let first = spectrum
                .param_group_ptrs
                .iter()
                .position(|p| Arc::as_ptr(p) == pg_ptr)
                .unwrap_or(g);
            let moves = spectrum.param_group_ptrs[first + 1..]
                .iter()
                .any(|p| Arc::as_ptr(p) != pg_ptr);
            if moves {
                return Err(runtime(
                    "[SpectrumList_PeakPicker] profile spectrum term in a referenceableParamGroup that is not the spectrum's last group reference is not supported (pwiz leaves a null group reference)",
                ));
            }
        }

        if let Some(i) = itr {
            spectrum.cv_params[i] = CVParam::new(MS_centroid_spectrum);
        }
        spectrum.data_processing_ptr = Some(self.base.dp.clone());
        if let (Some(StoredMode { mixed: true, .. }), Some(a)) = (&self.stored, &self.algorithm) {
            // the processing method names both; say which one this spectrum got
            spectrum.user_params.push(UserParam::new(
                OPEN_PICKED_PARAM,
                a.name(),
                "xsd:string",
                Default::default(),
            ));
        }

        if detail_level < DetailLevel::FullMetadata {
            return Ok(s);
        }

        let wrap = |what: &str| {
            runtime(format!(
                "[SpectrumList_PeakPicker::spectrum()] Error picking peaks: {what}"
            ))
        };

        let Some(algorithm) = &self.algorithm else {
            // As with VendorOnlyPeakPicker
            return Err(wrap("[PeakDetector::NoVendorPeakPickingException]"));
        };

        if !has_arrays {
            // pwiz dereferences a null array pointer here (crash)
            return Err(runtime(
                "[SpectrumList_PeakPicker] profile spectrum has no m/z or intensity array",
            ));
        }

        let arrays = &spectrum.binary_data_array_ptrs;
        let is_mz = |a: &rawbridge_msdata::model::BinaryDataArray| {
            a.has_cv_param(rawbridge_msdata::model::MS_m_z_array)
                || a.has_cv_param(rawbridge_msdata::model::MS_wavelength_array)
        };
        let mz_index = arrays.iter().position(|a| is_mz(a)).expect("checked");
        let int_index = arrays
            .iter()
            .position(|a| a.has_cv_param(rawbridge_msdata::model::MS_intensity_array))
            .expect("checked");
        let mz_len = arrays[mz_index].data.len();
        if mz_len == 0 {
            return Ok(s);
        }

        // remove extra arrays that are the same length as the m/z array because pwiz
        // peak picking will not preserve the one-to-one correspondence
        if (mz_index >= 2 || int_index >= 2)
            && [mz_index, int_index]
                .iter()
                .any(|&i| i >= 2 && arrays[i].data.len() == mz_len)
        {
            // pwiz would erase the array it is about to pick from (dangling reference)
            return Err(runtime(
                "[SpectrumList_PeakPicker] m/z or intensity array after the second binary data array is not supported",
            ));
        }
        let mz_arr = arrays[mz_index].clone();
        let int_arr = arrays[int_index].clone();
        // the mobility scans of a combined spectrum, for a detector that picks them apart
        // (arrays of different lengths go to the detector whole: it reports them)
        let scans =
            if algorithm.picks_mobility_scans_apart() && arrays[int_index].data.len() == mz_len {
                mobility_scans(arrays, mz_len)
            } else {
                std::iter::once(0..mz_len).collect()
            };
        let mut per_point = Vec::new();
        let (mut mobility, mut quadrupole) = (false, false);
        let mut i = 2;
        while i < spectrum.binary_data_array_ptrs.len() {
            if spectrum.binary_data_array_ptrs[i].data.len() == mz_len {
                let array = spectrum.binary_data_array_ptrs.remove(i);
                if self.keep_ion_mobility {
                    let is_quadrupole = [
                        MS_scanning_quadrupole_position_lower_bound_m_z_array,
                        MS_scanning_quadrupole_position_upper_bound_m_z_array,
                    ]
                    .into_iter()
                    .any(|term| array.has_cv_param(term));
                    let is_mobility = array.has_cv_param(MS_ion_mobility_array)
                        || array.has_cv_param_child(MS_ion_mobility_array);
                    quadrupole |= is_quadrupole;
                    mobility |= is_mobility;
                    if is_quadrupole || is_mobility {
                        per_point.push(array);
                    }
                }
            } else {
                i += 1;
            }
        }

        let with_arrays = if per_point.is_empty() {
            None
        } else {
            Self::detect_with_arrays(
                algorithm.as_ref(),
                &mz_arr.data,
                &int_arr.data,
                &scans,
                &mut per_point,
            )
        };
        let (x_peak_values, y_peak_values) = match with_arrays {
            Some(picked) => {
                spectrum.binary_data_array_ptrs.append(&mut per_point);
                picked.map_err(|e| wrap(&e))?
            }
            None => {
                let lost = match (mobility, quadrupole) {
                    (false, false) => None,
                    (true, false) => Some("ion mobility"),
                    (false, true) => Some("quadrupole range"),
                    (true, true) => Some("ion mobility and quadrupole range"),
                };
                if let Some(lost) = lost {
                    self.warn_once(&format!(
                        "[SpectrumList_PeakPicker] the picked peaks have no {lost}: {} adds up the signal of all scans of a frame before it picks",
                        algorithm.name()
                    ));
                }
                let (mut x_peak_values, mut y_peak_values) = (Vec::new(), Vec::new());
                for scan in scans {
                    let whole = scan == (0..mz_len);
                    algorithm
                        .detect(
                            if whole {
                                &mz_arr.data
                            } else {
                                &mz_arr.data[scan.clone()]
                            },
                            if whole {
                                &int_arr.data
                            } else {
                                &int_arr.data[scan]
                            },
                            &mut x_peak_values,
                            &mut y_peak_values,
                        )
                        .map_err(|e| wrap(&e))?;
                }
                (x_peak_values, y_peak_values)
            }
        };

        let n = x_peak_values.len();
        Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mz_index]).data = x_peak_values;
        Arc::make_mut(&mut spectrum.binary_data_array_ptrs[int_index]).data = y_peak_values;
        spectrum.default_array_length = n;
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }

    fn benefits_from_worker_threads(&self) -> bool {
        match self.stored {
            Some(_) => self.base.inner_benefits_from_worker_threads(),
            None => true,
        }
    }
}

/// The open picker `peakPicking vendor` runs on profile spectra without stored centroids.
/// Chosen on a 1-file PSM comparison (docs/DIFFERENCES.md, "Peak picking").
pub const DEFAULT_PICKER: OpenPicker = OpenPicker::LocalMaximum;

/// The open peak pickers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPicker {
    /// Local maximum, window 3 (`peakPicking true`).
    LocalMaximum,
    /// CantWaiT wavelet picker (`peakPicking cwt`).
    Cwt,
}

/// pwiz `filterCreator_nativeCentroid`, with stored centroids in place of the vendor DLLs.
fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    // by default assume we are using the low-quality localMax code unless explicitly told otherwise

    // default values for CWT
    let mut vendor_requested = false;
    let mut prefer_cwt = false;
    let mut mz_tol = 0.1; // minimum spacing between peaks
    let mut min_snr = 1.0;
    let mut centroid = false; // for the cwt algorithm, whether to centroid fitted peaks
    let fixed_peaks_keep = 0; // always zero, except from charge determination algorithm

    let mut ms_level_sets = String::from("1-"); // peak-pick all MS levels by default

    // istringstream >> string: whitespace-separated tokens
    let mut tokens = arg
        .split(|c: char| c.is_ascii() && is_space(c as u8))
        .filter(|t| !t.is_empty());
    let picker_type = tokens.next().unwrap_or("");
    if picker_type.eq_ignore_ascii_case("gaussian") {
        return create_gaussian(ctx, inner, tokens);
    }

    let backwards_compatible = picker_type == "true" || picker_type == "false";

    if !picker_type.is_empty() && !backwards_compatible {
        vendor_requested = picker_type.eq_ignore_ascii_case("vendor");
        prefer_cwt = picker_type.eq_ignore_ascii_case("cwt")
            || (vendor_requested && DEFAULT_PICKER == OpenPicker::Cwt);

        for next_str in tokens {
            let Some(eq) = next_str.rfind('=') else {
                return Err(FilterError::user(format!(
                    "[SpectrumList_PeakPicker] = sign required after keyword argument: {next_str}"
                )));
            };
            let keyword = &next_str[..eq];
            let param_val = &next_str[eq + 1..];
            let mut s = next_str.to_string();

            if keyword.eq_ignore_ascii_case("snr") {
                min_snr = parse_key_value_pair(&mut s, "snr=", 1.0)?;
                if min_snr < 0.0 {
                    return Err(FilterError::user(
                        "[SpectrumList_PeakPicker] snr must be greater than or equal to zero.",
                    ));
                }
            } else if keyword.eq_ignore_ascii_case("peakSpace") {
                mz_tol = parse_key_value_pair(&mut s, "peakSpace=", 0.0)?;
                if mz_tol < 0.0 {
                    return Err(FilterError::user(
                        "[SpectrumList_PeakPicker] peakSpace must be greater than or equal to zero.",
                    ));
                }
            } else if keyword.eq_ignore_ascii_case("centroid") {
                centroid = parse_key_value_pair(&mut s, "centroid=", false)?;
            } else if keyword.eq_ignore_ascii_case("msLevel") {
                ms_level_sets = param_val.to_string();
            } else {
                return Err(FilterError::user(format!(
                    "[SpectrumList_PeakPicker] Invalid keyword argument: {keyword}"
                )));
            }
        }
    } else {
        // pwiz lexical_cast<bool> (false only for "0" and "false", so "" is true) picks
        // vendor or not; both run the local maximum picker here
        // (stored centroids are for the spelling `vendor` only)
        bool::lexical_cast(picker_type)?;
        if let Some(t) = tokens.next() {
            ms_level_sets = t.to_string();
        }
    }

    let ms_levels_to_centroid = IntegerSet::parsed(&ms_level_sets)?;

    let algorithm: PeakDetectorPtr = if prefer_cwt {
        Arc::new(CwtPeakDetector::new(
            min_snr,
            fixed_peaks_keep,
            mz_tol,
            centroid,
        ))
    } else {
        Arc::new(LocalMaximumPeakDetector::new(3))
    };
    if let Some(note) = inner.peak_picking_note() {
        warn(&note);
    }
    if !vendor_requested {
        return Ok(Arc::new(
            SpectrumListPeakPicker::new(inner, Some(algorithm), ms_levels_to_centroid)
                .keeping_ion_mobility(ctx.keep_ion_mobility)
                .taking_unstated_ms_level_as_1(ctx.unstated_ms_level_is_1),
        ));
    }
    let name = algorithm.name();
    let (list, coverage) =
        SpectrumListPeakPicker::with_stored_centroids(inner, algorithm, ms_levels_to_centroid);
    match coverage {
        StoredCentroidCoverage::All => {}
        StoredCentroidCoverage::Some => warn(&format!(
            "some spectra have no stored vendor centroids; using {name} for those (marked in the output)"
        )),
        StoredCentroidCoverage::None => {
            warn(&format!(
                "no stored vendor centroids available to this filter; using {name}"
            ));
        }
    }
    Ok(Arc::new(
        list.keeping_ion_mobility(ctx.keep_ion_mobility)
            .taking_unstated_ms_level_as_1(ctx.unstated_ms_level_is_1),
    ))
}

/// `peakPicking gaussian [snr=<x>] [valley=<x>] [intensity=area|apex] [msLevel=<ms_levels>]`
/// (rawbridge extension). Unlike pwiz's pickers, a keyword in the wrong case is an error, not
/// silently ignored.
fn create_gaussian<'a>(
    ctx: &FilterContext,
    inner: SpectrumListPtr,
    tokens: impl Iterator<Item = &'a str>,
) -> Result<SpectrumListPtr> {
    let user = |what: String| FilterError::user(format!("[SpectrumList_PeakPicker] {what}"));
    let number = |text: &str, token: &str| {
        text.parse::<f64>()
            .map_err(|_| user(format!("expected a number: {token}")))
    };
    let (mut snr, mut valley) = (None, None);
    let mut intensity = PeakIntensity::default();
    let mut ms_levels = "1-";
    for token in tokens {
        match token.split_once('=') {
            Some(("snr", v)) => snr = Some(number(v, token)?),
            Some(("valley", v)) => valley = Some(number(v, token)?),
            Some(("intensity", "area")) => intensity = PeakIntensity::Area,
            Some(("intensity", "apex")) => intensity = PeakIntensity::Apex,
            Some(("intensity", _)) => {
                return Err(user("intensity must be area or apex.".into()));
            }
            Some(("msLevel", v)) => ms_levels = v,
            Some((keyword, _)) => {
                return Err(user(format!("Invalid keyword argument: {keyword}")));
            }
            None => {
                return Err(user(format!(
                    "= sign required after keyword argument: {token}"
                )));
            }
        }
    }
    let detector = GaussianFitPeakDetector::new(
        snr.unwrap_or(gaussian_fit::DEFAULT_SNR),
        valley.unwrap_or(gaussian_fit::DEFAULT_VALLEY),
        intensity,
    )
    .map_err(user)?;
    Ok(Arc::new(
        SpectrumListPeakPicker::new(
            inner,
            Some(Arc::new(detector)),
            IntegerSet::parsed(ms_levels)?,
        )
        .keeping_ion_mobility(ctx.keep_ion_mobility),
    ))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "peakPicking",
    usage: "[<PickerType> [snr=<minimum signal-to-noise ratio>] [peakSpace=<minimum peak spacing>] [msLevel=<ms_levels>]]",
    details: "This filter performs centroiding on spectrawith the selected <ms_levels>, expressed as an int_set.  The value for <PickerType> must be \"cwt\" or \"vendor\": when <PickerType> = \"vendor\", vendor (Windows DLL) code is used if available.  IMPORTANT NOTE: since this filter operates on the raw data through the vendor DLLs, IT MUST BE THE FIRST FILTER IN ANY LIST OF FILTERS when \"vendor\" is used. The other option for PickerType is \"cwt\", which uses ProteoWizard's wavelet-based algorithm for performing peak-picking with a wavelet-space signal-to-noise ratio of <signal-to-noise ratio>.\nDefaults:\n <PickerType> is a low-quality (non-vendor) local maxima algorithm\n <signal-to-noise ratio> = 1.0\n <minimum peak spacing> = 0.1\n <ms_levels> = 1-\n ",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });
