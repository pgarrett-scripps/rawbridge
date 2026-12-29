// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp (filterCreator_mzWindow)
// and pwiz/analysis/spectrum_processing/SpectrumList_MZWindow.hpp/.cpp (with pwiz/utility/misc/sort_together.hpp)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `mzWindow [mzLow,mzHigh]`: keep the data points whose m/z is in the closed
//! range. pwiz: `SpectrumList_MZWindow`.
//!
//! As in pwiz: the arrays are first co-sorted by m/z (MSVC `std::sort` on an
//! index permutation, so ties keep the oracle's order); the new spectrum holds
//! the m/z array first, then every other array of the m/z array's length in
//! its original order; arrays of any other length are dropped; the new arrays
//! keep only their params (no array-level data processing); no processing
//! method is recorded; metadata-only requests pass through untouched.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::{
    BinaryDataArray, SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper,
    SpectrumPtr,
};
use std::sync::Arc;

/// pwiz `SpectrumList_MZWindow`.
pub struct SpectrumListMzWindow {
    base: SpectrumListWrapper,
    mz_low: f64,
    mz_high: f64,
}

impl SpectrumListMzWindow {
    /// pwiz constructor.
    pub fn new(original: SpectrumListPtr, mz_low: f64, mz_high: f64) -> Self {
        SpectrumListMzWindow {
            base: SpectrumListWrapper::new(original),
            mz_low,
            mz_high,
        }
    }
}

impl SpectrumList for SpectrumListMzWindow {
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
        let spectrum = self.base.inner.spectrum(index, get_binary_data)?;
        if !get_binary_data {
            return Ok(spectrum);
        }

        // pwiz dereferences getMZArray() unchecked; fail closed instead
        let mz_bda = spectrum.get_mz_array().ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MZWindow] spectrum has no m/z array",
            )
        })?;
        let mz = &mz_bda.data;
        let equal_length = |bda: &&rawbridge_msdata::model::BinaryDataArrayPtr| {
            !Arc::ptr_eq(bda, &mz_bda) && bda.data.len() == mz.len()
        };

        // sort_together(mz, equalLengthArrays): std::sort of an index permutation
        let mut indices: Vec<usize> = (0..mz.len()).collect();
        msvc_sort(&mut indices, &mut |a, b| mz[*a] < mz[*b]);
        let sorted_mz: Vec<f64> = indices.iter().map(|&i| mz[i]).collect();

        let begin = sorted_mz.partition_point(|&v| v < self.mz_low);
        let end = sorted_mz.partition_point(|&v| v <= self.mz_high);
        if end < begin {
            // pwiz resizes to (end - begin) as size_t, which wraps; fail closed
            return Err(rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumList_MZWindow] empty m/z range [{},{}] with data points between its bounds",
                self.mz_low, self.mz_high
            )));
        }

        let mut new_spectrum = (*spectrum).clone();
        new_spectrum.binary_data_array_ptrs.clear();
        let new_mz = BinaryDataArray {
            params: mz_bda.params.clone(),
            data: sorted_mz[begin..end].to_vec(),
            ..Default::default()
        };
        new_spectrum.default_array_length = new_mz.data.len();
        new_spectrum.binary_data_array_ptrs.push(Arc::new(new_mz));

        for bda in spectrum.binary_data_array_ptrs.iter().filter(equal_length) {
            let new_bda = BinaryDataArray {
                params: bda.params.clone(),
                data: indices[begin..end].iter().map(|&i| bda.data[i]).collect(),
                ..Default::default()
            };
            new_spectrum.binary_data_array_ptrs.push(Arc::new(new_bda));
        }
        Ok(Arc::new(new_spectrum))
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

/// pwiz `filterCreator_mzWindow`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let (mut mz_low, mut mz_high) = (0.0, 0.0);
    let (mut open, mut comma, mut close) = (0u8, 0u8, 0u8);
    IStream::new(arg)
        .read_char(&mut open)
        .read_f64(&mut mz_low)
        .read_char(&mut comma)
        .read_f64(&mut mz_high)
        .read_char(&mut close);

    if open != b'[' || comma != b',' || close != b']' {
        return Err(FilterError::user(
            "mzWindow filter expected an mzrange formatted something like \"[123.4,567.8]\"",
        ));
    }

    Ok(Arc::new(SpectrumListMzWindow::new(inner, mz_low, mz_high)))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "mzWindow",
    usage: "<mzrange>",
    details: "keeps mz/intensity pairs whose m/z values fall within the specified range.\n  <mzrange> is formatted as [mzLow,mzHigh].  For example, in msconvert to retain data in the m/z range 100.1 to 307.5, use --filter \"mzWindow [100.1,307.5]\" .",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz SpectrumList_MZWindowTest.cpp and SpectrumListFactoryTest.cpp
    // (testWrapMZWindow) at ed8dc8a; the remaining cases are ours.
    use super::*;
    use crate::factory::wrap;
    use crate::tests::{edit_tiny_spectrum, tiny};
    use rawbridge_msdata::model::*;

    /// pwiz `createSpectrumList`: 10 spectra with data (i+j, 1000+j), j < 5.
    fn create_spectrum_list() -> SpectrumListPtr {
        let mut sl = SpectrumListSimple::default();
        for i in 0..10 {
            let mut s = Spectrum::default();
            s.identity.index = i;
            s.identity.id = format!("scan={}", 100 + i);
            let data: Vec<MZIntensityPair> = (0..5)
                .map(|j| MZIntensityPair {
                    mz: (i + j) as f64,
                    intensity: (1000 + j) as f64,
                })
                .collect();
            s.set_mz_intensity_pairs(&data, MS_number_of_detector_counts);
            sl.spectra.push(Arc::new(s));
        }
        Arc::new(sl)
    }

    fn size_of(sl: &dyn SpectrumList, index: usize) -> usize {
        let s = sl.spectrum(index, true).unwrap();
        let mut data = Vec::new();
        s.get_mz_intensity_pairs(&mut data).unwrap();
        data.len()
    }

    #[test]
    fn mz_window_test() {
        let sl = create_spectrum_list();
        for i in 0..sl.size() {
            assert_eq!(size_of(&*sl, i), 5);
        }
        let window = SpectrumListMzWindow::new(sl.clone(), 4.20, 6.66);
        assert_eq!(window.size(), sl.size());
        let expected = [0, 1, 2, 2, 2, 2, 1, 0, 0, 0];
        for (i, &n) in expected.iter().enumerate() {
            assert_eq!(size_of(&window, i), n, "spectrum {i}");
        }
    }

    #[test]
    fn wrap_mz_window() {
        let mut msd = tiny();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert!(sl.size() > 2);
        assert_eq!(size_of(&*sl, 0), 15);
        wrap(&mut msd, "mzWindow [9.5,15]").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(size_of(&*sl, 0), 5);
        assert_eq!(size_of(&*sl, 1), 3);
    }

    #[test]
    fn bounds_are_inclusive_and_no_processing_method() {
        let mut msd = tiny();
        let dp_before = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap()
            .processing_methods
            .len();
        wrap(&mut msd, "mzWindow [ 2 , 6 ]").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let s = sl.spectrum(1, true).unwrap();
        assert_eq!(s.get_mz_array().unwrap().data, vec![2.0, 4.0, 6.0]);
        assert_eq!(
            s.get_intensity_array().unwrap().data,
            vec![18.0, 16.0, 14.0]
        );
        assert_eq!(s.default_array_length, 3);
        assert!(s.binary_data_array_ptrs[0].data_processing_ptr.is_none());
        assert_eq!(
            sl.data_processing_ptr().unwrap().processing_methods.len(),
            dp_before
        );
        // metadata-only requests are untouched
        assert_eq!(sl.spectrum(1, false).unwrap().default_array_length, 10);
    }

    #[test]
    fn unsorted_arrays_are_cosorted_and_odd_lengths_dropped() {
        let mut msd = tiny();
        edit_tiny_spectrum(&mut msd, 0, |s| {
            let mut a = (*s.binary_data_array_ptrs[0]).clone();
            a.data.reverse();
            s.binary_data_array_ptrs[0] = Arc::new(a);
            let mut short = BinaryDataArray::default();
            short.set(MS_time_array, "", CVID_Unknown);
            short.data = vec![1.0];
            s.binary_data_array_ptrs.insert(0, Arc::new(short));
        });
        wrap(&mut msd, "mzWindow [0,2]").unwrap();
        let s = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .spectrum(0, true)
            .unwrap();
        assert_eq!(s.binary_data_array_ptrs.len(), 2);
        assert_eq!(s.get_mz_array().unwrap().data, vec![0.0, 1.0, 2.0]);
        // m/z was reversed, so intensity 1,2,3 now pairs with m/z 0,1,2
        assert_eq!(s.get_intensity_array().unwrap().data, vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn bad_ranges() {
        let msg = "mzWindow filter expected an mzrange formatted something like \"[123.4,567.8]\"";
        for arg in [
            "mzWindow",
            "mzWindow 1,2",
            "mzWindow [1;2]",
            "mzWindow [1,2",
            "mzWindow [a,2]",
        ] {
            let mut msd = tiny();
            assert_eq!(
                wrap(&mut msd, arg).unwrap_err(),
                FilterError::user(msg),
                "{arg}"
            );
        }
        // inverted range with data points between the bounds fails closed at read time
        let mut msd = tiny();
        wrap(&mut msd, "mzWindow [10,5]").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert!(sl.spectrum(0, true).is_err());
        // inverted range with nothing between the bounds is just empty
        let mut msd = tiny();
        wrap(&mut msd, "mzWindow [5.6,5.4]").unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(size_of(&*sl, 0), 0);
    }
}
