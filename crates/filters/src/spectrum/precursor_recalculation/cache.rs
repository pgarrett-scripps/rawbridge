// Ported from ProteoWizard pwiz/analysis/passive/MSDataCache.cpp and the instrument
// analyzer scan of SpectrumList_PrecursorRecalculator.cpp / SpectrumList_PrecursorRefine.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! Random access to `SpectrumInfo` of the inner list (pwiz `MSDataCache`),
//! shared by `precursorRecalculation` and `precursorRefine`.
//!
//! pwiz keeps one `SpectrumInfo` per index and the binary data of the
//! `binaryDataCacheSize` most recently used spectra. The same policy is kept
//! here; it only affects how often the inner list is read, never the values.

use rawbridge_msdata::model::{
    CVID, CVID_Unknown, ComponentType, MS_mass_analyzer_type, MSData, MZIntensityPair,
    SpectrumInfo, SpectrumListPtr,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The analyzer type both filters work on, found the pwiz way: every analyzer
/// component of every instrument configuration is visited in order, and the
/// type sticks once it is one of `accepted`.
pub(crate) fn target_mass_analyzer_type(msd: &MSData, accepted: &[CVID]) -> CVID {
    let mut target = CVID_Unknown;
    for ic in &msd.instrument_configuration_ptrs {
        for component in ic.component_list.iter() {
            if component.type_ == ComponentType::Analyzer && !accepted.contains(&target) {
                target = component.params.cv_param_child(MS_mass_analyzer_type).cvid;
            }
        }
    }
    target
}

/// One cached spectrum: its `SpectrumInfo` without `data`, and `data`
/// separately so callers can hold it cheaply.
#[derive(Clone)]
pub(crate) struct CachedInfo {
    pub info: Arc<SpectrumInfo>,
    pub data: Arc<Vec<MZIntensityPair>>,
}

struct Slot {
    /// `None` = pwiz `info.index == (size_t)-1` (never read).
    info: Option<Arc<SpectrumInfo>>,
    data: Arc<Vec<MZIntensityPair>>,
}

struct State {
    slots: Vec<Slot>,
    /// Most recently used first (pwiz `MRU`).
    mru: VecDeque<usize>,
}

/// pwiz `MSDataCache` opened on the inner spectrum list.
pub(crate) struct MsDataCache {
    inner: SpectrumListPtr,
    binary_data_cache_size: usize,
    state: Mutex<State>,
}

impl MsDataCache {
    /// pwiz `MSDataCache(Config(cacheSize))` + `open(msd)`.
    pub(crate) fn new(inner: SpectrumListPtr, binary_data_cache_size: usize) -> Self {
        let n = inner.size();
        let slots = (0..n)
            .map(|_| Slot {
                info: None,
                data: Arc::new(Vec::new()),
            })
            .collect();
        MsDataCache {
            inner,
            binary_data_cache_size,
            state: Mutex::new(State {
                slots,
                mru: VecDeque::new(),
            }),
        }
    }

    /// pwiz `MSDataCache::spectrumInfo(index, getBinaryData)`.
    pub(crate) fn spectrum_info(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<CachedInfo> {
        let mut state = self.state.lock().expect("MSDataCache lock");
        if state.slots.len() != self.inner.size() {
            return Err(rawbridge_msdata::model::Error::runtime(
                "[MSDataCache::spectrumInfo()] Usage error.",
            ));
        }
        let slot = &state.slots[index];
        if slot.info.is_none() || (get_binary_data && slot.data.is_empty()) {
            let spectrum = self.inner.spectrum(index, get_binary_data)?;
            crate::peak_filter::require_mz_order("precursor m/z refinement", &spectrum)?;
            let mut info = SpectrumInfo::default();
            info.update(&spectrum, get_binary_data)?;
            let data = std::mem::take(&mut info.data);
            let has_data = !data.is_empty();
            state.slots[index] = Slot {
                info: Some(Arc::new(info)),
                data: Arc::new(data),
            };
            // updateMRU
            if self.binary_data_cache_size > 0 && has_data {
                if let Some(pos) = state.mru.iter().position(|&i| i == index) {
                    state.mru.remove(pos);
                }
                state.mru.push_front(index);
                if state.mru.len() > self.binary_data_cache_size
                    && let Some(lru) = state.mru.pop_back()
                {
                    state.slots[lru].data = Arc::new(Vec::new());
                }
            }
        }
        let slot = &state.slots[index];
        Ok(CachedInfo {
            info: slot.info.clone().expect("filled above"),
            data: slot.data.clone(),
        })
    }
}
