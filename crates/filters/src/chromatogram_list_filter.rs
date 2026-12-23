// Ported from ProteoWizard pwiz/analysis/chromatogram_processing/ChromatogramList_Filter.hpp/.cpp
// and ChromatogramList_FilterTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Chromatogram sub-list chosen by a predicate. pwiz: `ChromatogramList_Filter`.
//!
//! Unlike the spectrum version, an indeterminate identity fetches the full
//! chromatogram (with binary data) once, and an indeterminate answer there
//! rejects it.

use crate::error::Result;
use crate::spectrum_list_filter::Tribool;
use rawbridge_msdata::model::{
    Chromatogram, ChromatogramIdentity, ChromatogramList, ChromatogramListPtr,
    ChromatogramListWrapper, ChromatogramPtr,
};
use std::sync::Arc;

/// Chromatogram filter predicate. pwiz: `ChromatogramList_Filter::Predicate`.
pub trait ChromatogramPredicate {
    /// pwiz `accept(const ChromatogramIdentity&)`.
    fn accept_identity(&mut self, identity: &ChromatogramIdentity) -> Result<Tribool>;

    /// pwiz `accept(const Chromatogram&)` (default: reject).
    fn accept(&mut self, chromatogram: &Chromatogram) -> Result<Tribool> {
        let _ = chromatogram;
        Ok(Some(false))
    }

    /// pwiz `done()`.
    fn done(&self) -> bool {
        false
    }

    /// pwiz `describe()`.
    fn describe(&self) -> String;
}

/// Chromatogram sub-list. pwiz: `ChromatogramList_Filter`.
pub struct ChromatogramListFilter {
    base: ChromatogramListWrapper,
    chromatogram_identities: Vec<ChromatogramIdentity>,
    index_map: Vec<usize>,
}

impl ChromatogramListFilter {
    /// pwiz `ChromatogramList_Filter(original, predicate)`.
    pub fn new(
        original: ChromatogramListPtr,
        predicate: &mut dyn ChromatogramPredicate,
    ) -> Result<Self> {
        let base = ChromatogramListWrapper::new(original.clone());
        let mut chromatogram_identities = Vec::new();
        let mut index_map = Vec::new();
        for i in 0..original.size() {
            if predicate.done() {
                break;
            }
            let identity = original.chromatogram_identity(i)?.clone();
            let accepted = match predicate.accept_identity(&identity)? {
                Some(a) => a,
                None => {
                    let chromatogram = original.chromatogram(i, true)?;
                    predicate.accept(&chromatogram)? == Some(true)
                }
            };
            if accepted {
                index_map.push(identity.index);
                let mut id = identity;
                id.index = chromatogram_identities.len();
                chromatogram_identities.push(id);
            }
        }
        Ok(ChromatogramListFilter {
            base,
            chromatogram_identities,
            index_map,
        })
    }
}

impl ChromatogramList for ChromatogramListFilter {
    fn size(&self) -> usize {
        self.index_map.len()
    }

    fn chromatogram_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&ChromatogramIdentity> {
        self.chromatogram_identities.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[ChromatogramList_Filter] index {index} out of range"
            ))
        })
    }

    fn chromatogram(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        let original_index = *self.index_map.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[ChromatogramList_Filter] index {index} out of range"
            ))
        })?;
        let original = self
            .base
            .inner
            .chromatogram(original_index, get_binary_data)?;
        let mut new_chromatogram = (*original).clone();
        new_chromatogram.identity.index = index;
        Ok(Arc::new(new_chromatogram))
    }

    fn wrapper(&self) -> Option<&ChromatogramListWrapper> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/chromatogram_processing/ChromatogramList_FilterTest.cpp.
    use super::*;
    use crate::chromatogram::index::ChromatogramIndexSetPredicate;
    use crate::integer_set::IntegerSet;
    use rawbridge_msdata::model::cv::*;
    use rawbridge_msdata::model::{ChromatogramListSimple, TimeIntensityPair};

    const TIC: &str = "TIC";
    const SRM: &str = "SRM SIC Q1=123.45 Q3=234.56";
    const SIM: &str = "SIM SIC Q1=123.45";

    fn chromatogram(index: usize, id: &str, kind: CVID) -> Chromatogram {
        let mut c = Chromatogram::default();
        c.identity.index = index;
        c.identity.id = id.into();
        c.set_time_intensity_pairs(
            &vec![TimeIntensityPair::default(); 42],
            UO_second,
            MS_number_of_detector_counts,
        );
        c.params.set_cv(kind);
        c
    }

    /// pwiz `createChromatogramList`.
    fn chromatogram_list() -> ChromatogramListPtr {
        let target = MS_isolation_window_target_m_z;
        let tic = chromatogram(0, TIC, MS_TIC_chromatogram);
        let mut srm = chromatogram(1, SRM, MS_selected_reaction_monitoring_chromatogram);
        let q1 = &mut srm.precursor.isolation_window.params;
        q1.set(target, 123.45, MS_m_z);
        srm.precursor.activation.params.set_cv(MS_CID);
        let q3 = &mut srm.product.isolation_window.params;
        q3.set(target, 234.56, MS_m_z);
        let mut sim = chromatogram(2, SIM, MS_selected_ion_monitoring_chromatogram);
        let q1 = &mut sim.precursor.isolation_window.params;
        q1.set(target, 123.45, MS_m_z);
        Arc::new(ChromatogramListSimple {
            chromatograms: vec![Arc::new(tic), Arc::new(srm), Arc::new(sim)],
            dp: None,
        })
    }

    /// The kept ids; identities and chromatograms must agree and be renumbered from 0.
    fn kept(predicate: &mut dyn ChromatogramPredicate) -> Vec<String> {
        let filter = ChromatogramListFilter::new(chromatogram_list(), predicate).unwrap();
        (0..filter.size())
            .map(|i| {
                let identity = filter.chromatogram_identity(i).unwrap();
                assert_eq!(identity.index, i);
                let c = filter.chromatogram(i, false).unwrap();
                assert_eq!(c.identity.index, i);
                assert_eq!(c.identity.id, identity.id);
                identity.id.clone()
            })
            .collect()
    }

    struct EvenPredicate;

    impl ChromatogramPredicate for EvenPredicate {
        fn accept_identity(&mut self, identity: &ChromatogramIdentity) -> Result<Tribool> {
            Ok(Some(identity.index.is_multiple_of(2)))
        }
        fn describe(&self) -> String {
            "even".into()
        }
    }

    #[test]
    fn even() {
        assert_eq!(kept(&mut EvenPredicate), [TIC, SIM]);
    }

    struct SelectedIndexPredicate {
        past_max_index: bool,
    }

    impl ChromatogramPredicate for SelectedIndexPredicate {
        fn accept_identity(&mut self, identity: &ChromatogramIdentity) -> Result<Tribool> {
            if identity.index > 2 {
                self.past_max_index = true;
            }
            Ok(Some(identity.index == 1 || identity.index == 2))
        }
        fn done(&self) -> bool {
            self.past_max_index
        }
        fn describe(&self) -> String {
            "selected indices".into()
        }
    }

    #[test]
    fn selected_indices() {
        let mut p = SelectedIndexPredicate {
            past_max_index: false,
        };
        assert_eq!(kept(&mut p), [SRM, SIM]);
    }

    #[test]
    fn index_set() {
        let mut set = IntegerSet::default();
        set.insert(1);
        set.insert(2);
        assert_eq!(
            kept(&mut ChromatogramIndexSetPredicate::new(set)),
            [SRM, SIM]
        );
    }
}
