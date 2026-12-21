// Ported from ProteoWizard pwiz/analysis/chromatogram_processing/ChromatogramList_Filter.hpp/.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.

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
