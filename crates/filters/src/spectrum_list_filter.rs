// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_Filter.hpp/.cpp
// (SpectrumList_Filter and its Predicate interface) at ed8dc8a (Apache-2.0). See NOTICE.

//! Selection framework: a spectrum sub-list chosen by a predicate.
//! pwiz: `SpectrumList_Filter`.
//!
//! The predicate is evaluated EAGERLY for every input spectrum when the list is
//! built: first on the [`SpectrumIdentity`]; if that is indeterminate, on the
//! spectrum fetched at increasing [`DetailLevel`]s (starting at
//! [`Predicate::suggested_detail_level`], never lowered between spectra, raised
//! at most to `FullMetadata` unless the predicate suggested `FullData`).
//! Spectra still indeterminate are dropped. Kept spectra are re-indexed
//! `0..n-1` with their ids unchanged. No processing method is recorded.

use crate::error::{FilterError, Result};
use crate::factory::{IterationListener, IterationStatus};
use rawbridge_msdata::model::{
    DetailLevel, Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper,
    SpectrumPtr,
};
use std::sync::Arc;

/// Three-valued predicate result (`boost::logic::tribool`): `None` = indeterminate.
pub type Tribool = Option<bool>;

/// Filter predicate. pwiz: `SpectrumList_Filter::Predicate`.
///
/// Methods take `&mut self` because pwiz predicates keep mutable state
/// (`mutable bool eos_`) to stop early via [`done`](Self::done).
pub trait Predicate {
    /// Detail level of the first spectrum fetch; must be `FullData` if binary
    /// data is needed. pwiz: `suggestedDetailLevel()`.
    fn suggested_detail_level(&self) -> DetailLevel {
        DetailLevel::InstantMetadata
    }

    /// Decide from the identity alone; `None` asks for the spectrum.
    /// pwiz: `accept(const SpectrumIdentity&)`.
    fn accept_identity(&mut self, identity: &SpectrumIdentity) -> Result<Tribool>;

    /// Decide from the spectrum; `None` asks for more detail.
    /// pwiz: `accept(const Spectrum&)` (default: reject).
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let _ = spectrum;
        Ok(Some(false))
    }

    /// True when no later spectrum can be accepted (early termination).
    /// pwiz: `done()`.
    fn done(&self) -> bool {
        false
    }

    /// How the predicate filters, for progress messages. pwiz: `describe()`.
    fn describe(&self) -> String;
}

/// Spectrum sub-list selected by a [`Predicate`]. pwiz: `SpectrumList_Filter`.
pub struct SpectrumListFilter {
    base: SpectrumListWrapper,
    spectrum_identities: Vec<SpectrumIdentity>,
    index_map: Vec<usize>,
}

impl SpectrumListFilter {
    /// Builds the sub-list, running `predicate` over every spectrum of `original`
    /// (no progress listener). pwiz: `SpectrumList_Filter(original, predicate)`.
    pub fn new(original: SpectrumListPtr, predicate: &mut dyn Predicate) -> Result<Self> {
        Self::new_with_progress(original, predicate, None)
    }

    /// Like [`new`](Self::new), reporting `"filtering spectra (by <describe>)"`
    /// per input spectrum; a [`IterationStatus::Cancel`] answer stops the scan
    /// (the list keeps what was accepted so far).
    /// pwiz: `SpectrumList_Filter(original, predicate, ilr)`.
    pub fn new_with_progress(
        original: SpectrumListPtr,
        predicate: &mut dyn Predicate,
        progress: Option<&dyn IterationListener>,
    ) -> Result<Self> {
        let base = SpectrumListWrapper::new(original.clone());
        let mut spectrum_identities = Vec::new();
        let mut index_map = Vec::new();
        let mut detail_level = predicate.suggested_detail_level();

        let mut push = |identity: &SpectrumIdentity| {
            index_map.push(identity.index);
            let mut id = identity.clone();
            id.index = spectrum_identities.len();
            spectrum_identities.push(id);
        };

        for i in 0..original.size() {
            if let Some(listener) = progress {
                let message = format!("filtering spectra (by {})", predicate.describe());
                if listener.update(i, original.size(), &message) == IterationStatus::Cancel {
                    break;
                }
            }
            if predicate.done() {
                break;
            }
            // first try to determine acceptance based on SpectrumIdentity alone
            let identity = original.spectrum_identity(i)?.clone();
            match predicate.accept_identity(&identity)? {
                Some(true) => push(&identity),
                Some(false) => {}
                None => loop {
                    // not enough info -- we need to retrieve the Spectrum
                    let spectrum = original.spectrum_with_detail(i, detail_level)?;
                    let accepted = predicate.accept(&spectrum)?;
                    if accepted.is_none() && detail_level < DetailLevel::FullMetadata {
                        detail_level = next_level(detail_level);
                    } else {
                        if accepted == Some(true) {
                            push(&identity);
                        }
                        break;
                    }
                },
            }
        }

        Ok(SpectrumListFilter {
            base,
            spectrum_identities,
            index_map,
        })
    }

    /// Convenience: wrap into a [`SpectrumListPtr`].
    pub fn create(
        original: SpectrumListPtr,
        mut predicate: impl Predicate,
    ) -> Result<SpectrumListPtr> {
        Ok(Arc::new(Self::new(original, &mut predicate)?))
    }

    /// [`create`](Self::create) with a progress listener (pwiz passes `ilr`).
    pub fn create_with_progress(
        progress: Option<&dyn IterationListener>,
        original: SpectrumListPtr,
        mut predicate: impl Predicate,
    ) -> Result<SpectrumListPtr> {
        Ok(Arc::new(Self::new_with_progress(
            original,
            &mut predicate,
            progress,
        )?))
    }

    fn original_index(&self, index: usize) -> rawbridge_msdata::model::Result<usize> {
        self.index_map.get(index).copied().ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[SpectrumList_Filter] index {index} out of range (size {})",
                self.index_map.len()
            ))
        })
    }
}

/// The next [`DetailLevel`] (pwiz `DetailLevel(int(level) + 1)`).
pub(crate) fn next_level(level: DetailLevel) -> DetailLevel {
    match level {
        DetailLevel::InstantMetadata => DetailLevel::FastMetadata,
        DetailLevel::FastMetadata => DetailLevel::FullMetadata,
        DetailLevel::FullMetadata | DetailLevel::FullData => DetailLevel::FullData,
    }
}

impl SpectrumList for SpectrumListFilter {
    fn size(&self) -> usize {
        self.index_map.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.spectrum_identities.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[SpectrumList_Filter] index {index} out of range (size {})",
                self.spectrum_identities.len()
            ))
        })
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
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let original_index = self.original_index(index)?;
        let original = self
            .base
            .inner
            .spectrum_with_detail(original_index, detail_level)?;
        let mut new_spectrum = (*original).clone();
        new_spectrum.identity.index = index;
        Ok(Arc::new(new_spectrum))
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// Helper used by several predicates: `spectrum.cvParamChild(MS_spectrum_type)`
/// is unknown (`None`), or whether it is_a `MS_mass_spectrum`.
pub(crate) fn is_mass_spectrum(spectrum: &Spectrum) -> Option<bool> {
    use rawbridge_msdata::model::{CVID_Unknown, MS_mass_spectrum, MS_spectrum_type, cv_is_a};
    let param = spectrum.cv_param_child(MS_spectrum_type);
    if param.cvid == CVID_Unknown {
        None
    } else {
        Some(cv_is_a(param.cvid, MS_mass_spectrum))
    }
}

/// `spectrum.cvParam(MS_ms_level)` as an int, `None` if absent.
pub(crate) fn ms_level(spectrum: &Spectrum) -> Result<Option<i32>> {
    use rawbridge_msdata::model::{CVID_Unknown, MS_ms_level};
    let param = spectrum.cv_param(MS_ms_level);
    if param.cvid == CVID_Unknown {
        return Ok(None);
    }
    Ok(Some(param.value_as::<i32>().map_err(FilterError::from)?))
}

#[cfg(test)]
pub(crate) mod test_support {
    //! pwiz SpectrumList_FilterTest.cpp `createSpectrumList`.
    use rawbridge_msdata::model::*;
    use std::sync::Arc;

    pub fn create_spectrum_list(id_prefix: &str) -> SpectrumListPtr {
        let mut sl = SpectrumListSimple::default();
        for i in 0..11usize {
            let mut spectrum = Spectrum::default();
            spectrum.identity.index = i;
            spectrum.identity.id = format!("{id_prefix}scan={}", 100 + i);
            spectrum.set_mz_intensity_pairs(
                &vec![MZIntensityPair::default(); i],
                MS_number_of_detector_counts,
            );

            // add mz/intensity to the spectra for mzPresent filter
            let mut mzint = vec![MZIntensityPair::default(); i * 2];
            for j in 1..(i * 2) {
                mzint.push(MZIntensityPair::new((j * 100) as f64, (j * j) as f64));
            }
            spectrum.set_mz_intensity_pairs(&mzint, MS_number_of_detector_counts);

            if i == 10 {
                spectrum.set_cv(MS_emission_spectrum);
                spectrum.scan_list.scans.push(Scan::default());
                spectrum.scan_list.scans[0].set_value(MS_preset_scan_configuration, (i % 4) as i32);
                spectrum.scan_list.scans[0].set(MS_scan_start_time, (420 + i) as i32, UO_second);
                sl.spectra.push(Arc::new(spectrum));
                continue;
            }

            let is_ms1 = i.is_multiple_of(3);
            spectrum.set_value(MS_ms_level, if is_ms1 { 1 } else { 2 });
            spectrum.set_cv(if is_ms1 {
                MS_MS1_spectrum
            } else {
                MS_MSn_spectrum
            });

            // outfit the spectra with mass analyzer definitions to test the massAnalyzer filter
            let mut ic = InstrumentConfiguration::default();
            if i.is_multiple_of(3) {
                ic.component_list
                    .push(Component::from_cvid(MS_orbitrap, 0).unwrap());
            } else if i % 2 == 1 {
                ic.component_list
                    .push(Component::from_cvid(MS_quadrupole, 0).unwrap());
                ic.component_list
                    .push(Component::from_cvid(MS_orbitrap, 1).unwrap());
            } else {
                ic.component_list
                    .push(Component::from_cvid(MS_radial_ejection_linear_ion_trap, 0).unwrap());
            }
            let scan0 = Scan {
                instrument_configuration_ptr: Some(Arc::new(ic)),
                ..Default::default()
            };
            spectrum.scan_list.scans.push(scan0);

            // add thermo scan filter lines to the MS1 spectra
            if i == 0 || i == 6 {
                spectrum.scan_list.scans[0]
                    .set_value(MS_filter_string, "FTMS + p NSI SIM ms [595.0000-655.0000]");
            } else if i == 3 || i == 9 {
                spectrum.scan_list.scans[0]
                    .set_value(MS_filter_string, "FTMS + p NSI SIM ms [395.0000-1005.0000]");
            }

            if !i.is_multiple_of(3) {
                spectrum
                    .precursors
                    .push(Precursor::with_charge(((i + 4) * 100) as f64, 3));
            }

            // add precursors, activation types, and thermo scan filter lines to the MS2 spectra
            let mz = (i + 4) * 100;
            let mut filter_line = String::new();
            if i == 1 || i == 5 {
                spectrum.precursors[0]
                    .activation
                    .set_cv(MS_electron_transfer_dissociation);
                filter_line =
                    format!("FTMS + c NSI Full ms2 {mz}.0000@etd30.00 [100.0000-2000.0000]");
            } else if i == 2 {
                spectrum.precursors[0]
                    .activation
                    .set_cv(MS_collision_induced_dissociation);
                filter_line =
                    format!("ITMS + c NSI Full ms2 {mz}.0000@cid30.00 [100.0000-2000.0000]");
            } else if i == 4 {
                spectrum.precursors[0].activation.set_cv(MS_HCD);
                filter_line =
                    format!("ITMS + c NSI Full ms2 {mz}.0000@hcd30.00 [100.0000-2000.0000]");
            } else if i == 8 {
                spectrum.precursors[0].activation.set_cv(MS_IRMPD);
                filter_line =
                    format!("ITMS + c NSI Full ms2 {mz}.0000@irmpd30.00 [100.0000-2000.0000]");
            } else if i == 7 {
                spectrum.precursors[0]
                    .activation
                    .set_cv(MS_electron_transfer_dissociation);
                spectrum.precursors[0]
                    .activation
                    .set_cv(MS_collision_induced_dissociation);
                filter_line =
                    format!("FTMS + c NSI Full ms2 {mz}.0000@irmpd30.00 [100.0000-2000.0000]");
            }

            spectrum.scan_list.scans.push(Scan::default());
            spectrum.scan_list.scans[0].set_value(MS_preset_scan_configuration, (i % 4) as i32);
            spectrum.scan_list.scans[0].set(MS_scan_start_time, (420 + i) as i32, UO_second);
            if !i.is_multiple_of(3) {
                spectrum.scan_list.scans[0].set_value(MS_filter_string, filter_line);
            }
            sl.spectra.push(Arc::new(spectrum));
        }
        Arc::new(sl)
    }

    pub fn ids(sl: &dyn SpectrumList) -> Vec<String> {
        (0..sl.size())
            .map(|i| sl.spectrum_identity(i).unwrap().id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/spectrum_processing/SpectrumList_FilterTest.cpp at ed8dc8a
    // (testEven, testEvenMS2, testSelectedIndices, testHasBinaryData). The predicate-specific
    // tests live next to each filter.
    use super::test_support::*;
    use super::*;
    use crate::error::Result;
    use rawbridge_msdata::model::*;

    struct EvenPredicate;
    impl Predicate for EvenPredicate {
        fn accept_identity(&mut self, id: &SpectrumIdentity) -> Result<Tribool> {
            Ok(Some(id.index.is_multiple_of(2)))
        }
        fn describe(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn even() {
        let sl = create_spectrum_list("");
        let filter = SpectrumListFilter::new(sl, &mut EvenPredicate).unwrap();
        assert_eq!(filter.size(), 6);
        for i in 0..filter.size() {
            let id = filter.spectrum_identity(i).unwrap();
            assert_eq!(id.index, i);
            assert_eq!(id.id, format!("scan={}", 100 + i * 2));
            let spectrum = filter.spectrum(i, false).unwrap();
            assert_eq!(spectrum.identity.index, i);
            assert_eq!(spectrum.identity.id, format!("scan={}", 100 + i * 2));
        }
    }

    struct EvenMs2Predicate;
    impl Predicate for EvenMs2Predicate {
        fn accept_identity(&mut self, id: &SpectrumIdentity) -> Result<Tribool> {
            Ok(if !id.index.is_multiple_of(2) {
                Some(false)
            } else {
                None
            })
        }
        fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
            match is_mass_spectrum(spectrum) {
                None => return Ok(None),
                Some(false) => return Ok(Some(false)),
                Some(true) => {}
            }
            Ok(ms_level(spectrum)?.map(|l| l == 2))
        }
        fn describe(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn even_ms2() {
        let filter =
            SpectrumListFilter::new(create_spectrum_list(""), &mut EvenMs2Predicate).unwrap();
        assert_eq!(ids(&filter), vec!["scan=102", "scan=104", "scan=108"]);
    }

    struct SelectedIndexPredicate {
        past_max_index: bool,
    }
    impl Predicate for SelectedIndexPredicate {
        fn accept_identity(&mut self, id: &SpectrumIdentity) -> Result<Tribool> {
            if id.index > 5 {
                self.past_max_index = true;
            }
            Ok(Some(matches!(id.index, 1 | 3 | 5)))
        }
        fn done(&self) -> bool {
            self.past_max_index
        }
        fn describe(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn selected_indices() {
        let mut p = SelectedIndexPredicate {
            past_max_index: false,
        };
        let filter = SpectrumListFilter::new(create_spectrum_list(""), &mut p).unwrap();
        assert_eq!(ids(&filter), vec!["scan=101", "scan=103", "scan=105"]);
    }

    /// Stands in for pwiz's mzML round trip: a file-backed list returns no
    /// binary data below `FullData`.
    struct NoBinaryBelowFullData(SpectrumListPtr);
    impl SpectrumList for NoBinaryBelowFullData {
        fn size(&self) -> usize {
            self.0.size()
        }
        fn spectrum_identity(
            &self,
            i: usize,
        ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
            self.0.spectrum_identity(i)
        }
        fn spectrum(&self, i: usize, bin: bool) -> rawbridge_msdata::model::Result<SpectrumPtr> {
            let mut s = (*self.0.spectrum(i, bin)?).clone();
            if !bin {
                for a in &mut s.binary_data_array_ptrs {
                    Arc::make_mut(a).data.clear();
                }
            }
            Ok(Arc::new(s))
        }
    }

    struct HasBinaryDataPredicate(DetailLevel);
    impl Predicate for HasBinaryDataPredicate {
        fn suggested_detail_level(&self) -> DetailLevel {
            self.0
        }
        fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
            Ok(None)
        }
        fn accept(&mut self, s: &Spectrum) -> Result<Tribool> {
            Ok(s.binary_data_array_ptrs.first().map(|a| !a.data.is_empty()))
        }
        fn describe(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn has_binary_data() {
        let mut msd = MSData::new();
        examples::initialize_tiny(&mut msd);
        let sl: SpectrumListPtr = Arc::new(NoBinaryBelowFullData(
            msd.run.spectrum_list_ptr.clone().unwrap(),
        ));
        let filter = SpectrumListFilter::new(
            sl.clone(),
            &mut HasBinaryDataPredicate(DetailLevel::FullMetadata),
        )
        .unwrap();
        assert!(filter.empty());
        let filter =
            SpectrumListFilter::new(sl, &mut HasBinaryDataPredicate(DetailLevel::FullData))
                .unwrap();
        assert_eq!(filter.size(), 4);
    }
}
