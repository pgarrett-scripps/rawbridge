// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_MetadataFixer.hpp/.cpp and
// SpectrumListFactory.cpp (filterCreator_metadataFixer) at ed8dc8a (Apache-2.0). See NOTICE.

//! `metadataFixer`: recompute base peak, TIC and observed m/z range from the
//! binary data. Adds no processing method (pwiz: "metadata fixing isn't really
//! worth a processingMethod").

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use rawbridge_msdata::model::lexical::CvParamValue;
use rawbridge_msdata::model::{
    CVID, MS_TIC, MS_base_peak_intensity, MS_base_peak_m_z, MS_highest_observed_m_z,
    MS_lowest_observed_m_z, MS_m_z, MS_number_of_detector_counts, ParamContainer, SpectrumIdentity,
    SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr,
};
use std::sync::Arc;

/// Peak metadata computed from the arrays. pwiz: `SpectrumList_MetadataFixer::PeakMetadata`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeakMetadata {
    /// Base peak intensity.
    pub base_peak_y: f64,
    /// Base peak m/z.
    pub base_peak_x: f64,
    /// Total ion current.
    pub total_y: f64,
    /// Lowest m/z with non-zero intensity.
    pub lowest_x: f64,
    /// Highest m/z with non-zero intensity.
    pub highest_x: f64,
}

/// pwiz `almost_equal(a, b)` with multiplier 1.
fn almost_equal(a: f64, b: f64) -> bool {
    let scale = if a == 0.0 { 1.0 } else { a };
    ((a - b) / scale).abs() < f64::EPSILON
}

/// pwiz `calculatePeakMetadata`: zero-intensity points are skipped.
pub fn calculate_peak_metadata(x_array: &[f64], y_array: &[f64]) -> PeakMetadata {
    let mut result = PeakMetadata::default();
    if x_array.is_empty() {
        return result;
    }
    result.base_peak_x = -1.0;
    result.base_peak_y = -1.0;
    result.lowest_x = f64::MAX;
    result.highest_x = f64::MIN_POSITIVE; // numeric_limits<double>::min()
    for (&x, &y) in x_array.iter().zip(y_array) {
        if almost_equal(y, 0.0) {
            continue;
        }
        if x > result.highest_x {
            result.highest_x = x;
        }
        if x < result.lowest_x {
            result.lowest_x = x;
        }
        result.total_y += y;
        if result.base_peak_y < y {
            result.base_peak_y = y;
            result.base_peak_x = x;
        }
    }
    result
}

/// pwiz anonymous `replaceCvParam`: a cvParam equal to `CVParam(cvid)` (no
/// value, no units) gets the value as `lexical_cast<string>`; otherwise
/// `set(cvid, value, unit)`.
fn replace_cv_param(pc: &mut ParamContainer, cvid: CVID, value: f64, unit: CVID) {
    if let Some(p) = pc.cv_params.iter_mut().find(|p| **p == cvid) {
        p.value = value.cv_param_value_string();
    } else {
        pc.set(cvid, value, unit);
    }
}

/// pwiz `SpectrumList_MetadataFixer`.
pub struct SpectrumListMetadataFixer {
    base: SpectrumListWrapper,
}

impl SpectrumListMetadataFixer {
    /// pwiz constructor.
    pub fn new(inner: SpectrumListPtr) -> Self {
        SpectrumListMetadataFixer {
            base: SpectrumListWrapper::new(inner),
        }
    }
}

impl SpectrumList for SpectrumListMetadataFixer {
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
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        // always get binary data
        let mut s = self.base.inner.spectrum(index, true)?;
        let (Some(mz), Some(intensity)) = (s.get_mz_array(), s.get_intensity_array()) else {
            return Ok(s);
        };
        let m = calculate_peak_metadata(&mz.data, &intensity.data);
        let spectrum = Arc::make_mut(&mut s);
        let pc = &mut spectrum.params;
        replace_cv_param(
            pc,
            MS_base_peak_intensity,
            m.base_peak_y,
            MS_number_of_detector_counts,
        );
        replace_cv_param(pc, MS_base_peak_m_z, m.base_peak_x, MS_m_z);
        replace_cv_param(pc, MS_lowest_observed_m_z, m.lowest_x, MS_m_z);
        replace_cv_param(pc, MS_highest_observed_m_z, m.highest_x, MS_m_z);
        replace_cv_param(pc, MS_TIC, m.total_y, MS_number_of_detector_counts);
        Ok(s)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, _arg: &str) -> Result<SpectrumListPtr> {
    Ok(Arc::new(SpectrumListMetadataFixer::new(inner)))
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "metadataFixer",
    usage: "",
    details: "This filter is used to add or replace a spectra's TIC/BPI metadata, usually after peakPicking where the change from profile to centroided data may make the TIC and BPI values inconsistent with the revised scan data.  The filter traverses the m/z intensity arrays to find the sum and max. For example, in msconvert it can be used as: --filter \"peakPicking true 1-\" --filter metadataFixer.  It can also be used without peak picking for some strange results. Certainly adding up all the samples of profile data to get the TIC is just wrong, but we do it anyway.",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/spectrum_processing/SpectrumList_MetadataFixerTest.cpp.
    use super::*;
    use rawbridge_msdata::model::*;

    fn parse(a: &str) -> Vec<f64> {
        a.split_whitespace().map(|t| t.parse().unwrap()).collect()
    }

    #[test]
    fn metadata_fixer() {
        let cases = [
            ("1 2 3 4 5", "10 20 30 40 50", 150.0, 50.0, 5.0),
            ("1 2 3 4 5", "50 40 30 20 10", 150.0, 50.0, 1.0),
            ("1 2 3 4 5", "10 20 30 20 10", 90.0, 30.0, 3.0),
            ("1", "10", 10.0, 10.0, 1.0),
        ];
        for (mzs, ints, tic, bpi, bpmz) in cases {
            let mut sl = SpectrumListSimple::default();
            // once with no metadata, once with existing metadata to be overwritten
            let mut s0 = Spectrum::default();
            let mut s1 = Spectrum::default();
            s1.set_value(MS_TIC, tic + 1.0);
            s1.set_value(MS_base_peak_intensity, bpi + 1.0);
            s1.set_value(MS_base_peak_m_z, bpmz + 1.0);
            for s in [&mut s0, &mut s1] {
                s.set_mz_intensity_arrays(&parse(mzs), &parse(ints), MS_number_of_detector_counts)
                    .unwrap();
            }
            sl.spectra.push(Arc::new(s0));
            sl.spectra.push(Arc::new(s1));
            let fixer = SpectrumListMetadataFixer::new(Arc::new(sl));
            for i in 0..2 {
                let f = fixer.spectrum(i, true).unwrap();
                assert_eq!(f.cv_param(MS_TIC).value_as::<f64>().unwrap(), tic);
                assert_eq!(
                    f.cv_param(MS_base_peak_intensity)
                        .value_as::<f64>()
                        .unwrap(),
                    bpi
                );
                assert_eq!(
                    f.cv_param(MS_base_peak_m_z).value_as::<f64>().unwrap(),
                    bpmz
                );
            }
        }
    }

    #[test]
    fn value_text_and_order() {
        let mut s = Spectrum::default();
        s.set_mz_intensity_arrays(
            &[100.5, 200.25, 300.0],
            &[0.0, 7.0, 3.0],
            MS_number_of_detector_counts,
        )
        .unwrap();
        let mut sl = SpectrumListSimple::default();
        sl.spectra.push(Arc::new(s));
        let f = SpectrumListMetadataFixer::new(Arc::new(sl))
            .spectrum(0, false)
            .unwrap();
        let got: Vec<(CVID, &str)> = f
            .cv_params
            .iter()
            .map(|p| (p.cvid, p.value.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (MS_base_peak_intensity, "7.0"),
                (MS_base_peak_m_z, "200.25"),
                (MS_lowest_observed_m_z, "200.25"),
                (MS_highest_observed_m_z, "300.0"),
                (MS_TIC, "10.0"),
            ]
        );
        assert_eq!(f.cv_param(MS_TIC).units, MS_number_of_detector_counts);
        // all-zero spectrum: pwiz's sentinel values
        let m = calculate_peak_metadata(&[1.0, 2.0], &[0.0, 0.0]);
        assert_eq!((m.base_peak_x, m.base_peak_y, m.total_y), (-1.0, -1.0, 0.0));
        assert_eq!((m.lowest_x, m.highest_x), (f64::MAX, f64::MIN_POSITIVE));
        assert_eq!(calculate_peak_metadata(&[], &[]), PeakMetadata::default());
    }
}
