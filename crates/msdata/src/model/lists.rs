// Ported from ProteoWizard pwiz/data/msdata/MSData.hpp/.cpp (SpectrumList, ChromatogramList and their Simple
// implementations), SpectrumListBase.hpp/.cpp, ChromatogramListBase.hpp, SpectrumListWrapper.hpp and
// pwiz/analysis/chromatogram_processing/ChromatogramListWrapper.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Lazy spectrum and chromatogram lists.
//!
//! pwiz counterparts: `SpectrumList`, `SpectrumListSimple`, `SpectrumListBase`,
//! `SpectrumListWrapper`, `SpectrumListIonMobilityBase`, `ChromatogramList`,
//! `ChromatogramListSimple`, `ChromatogramListBase`, `ChromatogramListWrapper`.
//!
//! # Overload names
//!
//! Rust has no overloading, so pwiz's `spectrum(index, bool)`,
//! `spectrum(index, DetailLevel)` and `spectrum(seed, bool)` are
//! [`SpectrumList::spectrum`], [`SpectrumList::spectrum_with_detail`] and
//! [`SpectrumList::spectrum_from_seed`].
//!
//! # Writing a decorator (pwiz `SpectrumListWrapper` subclass)
//!
//! Embed a [`SpectrumListWrapper`], implement the three required methods
//! (usually forwarding `size`/`spectrum_identity` to the wrapper) and return
//! `Some(&self.base)` from [`SpectrumList::wrapper`]. That hook switches the
//! default methods to pwiz's wrapper semantics: `find*` delegate to the inner
//! list when the sizes match, `data_processing_ptr` returns the wrapper's own
//! copy, `spectrum_with_detail` calls `spectrum(index, level == FullData)`.
//!
//! ```
//! use rawbridge_msdata::model::*;
//! struct EvenOnly { base: SpectrumListWrapper }
//! impl SpectrumList for EvenOnly {
//!     fn size(&self) -> usize { self.base.inner.size() / 2 }
//!     fn spectrum_identity(&self, i: usize) -> Result<&SpectrumIdentity> { self.base.inner.spectrum_identity(i * 2) }
//!     fn spectrum(&self, i: usize, bin: bool) -> Result<SpectrumPtr> { self.base.inner.spectrum(i * 2, bin) }
//!     fn wrapper(&self) -> Option<&SpectrumListWrapper> { Some(&self.base) }
//! }
//! ```
//!
//! A filter that drops or reorders spectra (pwiz `SpectrumList_Filter`)
//! needs its own identity list. Build it lazily in a
//! `std::sync::OnceLock<Vec<SpectrumIdentity>>` so `size()` and
//! `spectrum_identity()` can return references from `&self` without a
//! `Mutex`, and so wrapping stays cheap until the list is first used.
//!
//! # References held by spectra
//!
//! Spectra carry `Arc`s to data processing, source files and instrument
//! configurations, but these are id carriers: writers take content from the
//! `MSData` lists (see the crate docs). A filter must not read reference
//! content that msconvert edits after `wrap()` (the `MSData` data processing
//! list in particular); read ids, or content of objects nobody edits.
//!
//! # Threads and sharing
//!
//! Lists are `Send + Sync` and shared as `Arc<dyn SpectrumList>` (pwiz
//! `SpectrumListPtr`), so a writer can fetch spectra from worker threads like
//! pwiz's `SpectrumWorkerThreads`. File-backed lists use interior mutability
//! (`Mutex`) for their readers and caches.

use crate::model::error::{Error, Result};
use crate::model::id;
use crate::model::lexical::LexicalCast;
use crate::model::msdata::{
    Chromatogram, ChromatogramIdentity, ChromatogramPtr, DataProcessing, DataProcessingPtr,
    DetailLevel, IndexList, Spectrum, SpectrumIdentity, SpectrumPtr,
};
use rawbridge_cv::{CVID, MS_negative_scan};
use std::any::Any;
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Per-list "warn once" bookkeeping. pwiz: `ListBase`.
#[derive(Default)]
pub struct ListBase {
    warn_msg_hashes: Mutex<HashSet<u64>>,
}

impl ListBase {
    /// Hash of a warning message. pwiz: `ListBase::hash`.
    pub fn hash(msg: &str) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        msg.hash(&mut h);
        h.finish()
    }

    /// Prints `msg` to stderr the first time it is seen by this list. pwiz: `ListBase::warn_once`.
    pub fn warn_once(&self, msg: &str) {
        if self.insert_hash(Self::hash(msg)) {
            crate::warning::warn(msg);
        }
    }

    /// Records a hash; true iff it was new.
    pub fn insert_hash(&self, h: u64) -> bool {
        self.warn_msg_hashes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(h)
    }
}

impl Clone for ListBase {
    fn clone(&self) -> Self {
        ListBase {
            warn_msg_hashes: Mutex::new(
                self.warn_msg_hashes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
        }
    }
}

impl fmt::Debug for ListBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ListBase")
    }
}

/// Downcasting support for spectrum lists (replaces pwiz `dynamic_cast`).
pub trait AsAnySpectrumList {
    /// `&dyn Any` view of the concrete list.
    fn as_any(&self) -> &dyn Any;
    /// `&mut dyn Any` view of the concrete list.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: SpectrumList + 'static> AsAnySpectrumList for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Interface for accessing spectra, in memory or backed by a file.
///
/// pwiz counterpart: `pwiz::msdata::SpectrumList`. Required: [`size`](Self::size),
/// [`spectrum_identity`](Self::spectrum_identity), [`spectrum`](Self::spectrum).
pub trait SpectrumList: AsAnySpectrumList + Send + Sync {
    /// Number of spectra. pwiz: `size()`.
    fn size(&self) -> usize;

    /// Identity of spectrum `index`. pwiz: `spectrumIdentity(index)`.
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity>;

    /// [`spectrum_identity`](Self::spectrum_identity) by value, for a caller that goes through the
    /// whole list. A list that makes identities when they are asked for has to keep the ones it
    /// gives a reference to, over 1 GB for 12 million spectra; such a list, and a decorator that
    /// passes on the identities of its inner list, overrides this to keep none. Not in pwiz.
    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.spectrum_identity(index).cloned()
    }

    /// Spectrum `index`; binary data is guaranteed only if `get_binary_data`.
    /// pwiz: `spectrum(size_t index, bool getBinaryData)`.
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr>;

    /// Returns the [`SpectrumListWrapper`] this list is built on, if it is a
    /// pwiz-style decorator. Enables the wrapper default semantics.
    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        None
    }

    /// True iff empty and without data processing. pwiz: `empty()` (wrappers: `size() == 0`).
    fn empty(&self) -> bool {
        match self.wrapper() {
            Some(_) => self.size() == 0,
            None => self.size() == 0 && self.data_processing_ptr().is_none(),
        }
    }

    /// Index of the spectrum with native ID `id`, or `size()` if absent. pwiz: `find(id)`.
    fn find(&self, id: &str) -> usize {
        match self.wrapper() {
            Some(w) if self.size() == w.inner.size() => w.inner.find(id),
            _ => default_find(self, id),
        }
    }

    /// Finds an abbreviated id such as `1.1.123.2` (`size()` if absent). pwiz: `findAbbreviated`.
    fn find_abbreviated(&self, abbreviated_id: &str, delimiter: char) -> usize {
        match self.wrapper() {
            Some(w) if self.size() == w.inner.size() => {
                w.inner.find_abbreviated(abbreviated_id, delimiter)
            }
            _ => default_find_abbreviated(self, abbreviated_id, delimiter),
        }
    }

    /// Indexes whose native ID has `name=value`. pwiz: `findNameValue`.
    fn find_name_value(&self, name: &str, value: &str) -> Result<IndexList> {
        match self.wrapper() {
            Some(w) if self.size() == w.inner.size() => w.inner.find_name_value(name, value),
            _ => default_find_name_value(self, name, value),
        }
    }

    /// Indexes with the given spot ID. pwiz: `findSpotID`.
    fn find_spot_id(&self, spot_id: &str) -> IndexList {
        match self.wrapper() {
            Some(w) if self.size() == w.inner.size() => w.inner.find_spot_id(spot_id),
            _ => default_find_spot_id(self, spot_id),
        }
    }

    /// True iff both ids have the same set of keys. pwiz: `checkNativeIdMatch`.
    fn check_native_id_match(&self, first_id_in_list: &str, searched_id: &str) -> Result<bool> {
        let a: BTreeSet<String> = id::parse(first_id_in_list)?.into_keys().collect();
        let b: BTreeSet<String> = id::parse(searched_id)?.into_keys().collect();
        Ok(a == b)
    }

    /// Re-fetches a seed spectrum by its index. pwiz: `spectrum(const SpectrumPtr& seed, bool)`.
    fn spectrum_from_seed(&self, seed: &SpectrumPtr, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.spectrum(seed.identity.index, get_binary_data)
    }

    /// Spectrum at a detail level. Base lists return an empty spectrum for
    /// Instant/FastMetadata; wrappers call `spectrum(index, level == FullData)`.
    /// pwiz: `spectrum(size_t index, DetailLevel)`.
    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        match self.wrapper() {
            Some(_) => self.spectrum(index, detail_level == DetailLevel::FullData),
            None => default_spectrum_with_detail(self, index, detail_level),
        }
    }

    /// The MS level of the spectrum at `index` when the list knows it without reading the spectrum,
    /// for a list whose `DetailLevel::InstantMetadata` does read it. 0 for a spectrum that is not a
    /// mass spectrum (diode array), which pwiz writes without a level. `None` says nothing about
    /// the level. Not in pwiz.
    fn known_ms_level(&self, _index: usize) -> Option<i32> {
        None
    }

    /// Data processing applied by this list (may be `None`). pwiz: `dataProcessingPtr()`.
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.wrapper().map(|w| w.dp.clone())
    }

    /// Issues a warning once per list instance. pwiz: `warn_once`. Lists that do
    /// not embed a [`ListBase`] print every time.
    fn warn_once(&self, msg: &str) {
        match self.wrapper() {
            Some(w) => w.list_base.warn_once(msg),
            None => crate::warning::warn(msg),
        }
    }

    /// Told by a writer once it has written spectrum `index`, for a list that counts them. A writer
    /// that leaves a spectrum out does not call it. Not in pwiz.
    fn written(&self, _index: usize) {}

    /// Lowest detail level at which `predicate` accepts a spectrum (`None` =
    /// indeterminate, try the next spectrum). pwiz: `min_level_accepted`.
    fn min_level_accepted(
        &self,
        predicate: &dyn Fn(&Spectrum) -> Option<bool>,
    ) -> Result<DetailLevel> {
        default_min_level_accepted(self, predicate)
    }

    /// True if calibration spectra (e.g. Waters lockmass) are being skipped.
    /// pwiz: `calibrationSpectraAreOmitted()`.
    fn calibration_spectra_are_omitted(&self) -> bool {
        false
    }

    /// What a user should know before peaks are picked from these spectra by a filter, `None` for
    /// most lists. The `peakPicking` filter gives it as a warning, once.
    fn peak_picking_note(&self) -> Option<String> {
        self.wrapper()?.inner.peak_picking_note()
    }

    /// pwiz `SpectrumListWrapper::benefitsFromWorkerThreads()` (defined here for all lists;
    /// non-wrappers default to false).
    fn benefits_from_worker_threads(&self) -> bool {
        match self.wrapper() {
            Some(w) => w.inner_benefits_from_worker_threads(),
            None => false,
        }
    }

    /// Consecutive spectra a worker thread reads at once ([`crate::model::workers`]). More than 1
    /// is for lists of very many small spectra, where handing over each costs more than reading it.
    /// Speed and memory only, never content or order.
    fn read_ahead_batch(&self) -> usize {
        self.wrapper().map_or(1, |w| w.inner.read_ahead_batch())
    }

    /// Ion-mobility interface, if implemented (replaces `dynamic_cast<SpectrumListIonMobilityBase*>`).
    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        None
    }
}

/// Shared spectrum list. pwiz: `SpectrumListPtr`.
pub type SpectrumListPtr = Arc<dyn SpectrumList>;

impl dyn SpectrumList {
    /// Downcast to a concrete list type (pwiz `dynamic_cast`).
    pub fn downcast_ref<T: SpectrumList + 'static>(&self) -> Option<&T> {
        self.as_any().downcast_ref::<T>()
    }
}

impl fmt::Debug for dyn SpectrumList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpectrumList(size={})", self.size())
    }
}

/// pwiz base `SpectrumList::find`: linear search of the identities.
pub fn default_find<L: SpectrumList + ?Sized>(list: &L, id: &str) -> usize {
    let size = list.size();
    (0..size)
        .find(|&i| list.spectrum_identity(i).is_ok_and(|s| s.id == id))
        .unwrap_or(size)
}

/// pwiz base `SpectrumList::findAbbreviated`.
///
/// Splits `abbreviated_id` on `delimiter`, then (from the last spectrum
/// backwards, so files with mixed id formats still match) rebuilds a full id
/// using the key names of a spectrum's id and calls `find`. pwiz indexes past
/// the end of the key list when a format mismatch is not at index 0; missing
/// keys are treated as empty here.
pub fn default_find_abbreviated<L: SpectrumList + ?Sized>(
    list: &L,
    abbreviated_id: &str,
    delimiter: char,
) -> usize {
    let abbreviated: Vec<&str> = abbreviated_id.split(delimiter).collect();
    let size = list.size();
    if list.empty() {
        return size;
    }
    for s in (0..size).rev() {
        let Ok(identity) = list.spectrum_identity(s) else {
            continue;
        };
        let actual: Vec<&str> = identity.id.split([' ', '=']).collect();
        if actual.len() != abbreviated.len() * 2 && s == 0 {
            return size;
        }
        let key = |i: usize| actual.get(2 * i).copied().unwrap_or("");
        let mut full = format!("{}={}", key(0), abbreviated[0]);
        for (i, a) in abbreviated.iter().enumerate().skip(1) {
            full.push(' ');
            full.push_str(key(i));
            full.push('=');
            full.push_str(a);
        }
        let result = list.find(&full);
        if result < size || s == 0 {
            return result;
        }
    }
    size
}

/// pwiz base `SpectrumList::findNameValue` (errors if an id is not `name=value` pairs).
pub fn default_find_name_value<L: SpectrumList + ?Sized>(
    list: &L,
    name: &str,
    value: &str,
) -> Result<IndexList> {
    let mut result = IndexList::new();
    for i in 0..list.size() {
        if id::value(&list.spectrum_identity(i)?.id, name)? == value {
            result.push(i);
        }
    }
    Ok(result)
}

/// pwiz base `SpectrumList::findSpotID`.
pub fn default_find_spot_id<L: SpectrumList + ?Sized>(list: &L, spot_id: &str) -> IndexList {
    (0..list.size())
        .filter(|&i| {
            list.spectrum_identity(i)
                .is_ok_and(|s| s.spot_id == spot_id)
        })
        .collect()
}

/// pwiz base `SpectrumList::spectrum(index, DetailLevel)`: an empty spectrum
/// for Instant/FastMetadata, otherwise `spectrum(index, level == FullData)`.
pub fn default_spectrum_with_detail<L: SpectrumList + ?Sized>(
    list: &L,
    index: usize,
    detail_level: DetailLevel,
) -> Result<SpectrumPtr> {
    if detail_level == DetailLevel::FastMetadata || detail_level == DetailLevel::InstantMetadata {
        return Ok(Arc::new(Spectrum::default()));
    }
    list.spectrum(index, detail_level == DetailLevel::FullData)
}

/// pwiz base `SpectrumList::min_level_accepted` (tribool predicate as `Option<bool>`).
pub fn default_min_level_accepted<L: SpectrumList + ?Sized>(
    list: &L,
    predicate: &dyn Fn(&Spectrum) -> Option<bool>,
) -> Result<DetailLevel> {
    const LEVELS: [DetailLevel; 4] = [
        DetailLevel::InstantMetadata,
        DetailLevel::FastMetadata,
        DetailLevel::FullMetadata,
        DetailLevel::FullData,
    ];
    let mut result = 0usize;
    for i in 0..list.size() {
        loop {
            let s = list.spectrum_with_detail(i, LEVELS[result])?;
            let accepted = predicate(&s);
            if accepted == Some(true) {
                return Ok(LEVELS[result]);
            }
            if accepted == Some(false) && result < 3 {
                result += 1;
            } else if accepted.is_none() {
                break;
            }
            if result >= 3 {
                break;
            }
        }
    }
    Err(Error::runtime(
        "[SpectrumList::min_level_accepted] no spectrum satisfied the given predicate at any DetailLevel",
    ))
}

/// Simple writable in-memory spectrum list; returns its internal pointers.
/// pwiz: `SpectrumListSimple`.
#[derive(Clone, Debug, Default)]
pub struct SpectrumListSimple {
    /// pwiz `spectra`.
    pub spectra: Vec<SpectrumPtr>,
    /// pwiz `dp`.
    pub dp: Option<DataProcessingPtr>,
}

impl SpectrumList for SpectrumListSimple {
    fn size(&self) -> usize {
        self.spectra.len()
    }
    fn empty(&self) -> bool {
        self.spectra.is_empty() && self.dp.is_none()
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.spectra.get(index).map(|s| &s.identity).ok_or_else(|| {
            Error::runtime("[MSData::SpectrumListSimple::spectrum()] Invalid index.")
        })
    }
    fn spectrum(&self, index: usize, _get_binary_data: bool) -> Result<SpectrumPtr> {
        self.spectra.get(index).cloned().ok_or_else(|| {
            Error::runtime("[MSData::SpectrumListSimple::spectrum()] Invalid index.")
        })
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
    fn warn_once(&self, _msg: &str) {}
}

/// Shared [`SpectrumListSimple`]. pwiz: `SpectrumListSimplePtr`.
pub type SpectrumListSimplePtr = Arc<SpectrumListSimple>;

/// Common state for base (non-wrapper) spectrum lists: data processing and
/// warn-once set. pwiz: `SpectrumListBase`. Embed it and forward
/// `data_processing_ptr`/`warn_once` to it.
#[derive(Clone, Debug, Default)]
pub struct SpectrumListBase {
    /// pwiz `dp_`.
    pub dp: Option<DataProcessingPtr>,
    /// pwiz `impl_`.
    pub list_base: ListBase,
}

impl SpectrumListBase {
    /// pwiz `SpectrumListBase::dataProcessingPtr()`.
    pub fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }

    /// pwiz `setDataProcessingPtr`.
    pub fn set_data_processing_ptr(&mut self, dp: Option<DataProcessingPtr>) {
        self.dp = dp;
    }

    /// pwiz `SpectrumListBase::warn_once`.
    pub fn warn_once(&self, msg: &str) {
        self.list_base.warn_once(msg);
    }

    /// When `find` failed, retries scan/index id swaps and warns once about id
    /// format mismatches. pwiz: `SpectrumListBase::checkNativeIdFindResult`.
    pub fn check_native_id_find_result<L: SpectrumList + ?Sized>(
        &self,
        list: &L,
        result: usize,
        id: &str,
    ) -> usize {
        let size = list.size();
        if result < size || size == 0 {
            return result;
        }
        if id.is_empty() {
            return size;
        }
        let attempt = || -> Result<usize> {
            let first_id = list.spectrum_identity(0)?.id.clone();
            if first_id.starts_with("scan=") && id.starts_with("index=") {
                let n = i32::lexical_cast(&id::value(id, "index")?)?;
                return Ok(list.find(&format!("scan={}", n + 1)));
            } else if first_id.starts_with("index=") && id.starts_with("scan=") {
                let n = i32::lexical_cast(&id::value(id, "scan")?)?;
                return Ok(list.find(&format!("index={}", n - 1)));
            } else if !self
                .list_base
                .insert_hash(ListBase::hash("spectrum id mismatch"))
            {
                return Ok(size);
            }
            if !list.check_native_id_match(&first_id, id)? {
                self.warn_once(&format!(
                    "[SpectrumList::find] mismatch between spectrum id format of the file ({first_id}) and the looked-up id ({id})"
                ));
            }
            Ok(size)
        };
        attempt().unwrap_or_else(|e| {
            self.warn_once(&format!(
                "[SpectrumList::find] error checking for spectrum id conformance: {}",
                e.what()
            ));
            size
        })
    }
}

/// Spectrum lists with ion-mobility support. pwiz: `SpectrumListIonMobilityBase`.
pub trait SpectrumListIonMobility: SpectrumList {
    /// pwiz `hasIonMobility()`.
    fn has_ion_mobility(&self) -> bool;
    /// True if IM data is returned in 3-array format. pwiz `hasCombinedIonMobility()`.
    fn has_combined_ion_mobility(&self) -> bool;
    /// pwiz `canConvertIonMobilityAndCCS()`.
    fn can_convert_ion_mobility_and_ccs(&self) -> bool;
    /// pwiz `ionMobilityToCCS(ionMobility, mz, charge)`.
    fn ion_mobility_to_ccs(&self, ion_mobility: f64, mz: f64, charge: i32) -> f64;
    /// pwiz `ccsToIonMobility(ccs, mz, charge)`.
    fn ccs_to_ion_mobility(&self, ccs: f64, mz: f64, charge: i32) -> f64;
}

/// Pass-through base for spectrum-list decorators. pwiz: `SpectrumListWrapper`.
///
/// Holds the inner list and this wrapper's own copy of the inner data
/// processing (or a new `pwiz_Spectrum_Processing`), which filters extend
/// with their processing method via [`dp_mut`](Self::dp_mut).
#[derive(Clone)]
pub struct SpectrumListWrapper {
    /// pwiz `inner_`.
    pub inner: SpectrumListPtr,
    /// pwiz `dp_`.
    pub dp: DataProcessingPtr,
    /// pwiz `impl_` (warn-once set).
    pub list_base: ListBase,
}

impl SpectrumListWrapper {
    /// pwiz `SpectrumListWrapper(inner)`.
    pub fn new(inner: SpectrumListPtr) -> Self {
        let dp = match inner.data_processing_ptr() {
            Some(d) => (*d).clone(),
            None => DataProcessing::new("pwiz_Spectrum_Processing"),
        };
        SpectrumListWrapper {
            inner,
            dp: Arc::new(dp),
            list_base: ListBase::default(),
        }
    }

    /// pwiz `inner()`.
    pub fn inner(&self) -> &SpectrumListPtr {
        &self.inner
    }

    /// Innermost non-wrapper list. pwiz: `innermost()`.
    pub fn innermost(&self) -> SpectrumListPtr {
        let mut current = self.inner.clone();
        loop {
            let next = match current.wrapper() {
                Some(w) => w.inner.clone(),
                None => return current,
            };
            current = next;
        }
    }

    /// Mutable access to the wrapper's data processing (copy-on-write).
    pub fn dp_mut(&mut self) -> &mut DataProcessing {
        Arc::make_mut(&mut self.dp)
    }

    /// pwiz `innerBenefitsFromWorkerThreads()`: asks the inner list only if it is a wrapper.
    pub fn inner_benefits_from_worker_threads(&self) -> bool {
        self.inner.wrapper().is_some() && self.inner.benefits_from_worker_threads()
    }
}

impl fmt::Debug for SpectrumListWrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpectrumListWrapper")
            .field("inner", &self.inner)
            .field("dp", &self.dp)
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Chromatograms
// ---------------------------------------------------------------------------

/// Downcasting support for chromatogram lists.
pub trait AsAnyChromatogramList {
    /// `&dyn Any` view of the concrete list.
    fn as_any(&self) -> &dyn Any;
    /// `&mut dyn Any` view of the concrete list.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: ChromatogramList + 'static> AsAnyChromatogramList for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Interface for accessing chromatograms. pwiz: `pwiz::msdata::ChromatogramList`.
pub trait ChromatogramList: AsAnyChromatogramList + Send + Sync {
    /// Number of chromatograms. pwiz: `size()`.
    fn size(&self) -> usize;

    /// Identity of chromatogram `index`. pwiz: `chromatogramIdentity(index)`.
    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity>;

    /// Chromatogram `index`. pwiz: `chromatogram(size_t index, bool getBinaryData)`.
    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr>;

    /// Returns the [`ChromatogramListWrapper`] for decorators (enables wrapper semantics).
    fn wrapper(&self) -> Option<&ChromatogramListWrapper> {
        None
    }

    /// pwiz `empty()` (wrappers: `inner->empty()`).
    fn empty(&self) -> bool {
        match self.wrapper() {
            Some(w) => w.inner.empty(),
            None => self.size() == 0 && self.data_processing_ptr().is_none(),
        }
    }

    /// Index of `id` or `size()`. pwiz: `find(id)` (wrappers: `inner->find(id)`).
    fn find(&self, id: &str) -> usize {
        match self.wrapper() {
            Some(w) => w.inner.find(id),
            None => {
                let size = self.size();
                (0..size)
                    .find(|&i| self.chromatogram_identity(i).is_ok_and(|c| c.id == id))
                    .unwrap_or(size)
            }
        }
    }

    /// pwiz `chromatogram(index, DetailLevel)`: empty chromatogram for
    /// Instant/FastMetadata, otherwise `chromatogram(index, level == FullData)`.
    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        if detail_level == DetailLevel::FastMetadata || detail_level == DetailLevel::InstantMetadata
        {
            return Ok(Arc::new(Chromatogram::default()));
        }
        self.chromatogram(index, detail_level == DetailLevel::FullData)
    }

    /// pwiz `dataProcessingPtr()`.
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.wrapper().map(|w| w.dp.clone())
    }

    /// pwiz `warn_once`.
    fn warn_once(&self, msg: &str) {
        match self.wrapper() {
            Some(w) => w.list_base.warn_once(msg),
            None => crate::warning::warn(msg),
        }
    }
}

/// Shared chromatogram list. pwiz: `ChromatogramListPtr`.
pub type ChromatogramListPtr = Arc<dyn ChromatogramList>;

impl dyn ChromatogramList {
    /// Downcast to a concrete list type (pwiz `dynamic_cast`).
    pub fn downcast_ref<T: ChromatogramList + 'static>(&self) -> Option<&T> {
        self.as_any().downcast_ref::<T>()
    }
}

impl fmt::Debug for dyn ChromatogramList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChromatogramList(size={})", self.size())
    }
}

/// Simple writable in-memory chromatogram list. pwiz: `ChromatogramListSimple`.
#[derive(Clone, Debug, Default)]
pub struct ChromatogramListSimple {
    /// pwiz `chromatograms`.
    pub chromatograms: Vec<ChromatogramPtr>,
    /// pwiz `dp`.
    pub dp: Option<DataProcessingPtr>,
}

impl ChromatogramList for ChromatogramListSimple {
    fn size(&self) -> usize {
        self.chromatograms.len()
    }
    fn empty(&self) -> bool {
        self.chromatograms.is_empty() && self.dp.is_none()
    }
    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.chromatograms
            .get(index)
            .map(|c| &c.identity)
            .ok_or_else(|| {
                Error::runtime("[MSData::ChromatogramListSimple::chromatogram()] Invalid index.")
            })
    }
    fn chromatogram(&self, index: usize, _get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.chromatograms.get(index).cloned().ok_or_else(|| {
            Error::runtime("[MSData::ChromatogramListSimple::chromatogram()] Invalid index.")
        })
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
    fn warn_once(&self, _msg: &str) {}
}

/// Shared [`ChromatogramListSimple`]. pwiz: `ChromatogramListSimplePtr`.
pub type ChromatogramListSimplePtr = Arc<ChromatogramListSimple>;

/// Common state for base chromatogram lists. pwiz: `ChromatogramListBase`.
#[derive(Clone, Debug, Default)]
pub struct ChromatogramListBase {
    /// pwiz `dp_`.
    pub dp: Option<DataProcessingPtr>,
    /// pwiz `impl_`.
    pub list_base: ListBase,
}

impl ChromatogramListBase {
    /// pwiz `dataProcessingPtr()`.
    pub fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }

    /// pwiz `setDataProcessingPtr`.
    pub fn set_data_processing_ptr(&mut self, dp: Option<DataProcessingPtr>) {
        self.dp = dp;
    }

    /// pwiz `warn_once`.
    pub fn warn_once(&self, msg: &str) {
        self.list_base.warn_once(msg);
    }

    /// `"- "` for negative scans, else `""`. pwiz: `polarityStringForFilter`.
    pub fn polarity_string_for_filter(polarity_type: CVID) -> &'static str {
        if polarity_type == MS_negative_scan {
            "- "
        } else {
            ""
        }
    }
}

/// Pass-through base for chromatogram-list decorators.
/// pwiz: `pwiz::analysis::ChromatogramListWrapper`.
#[derive(Clone)]
pub struct ChromatogramListWrapper {
    /// pwiz `inner_`.
    pub inner: ChromatogramListPtr,
    /// pwiz `dp_` (copy of the inner's, or `pwiz_Chromatogram_Processing`).
    pub dp: DataProcessingPtr,
    /// Warn-once set.
    pub list_base: ListBase,
}

impl ChromatogramListWrapper {
    /// pwiz `ChromatogramListWrapper(inner)`.
    pub fn new(inner: ChromatogramListPtr) -> Self {
        let dp = match inner.data_processing_ptr() {
            Some(d) => (*d).clone(),
            None => DataProcessing::new("pwiz_Chromatogram_Processing"),
        };
        ChromatogramListWrapper {
            inner,
            dp: Arc::new(dp),
            list_base: ListBase::default(),
        }
    }

    /// Mutable access to the wrapper's data processing (copy-on-write).
    pub fn dp_mut(&mut self) -> &mut DataProcessing {
        Arc::make_mut(&mut self.dp)
    }

    /// pwiz `accept(inner)`: wrappers accept any list by default.
    pub fn accept(_inner: &ChromatogramListPtr) -> bool {
        true
    }
}

impl fmt::Debug for ChromatogramListWrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChromatogramListWrapper")
            .field("inner", &self.inner)
            .field("dp", &self.dp)
            .finish()
    }
}
