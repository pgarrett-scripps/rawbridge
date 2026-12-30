// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PeakFilter.hpp/.cpp
// (SpectrumList_PeakFilter) and pwiz/analysis/common/DataFilter.hpp (SpectrumDataFilter) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! Framework for filters that rewrite each spectrum's data points
//! (threshold, mzShift, MS2Denoise, MS2Deisotope, ETDFilter).
//! pwiz: `SpectrumList_PeakFilter` + `SpectrumDataFilter`.

use rawbridge_msdata::model::{
    DataProcessing, DetailLevel, MS_ion_mobility_array, ProcessingMethod, Spectrum,
    SpectrumIdentity, SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr,
};
use std::sync::Arc;

/// Per-spectrum data operation. pwiz: `SpectrumDataFilter`.
pub trait SpectrumDataFilter: Send + Sync {
    /// Applies the operation in place. pwiz: `operator()(const SpectrumPtr&)`.
    fn apply(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()>;

    /// Records the operation's cvParams/userParams in the processing method.
    /// pwiz: `describe(ProcessingMethod&)`.
    fn describe(&self, method: &mut ProcessingMethod);
}

/// Appends a processing method to a wrapper's copy of the data processing,
/// the way every pwiz processing filter does in its constructor:
/// `order` = current count, then `describe`, then `softwarePtr` = the first
/// method's software (if any).
pub fn append_processing_method(
    dp: &mut DataProcessing,
    describe: impl FnOnce(&mut ProcessingMethod),
) {
    let mut method = ProcessingMethod {
        order: dp.processing_methods.len() as i32,
        ..Default::default()
    };
    describe(&mut method);
    if let Some(first) = dp.processing_methods.first() {
        method.software_ptr = first.software_ptr.clone();
    }
    dp.processing_methods.push(method);
}

/// The largest fall in m/z between neighbours that is not taken for another order of the peaks:
/// Astral scans store neighbours out of order by up to 0.057 m/z (PRIDE PXD066701), and the Thermo
/// reader has the same limit.
const MAX_MZ_STEP_BACK: f64 = 1.0;

/// Refuses `spectrum` for a filter that searches the m/z values, when they are in another order.
/// The peaks of a combined ion mobility frame are in the order of the mobility scans; without an ion
/// mobility array, small steps back are left to the filter, as in pwiz.
pub(crate) fn require_mz_order(
    filter: &str,
    spectrum: &Spectrum,
) -> rawbridge_msdata::model::Result<()> {
    let combined = spectrum
        .binary_data_array_ptrs
        .iter()
        .any(|a| a.has_cv_param_child(MS_ion_mobility_array));
    let limit = if combined { 0.0 } else { MAX_MZ_STEP_BACK };
    match spectrum.get_mz_array() {
        Some(mz) if mz.data.windows(2).any(|w| w[0] - w[1] > limit) => {
            Err(rawbridge_msdata::model::Error::runtime(format!(
                "[{filter}] spectrum \"{}\": the peaks are not in m/z order, as in a combined ion mobility frame, and this filter needs that order. Use it without --combineIonMobilitySpectra, or put \"mzWindow [0,100000]\" before it, which sorts the peaks",
                spectrum.id()
            )))
        }
        _ => Ok(()),
    }
}

/// Positions of the arrays of `spectrum` that hold a further value for each peak (ion mobility,
/// quadrupole range, charge), next to m/z at `mz` and intensity at `intensity`.
pub(crate) fn other_peak_arrays(spectrum: &Spectrum, mz: usize, intensity: usize) -> Vec<usize> {
    let arrays = &spectrum.binary_data_array_ptrs;
    let n = arrays[mz].data.len();
    (0..arrays.len())
        .filter(|&i| i != mz && i != intensity && n > 0 && arrays[i].data.len() == n)
        .collect()
}

/// Leaves in `arrays` (from [`other_peak_arrays`]) only the values of the peaks `kept`, so that
/// each peak has its own. pwiz's filters leave these arrays as they were.
pub(crate) fn keep_peaks(spectrum: &mut Spectrum, arrays: &[usize], kept: &[usize]) {
    for &a in arrays {
        let array = Arc::make_mut(&mut spectrum.binary_data_array_ptrs[a]);
        array.data = kept.iter().map(|&i| array.data[i]).collect();
    }
}

/// Spectrum list applying a [`SpectrumDataFilter`] to every spectrum.
/// pwiz: `SpectrumList_PeakFilter`.
pub struct SpectrumListPeakFilter {
    base: SpectrumListWrapper,
    filter: Box<dyn SpectrumDataFilter>,
}

impl SpectrumListPeakFilter {
    /// pwiz `SpectrumList_PeakFilter(inner, filterFunctor)`: records the
    /// filter's processing method.
    pub fn new(inner: SpectrumListPtr, filter: Box<dyn SpectrumDataFilter>) -> Self {
        let mut base = SpectrumListWrapper::new(inner);
        append_processing_method(base.dp_mut(), |m| filter.describe(m));
        SpectrumListPeakFilter { base, filter }
    }
}

impl SpectrumList for SpectrumListPeakFilter {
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
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        // the effect of the peak filter on defaultArrayLength is unknown; 0 tells
        // other filters so; for full metadata the length must be known, so get data
        if detail_level < DetailLevel::FullMetadata {
            let mut s = self.base.inner.spectrum_with_detail(index, detail_level)?;
            Arc::make_mut(&mut s).default_array_length = 0;
            return Ok(s);
        }
        let mut s = self.base.inner.spectrum(index, true)?;
        // copy-on-write replaces pwiz's "copy if this is the first filter"
        let spectrum = Arc::make_mut(&mut s);
        self.filter.apply(spectrum)?;
        spectrum.data_processing_ptr = Some(self.base.dp.clone());
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_msdata::model::*;

    struct Halve;
    impl SpectrumDataFilter for Halve {
        fn apply(&self, s: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
            for a in &mut s.binary_data_array_ptrs {
                if a.has_cv_param(MS_intensity_array) {
                    Arc::make_mut(a).data.iter_mut().for_each(|v| *v /= 2.0);
                }
            }
            Ok(())
        }
        fn describe(&self, m: &mut ProcessingMethod) {
            m.set_cv(MS_data_filtering);
        }
    }

    #[test]
    fn records_method_and_filters() {
        let mut msd = MSData::new();
        examples::initialize_tiny(&mut msd);
        let inner = msd.run.spectrum_list_ptr.clone().unwrap();
        let before = inner.spectrum(0, true).unwrap();
        let methods_before = inner
            .data_processing_ptr()
            .unwrap()
            .processing_methods
            .len();
        let pf = SpectrumListPeakFilter::new(inner.clone(), Box::new(Halve));
        let dp = pf.data_processing_ptr().unwrap();
        assert_eq!(dp.processing_methods.len(), methods_before + 1);
        let m = dp.processing_methods.last().unwrap();
        assert_eq!(m.order as usize, methods_before);
        assert!(m.has_cv_param(MS_data_filtering));
        let after = pf.spectrum(0, true).unwrap();
        assert_eq!(
            after.get_intensity_array().unwrap().data[0],
            before.get_intensity_array().unwrap().data[0] / 2.0
        );
        // the inner list's stored spectrum is not modified
        assert_eq!(
            inner
                .spectrum(0, true)
                .unwrap()
                .get_intensity_array()
                .unwrap()
                .data,
            before.get_intensity_array().unwrap().data
        );
        assert!(Arc::ptr_eq(
            after.data_processing_ptr.as_ref().unwrap(),
            &pf.base.dp
        ));
        assert_eq!(
            pf.spectrum_with_detail(0, DetailLevel::FastMetadata)
                .unwrap()
                .default_array_length,
            0
        );
    }
}
