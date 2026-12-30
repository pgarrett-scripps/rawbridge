//! A transparent spectrum list that records [`RunStats`] of the spectra the writer pulls and writes.

use crate::report::stats::{RunStats, SpectrumSummary};
use rawbridge_msdata::model::{
    DataProcessingPtr, DetailLevel, IndexList, Result, Spectrum, SpectrumIdentity, SpectrumList,
    SpectrumListIonMobility, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

const UNSEEN: u8 = 0;
const METADATA: u8 = 1;
const BINARY: u8 = 2;

/// Shared accumulator: per-index state (each spectrum counts once, however often the writer
/// asks for it) and the running statistics.
#[derive(Debug, Default)]
pub struct Collector {
    /// Per-index state, read without the lock so repeated fetches cost one atomic load.
    seen: Vec<AtomicU8>,
    inner: Mutex<CollectorState>,
}

#[derive(Debug, Default)]
struct CollectorState {
    /// States of indexes past the size given at construction.
    extra: Vec<u8>,
    /// Spectra pulled and not (yet) written.
    pulled: BTreeMap<usize, SpectrumSummary>,
    stats: RunStats,
}

impl Collector {
    /// A collector for a list of `size` spectra.
    pub fn new(size: usize) -> Arc<Self> {
        Arc::new(Collector {
            seen: (0..size).map(|_| AtomicU8::new(UNSEEN)).collect(),
            inner: Mutex::new(CollectorState::default()),
        })
    }

    /// Records spectrum `index` (fetched with or without binary data).
    pub fn observe(&self, index: usize, spectrum: &Spectrum, with_binary: bool) {
        let skip = |state: u8| state == BINARY || (state == METADATA && !with_binary);
        if let Some(a) = self.seen.get(index)
            && skip(a.load(Ordering::Relaxed))
        {
            return;
        }
        let summary = SpectrumSummary::of(spectrum, with_binary);
        let new_state = if with_binary { BINARY } else { METADATA };
        let mut st = self.lock();
        // the state is re-read under the lock, so concurrent fetches count once
        let old = match self.seen.get(index) {
            Some(a) => a.load(Ordering::Relaxed),
            None => {
                let k = index - self.seen.len();
                if k >= st.extra.len() {
                    st.extra.resize(k + 1, UNSEEN);
                }
                st.extra[k]
            }
        };
        match old {
            UNSEEN => {}
            METADATA if with_binary => {}
            _ => return,
        }
        st.pulled.insert(index, summary);
        match self.seen.get(index) {
            Some(a) => a.store(new_state, Ordering::Relaxed),
            None => st.extra[index - self.seen.len()] = new_state,
        }
    }

    /// Counts spectrum `index` as written. Writers go in index order, so what is still there of
    /// the spectra before it was left out of the file.
    pub fn written(&self, index: usize) {
        let mut st = self.lock();
        let later = st.pulled.split_off(&index);
        st.pulled = later;
        if let Some(summary) = st.pulled.remove(&index) {
            st.stats.add_spectrum(&summary);
        }
    }

    /// The statistics of the spectra written so far.
    pub fn stats(&self) -> RunStats {
        self.lock().stats.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CollectorState> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Delegates every [`SpectrumList`] method to `inner` and records each spectrum returned by
/// [`SpectrumList::spectrum`] in its [`Collector`]. It is installed after filters as the
/// outermost list, right before the writer runs, so the writer sees exactly the same spectra,
/// identities and data processing.
pub struct StatsSpectrumList {
    inner: SpectrumListPtr,
    collector: Arc<Collector>,
}

impl StatsSpectrumList {
    /// Wraps `inner`; statistics go to the returned collector.
    pub fn wrap(inner: SpectrumListPtr) -> (SpectrumListPtr, Arc<Collector>) {
        let collector = Collector::new(inner.size());
        let list = StatsSpectrumList {
            inner,
            collector: collector.clone(),
        };
        (Arc::new(list), collector)
    }
}

impl SpectrumList for StatsSpectrumList {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.inner.make_spectrum_identity(index)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        let s = self.inner.spectrum(index, get_binary_data)?;
        self.collector.observe(index, &s, get_binary_data);
        Ok(s)
    }
    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        self.inner.wrapper()
    }
    fn empty(&self) -> bool {
        self.inner.empty()
    }
    fn find(&self, id: &str) -> usize {
        self.inner.find(id)
    }
    fn find_abbreviated(&self, abbreviated_id: &str, delimiter: char) -> usize {
        self.inner.find_abbreviated(abbreviated_id, delimiter)
    }
    fn find_name_value(&self, name: &str, value: &str) -> Result<IndexList> {
        self.inner.find_name_value(name, value)
    }
    fn find_spot_id(&self, spot_id: &str) -> IndexList {
        self.inner.find_spot_id(spot_id)
    }
    fn check_native_id_match(&self, first_id_in_list: &str, searched_id: &str) -> Result<bool> {
        self.inner
            .check_native_id_match(first_id_in_list, searched_id)
    }
    fn spectrum_from_seed(&self, seed: &SpectrumPtr, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.inner.spectrum_from_seed(seed, get_binary_data)
    }
    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.inner.spectrum_with_detail(index, detail_level)
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.inner.data_processing_ptr()
    }
    fn warn_once(&self, msg: &str) {
        self.inner.warn_once(msg)
    }
    fn written(&self, index: usize) {
        self.collector.written(index);
        self.inner.written(index);
    }
    fn min_level_accepted(
        &self,
        predicate: &dyn Fn(&Spectrum) -> Option<bool>,
    ) -> Result<DetailLevel> {
        self.inner.min_level_accepted(predicate)
    }
    fn peak_picking_note(&self) -> Option<String> {
        self.inner.peak_picking_note()
    }
    fn calibration_spectra_are_omitted(&self) -> bool {
        self.inner.calibration_spectra_are_omitted()
    }
    fn benefits_from_worker_threads(&self) -> bool {
        self.inner.benefits_from_worker_threads()
    }
    fn read_ahead_batch(&self) -> usize {
        self.inner.read_ahead_batch()
    }
    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        self.inner.as_ion_mobility()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_msdata::model::{CVParam, MS_ms_level, SpectrumListSimple};

    fn list(n: usize) -> SpectrumListPtr {
        let mut l = SpectrumListSimple::default();
        for i in 0..n {
            let mut s = Spectrum::default();
            s.identity.index = i;
            s.identity.id = format!("scan={}", i + 1);
            s.params
                .cv_params
                .push(CVParam::with_value(MS_ms_level, 1 + (i % 2) as i32));
            l.spectra.push(Arc::new(s));
        }
        Arc::new(l)
    }

    #[test]
    fn counts_each_spectrum_once_and_delegates() {
        let inner = list(3);
        let (wrapped, collector) = StatsSpectrumList::wrap(inner.clone());
        assert_eq!(wrapped.size(), 3);
        assert_eq!(wrapped.find("scan=2"), inner.find("scan=2"));
        assert_eq!(wrapped.spectrum_identity(1).unwrap().id, "scan=2");
        // probe without binary, then the writer loop, then a repeat
        wrapped.spectrum(0, false).unwrap();
        for i in 0..3 {
            wrapped.spectrum(i, true).unwrap();
        }
        assert_eq!(collector.stats().spectra, 0);
        for i in 0..3 {
            wrapped.written(i);
        }
        wrapped.spectrum(2, true).unwrap();
        let st = collector.stats();
        assert_eq!(st.spectra, 3);
        assert_eq!(st.spectra_without_binary, 0);
        assert_eq!(st.by_ms_level.get(&1), Some(&2));
        assert_eq!(st.by_ms_level.get(&2), Some(&1));
    }

    #[test]
    fn metadata_only_fetch_is_counted() {
        let (wrapped, collector) = StatsSpectrumList::wrap(list(2));
        wrapped.spectrum(0, false).unwrap();
        wrapped.spectrum(1, false).unwrap();
        wrapped.spectrum(1, false).unwrap();
        wrapped.written(1);
        let st = collector.stats();
        assert_eq!(st.spectra, 1);
        assert_eq!(st.spectra_without_binary, 1);
    }
}
