// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_Sorter.hpp/.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! A custom-sorted spectrum list. pwiz: `SpectrumList_Sorter`.
//!
//! The unstable mode (pwiz's default, used by `sortByScanTime`) runs a port of
//! MSVC's `std::sort` ([`crate::msvc_sort`]), so spectra with equal keys come
//! out in the same order as from the Windows oracle. The stable mode
//! (`std::stable_sort`) is a stable merge sort; any stable sort gives the same order.
//!
//! One deliberate difference from pwiz, invisible in output: pwiz calls
//! `less(Spectrum, Spectrum)` inside the sort, fetching both spectra on every
//! comparison. Here a predicate reduces each spectrum to a
//! [`SorterPredicate::Key`] once (one fetch per spectrum) and the same
//! comparisons run on the keys.

use crate::error::{FilterError, Result};
use crate::msvc_sort::msvc_sort;
use crate::spectrum_list_filter::{Tribool, next_level};
use rawbridge_msdata::model::{
    DetailLevel, Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper,
    SpectrumPtr,
};
use std::sync::Arc;

/// Sort predicate. pwiz: `SpectrumList_Sorter::Predicate`.
pub trait SorterPredicate {
    /// What [`less`](Self::less) compares.
    type Key;

    /// `lhs < rhs` from identities alone; `None` asks for spectra.
    /// pwiz: `less(const SpectrumIdentity&, const SpectrumIdentity&)` (default indeterminate).
    fn less_identity(&self, lhs: &SpectrumIdentity, rhs: &SpectrumIdentity) -> Tribool {
        let _ = (lhs, rhs);
        None
    }

    /// Reduces a spectrum to the data `less` needs.
    fn key(&self, spectrum: &Spectrum) -> Result<Self::Key>;

    /// `lhs < rhs`; `None` = needs a more detailed spectrum.
    /// pwiz: `less(const Spectrum&, const Spectrum&)`.
    fn less(&self, lhs: &Self::Key, rhs: &Self::Key) -> Tribool;
}

/// Spectrum list sorted by a [`SorterPredicate`]. pwiz: `SpectrumList_Sorter`.
pub struct SpectrumListSorter {
    base: SpectrumListWrapper,
    spectrum_identities: Vec<SpectrumIdentity>,
    index_map: Vec<usize>,
}

/// Stable merge sort of `v` with a `less` that may not be a strict weak order
/// (never panics).
fn stable_sort_by_less<T: Copy>(v: &mut [T], less: &mut dyn FnMut(T, T) -> bool) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let mut buf = v.to_vec();
    let mut width = 1;
    while width < n {
        let mut start = 0;
        while start < n {
            let mid = (start + width).min(n);
            let end = (start + 2 * width).min(n);
            let (mut i, mut j, mut k) = (start, mid, start);
            while i < mid && j < end {
                if less(v[j], v[i]) {
                    buf[k] = v[j];
                    j += 1;
                } else {
                    buf[k] = v[i];
                    i += 1;
                }
                k += 1;
            }
            buf[k..k + (mid - i)].copy_from_slice(&v[i..mid]);
            k += mid - i;
            buf[k..k + (end - j)].copy_from_slice(&v[j..end]);
            start = end;
        }
        v.copy_from_slice(&buf);
        width *= 2;
    }
}

impl SpectrumListSorter {
    /// Sorts `original` by `predicate`; `stable` selects `std::stable_sort`
    /// over `std::sort`. pwiz: `SpectrumList_Sorter(inner, predicate, stable)`.
    pub fn new<P: SorterPredicate>(
        original: SpectrumListPtr,
        predicate: &P,
        stable: bool,
    ) -> Result<Self> {
        let sort = |v: &mut [usize], less: &mut dyn FnMut(usize, usize) -> bool| {
            if stable {
                stable_sort_by_less(v, less);
            } else {
                msvc_sort(v, &mut |a: &usize, b: &usize| less(*a, *b));
            }
        };
        let base = SpectrumListWrapper::new(original.clone());
        let n = original.size();
        let mut index_map: Vec<usize> = (0..n).collect();

        if n >= 2 {
            // determine the minimum detail level needed using the first two spectra
            let id0 = original.spectrum_identity(0)?.clone();
            let id1 = original.spectrum_identity(1)?.clone();
            if predicate.less_identity(&id0, &id1).is_none() {
                let mut detail_level = DetailLevel::InstantMetadata;
                loop {
                    let s0 = original.spectrum_with_detail(0, detail_level)?;
                    let s1 = original.spectrum_with_detail(1, detail_level)?;
                    if predicate
                        .less(&predicate.key(&s0)?, &predicate.key(&s1)?)
                        .is_some()
                    {
                        break;
                    }
                    if detail_level == DetailLevel::FullData {
                        return Err(FilterError::runtime(
                            "[SortPredicate::ctor] indeterminate result at full detail level",
                        ));
                    }
                    detail_level = next_level(detail_level);
                }
                let keys = (0..n)
                    .map(|i| predicate.key(&*original.spectrum_with_detail(i, detail_level)?))
                    .collect::<Result<Vec<_>>>()?;
                sort(&mut index_map, &mut |a, b| {
                    predicate.less(&keys[a], &keys[b]) == Some(true)
                });
            } else {
                let ids = (0..n)
                    .map(|i| Ok(original.spectrum_identity(i)?.clone()))
                    .collect::<Result<Vec<_>>>()?;
                sort(&mut index_map, &mut |a, b| {
                    predicate.less_identity(&ids[a], &ids[b]) == Some(true)
                });
            }
        }

        let mut spectrum_identities = Vec::with_capacity(n);
        for (i, &orig) in index_map.iter().enumerate() {
            let mut id = original.spectrum_identity(orig)?.clone();
            id.index = i;
            spectrum_identities.push(id);
        }
        Ok(SpectrumListSorter {
            base,
            spectrum_identities,
            index_map,
        })
    }
}

impl SpectrumList for SpectrumListSorter {
    fn size(&self) -> usize {
        self.index_map.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.spectrum_identities.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[SpectrumList_Sorter] index {index} out of range"
            ))
        })
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let original_index = *self.index_map.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::OutOfRange(format!(
                "[SpectrumList_Sorter] index {index} out of range"
            ))
        })?;
        let original = self.base.inner.spectrum(original_index, get_binary_data)?;
        let mut new_spectrum = (*original).clone();
        new_spectrum.identity.index = index;
        Ok(Arc::new(new_spectrum))
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_sort_is_stable_and_total() {
        let keys = [3, 1, 2, 1, 3, 0, 2];
        let mut v: Vec<usize> = (0..keys.len()).collect();
        stable_sort_by_less(&mut v, &mut |a, b| keys[a] < keys[b]);
        assert_eq!(v, vec![5, 1, 3, 2, 6, 0, 4]);
        // a non-order (always false) leaves the input order
        let mut v: Vec<usize> = (0..9).collect();
        stable_sort_by_less(&mut v, &mut |_, _| false);
        assert_eq!(v, (0..9).collect::<Vec<_>>());
    }

    // Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_SorterTest.cpp at
    // ed8dc8a (Apache-2.0). See NOTICE.

    use crate::spectrum_list_filter::test_support::ids;
    use crate::tests::tiny;
    use rawbridge_msdata::model::MS_ms_level;

    /// `DefaultArrayLengthSorter`: (id is empty, default array length).
    struct DefaultArrayLengthSorter;

    impl SorterPredicate for DefaultArrayLengthSorter {
        type Key = (bool, usize);
        fn key(&self, s: &Spectrum) -> Result<Self::Key> {
            Ok((s.identity.id.is_empty(), s.default_array_length))
        }
        fn less(&self, lhs: &Self::Key, rhs: &Self::Key) -> Tribool {
            (!lhs.0).then_some(lhs.1 < rhs.1)
        }
    }

    /// `MSLevelSorter`.
    struct MsLevelSorter;

    impl SorterPredicate for MsLevelSorter {
        type Key = Option<i32>;
        fn key(&self, s: &Spectrum) -> Result<Self::Key> {
            let p = s.cv_param(MS_ms_level);
            if p.empty() {
                return Ok(None);
            }
            Ok(Some(p.value_as::<i32>()?))
        }
        fn less(&self, lhs: &Self::Key, rhs: &Self::Key) -> Tribool {
            Some((*lhs)? < (*rhs)?)
        }
    }

    /// Every identity and spectrum carries its position in the sorted list, and the two agree.
    fn assert_reindexed(sl: &dyn SpectrumList) {
        for i in 0..sl.size() {
            let id = sl.spectrum_identity(i).unwrap();
            let s = sl.spectrum(i, false).unwrap();
            assert_eq!((id.index, s.identity.index), (i, i));
            assert_eq!(id.id, s.identity.id);
        }
    }

    fn assert_ascending_array_length(sl: &dyn SpectrumList) {
        let lengths: Vec<usize> = (0..sl.size())
            .map(|i| sl.spectrum(i, false).unwrap().default_array_length)
            .collect();
        assert!(lengths.is_sorted(), "{lengths:?}");
    }

    #[test]
    fn sorter_test() {
        const SAMPLE: &str = "sample=1 period=1 cycle=23 experiment=1";
        let original = tiny().run.spectrum_list_ptr.unwrap();
        let by_length =
            SpectrumListSorter::new(original.clone(), &DefaultArrayLengthSorter, false).unwrap();
        let unstable = SpectrumListSorter::new(original.clone(), &MsLevelSorter, false).unwrap();
        let stable: SpectrumListPtr =
            Arc::new(SpectrumListSorter::new(original.clone(), &MsLevelSorter, true).unwrap());
        let silly =
            SpectrumListSorter::new(stable.clone(), &DefaultArrayLengthSorter, false).unwrap();
        for sl in [&by_length as &dyn SpectrumList, &unstable, &*stable, &silly] {
            assert_eq!(sl.size(), original.size());
            assert_reindexed(sl);
        }

        // the original list is unmodified
        assert_eq!(
            ids(&*original),
            ["scan=19", "scan=20", "scan=21", "scan=22", SAMPLE]
        );
        assert_reindexed(&*original);

        // default array length, ascending (scan=19 and scan=22 are interchangeable)
        assert_eq!(ids(&by_length)[..2], ["scan=21", "scan=20"]);
        assert_ascending_array_length(&by_length);

        // MS level, unstable: the MS1 spectra come first in any order
        let mut ms1 = ids(&unstable)[..3].to_vec();
        ms1.sort();
        assert_eq!(ms1, [SAMPLE, "scan=19", "scan=21"]);
        assert_eq!(ids(&unstable)[3], "scan=20");

        // MS level, stable: equal levels keep their order
        assert_eq!(
            ids(&*stable),
            ["scan=19", "scan=21", SAMPLE, "scan=20", "scan=22"]
        );

        // nested
        assert_eq!(ids(&silly)[..2], ["scan=21", "scan=20"]);
        assert_ascending_array_length(&silly);
    }
}
