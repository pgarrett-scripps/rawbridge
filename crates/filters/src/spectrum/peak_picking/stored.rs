// The reader list detection and the processing method names follow ProteoWizard
// pwiz/analysis/spectrum_processing/SpectrumList_PeakPicker.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Stored vendor centroids for `peakPicking vendor`.
//!
//! pwiz `dynamic_cast`s the list directly below `SpectrumList_PeakPicker` to each vendor
//! reader's `SpectrumList` type and asks the vendor library for centroids. rawbridge has no
//! vendor library: it can only return the centroids the instrument software wrote to the file.
//! A reader whose lists hold such centroids implements [`StoredCentroids`] and registers its
//! list type once with [`register_stored_centroids`].

use crate::integer_set::IntegerSet;
use rawbridge_msdata::model::{DetailLevel, Result, SpectrumList, SpectrumPtr};
use std::any::TypeId;
use std::sync::RwLock;

/// For which of the selected profile spectra of a run the file stores centroids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredCentroidCoverage {
    /// Every one of them (also when no selected spectrum is a profile spectrum).
    All,
    /// Some of them.
    Some,
    /// None of them.
    None,
}

impl StoredCentroidCoverage {
    /// Coverage of the selected profile spectra, each `true` if its centroids are stored.
    /// Stops at the first proof of [`StoredCentroidCoverage::Some`].
    pub fn of(profile_spectra: impl IntoIterator<Item = bool>) -> Self {
        let (mut stored, mut missing) = (false, false);
        for has_centroids in profile_spectra {
            if has_centroids {
                stored = true;
            } else {
                missing = true;
            }
            if stored && missing {
                return StoredCentroidCoverage::Some;
            }
        }
        if missing {
            StoredCentroidCoverage::None
        } else {
            StoredCentroidCoverage::All
        }
    }
}

/// A vendor reader's spectrum list whose file stores centroids beside the profile data.
pub trait StoredCentroids: Send + Sync {
    /// The userParam pwiz records in the peak picking processing method for this vendor.
    fn processing_method_name(&self) -> &'static str;

    /// For which profile spectra at `ms_levels` the file stores centroids.
    fn coverage(&self, ms_levels: &IntegerSet) -> StoredCentroidCoverage;

    /// Spectrum `index`. At `ms_levels`, a profile spectrum with stored centroids returns them
    /// and is marked with both "centroid spectrum" and "profile spectrum" (the peak picker then
    /// drops the profile term); one without returns its profile, never computed centroids.
    fn spectrum_with_stored_centroids(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels: &IntegerSet,
    ) -> Result<SpectrumPtr>;
}

/// Returns the [`StoredCentroids`] interface of a list of one registered type.
pub(super) type Downcast =
    for<'a> fn(&'a (dyn SpectrumList + 'static)) -> Option<&'a dyn StoredCentroids>;

static REGISTRY: RwLock<Vec<(TypeId, Downcast)>> = RwLock::new(Vec::new());

fn downcast_to<'a, T: SpectrumList + StoredCentroids + 'static>(
    list: &'a (dyn SpectrumList + 'static),
) -> Option<&'a dyn StoredCentroids> {
    list.downcast_ref::<T>().map(|l| l as &dyn StoredCentroids)
}

/// Registers the reader list type `T`. Call once at start-up; returns `false` if `T` was already
/// registered.
pub fn register_stored_centroids<T: SpectrumList + StoredCentroids + 'static>() -> bool {
    let id = TypeId::of::<T>();
    let mut registry = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    if registry.iter().any(|(t, _)| *t == id) {
        return false;
    }
    registry.push((id, downcast_to::<T>));
    true
}

/// The downcast that applies to `list`, if its type is registered.
pub(super) fn detect(list: &(dyn SpectrumList + 'static)) -> Option<Downcast> {
    let registry = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    registry.iter().map(|(_, d)| *d).find(|d| d(list).is_some())
}
