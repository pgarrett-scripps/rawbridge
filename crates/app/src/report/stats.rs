//! Per-run spectrum statistics, accumulated from the spectra the writer pulls.

use rawbridge_msdata::model::cv::{cv_is_a, try_cv_term_info};
use rawbridge_msdata::model::{
    CVID, MS_centroid_spectrum, MS_ion_mobility_array, MS_ion_mobility_attribute, MS_ms_level,
    MS_profile_spectrum, MS_scan_start_time, Spectrum,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// A closed interval; `None` until the first value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Range(Option<(f64, f64)>);

impl Range {
    /// Widens the range to include `v` (NaN and infinities are ignored).
    pub fn add(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        self.0 = Some(match self.0 {
            None => (v, v),
            Some((lo, hi)) => (lo.min(v), hi.max(v)),
        });
    }

    /// Widens the range to include `other`.
    pub fn merge(&mut self, other: Range) {
        if let Some((lo, hi)) = other.0 {
            self.add(lo);
            self.add(hi);
        }
    }

    /// `(min, max)`, if any value was seen.
    pub fn get(&self) -> Option<(f64, f64)> {
        self.0
    }

    fn add_slice(&mut self, data: &[f64]) {
        // plain comparisons (NaN compares false and is skipped) vectorise
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &v in data {
            lo = if v < lo { v } else { lo };
            hi = if v > hi { v } else { hi };
        }
        if lo <= hi {
            self.add(lo);
            self.add(hi);
        }
    }
}

/// What one spectrum contributes. Computed outside any lock.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SpectrumSummary {
    /// MS level, `None` if the spectrum has none.
    pub ms_level: Option<i32>,
    /// Scan start time of the first scan, seconds.
    pub rt_seconds: Option<f64>,
    pub centroid: bool,
    pub profile: bool,
    /// m/z range of the first m/z array (empty without binary data).
    pub mz: Range,
    /// Ion mobility values: the first scan's ion mobility attribute and every ion mobility
    /// array.
    pub ion_mobility: Range,
    /// CV terms the ion mobility values came from.
    pub ion_mobility_terms: Vec<CVID>,
    /// Whether binary data was present when the spectrum was observed.
    pub has_binary: bool,
}

impl SpectrumSummary {
    /// Summarises `s`. `with_binary` is whether the list was asked for binary data.
    pub fn of(s: &Spectrum, with_binary: bool) -> Self {
        let mut out = SpectrumSummary {
            ms_level: s
                .params
                .cv_param_ref(MS_ms_level)
                .and_then(|p| p.value_as::<i32>().ok()),
            centroid: s.params.cv_param_ref(MS_centroid_spectrum).is_some(),
            profile: s.params.cv_param_ref(MS_profile_spectrum).is_some(),
            has_binary: with_binary,
            ..Default::default()
        };
        if let Some(scan) = s.scan_list.scans.first() {
            out.rt_seconds = scan
                .params
                .cv_param_ref(MS_scan_start_time)
                .and_then(|p| p.time_in_seconds().ok());
            if let Some(p) = scan.params.cv_param_child_ref(MS_ion_mobility_attribute)
                && let Ok(v) = p.value_as::<f64>()
            {
                out.ion_mobility.add(v);
                out.ion_mobility_terms.push(p.cvid);
            }
        }
        if with_binary {
            if let Some(mz) = s.get_mz_array() {
                out.mz.add_slice(&mz.data);
            }
            // m/z and intensity only: no ion mobility array to look for
            let arrays: &[_] = if s.binary_data_array_ptrs.len() > 2 {
                &s.binary_data_array_ptrs
            } else {
                &[]
            };
            for a in arrays {
                if let Some(p) = a
                    .params
                    .cv_params
                    .iter()
                    .find(|p| cv_is_a(p.cvid, MS_ion_mobility_array))
                {
                    out.ion_mobility.add_slice(&a.data);
                    if !out.ion_mobility_terms.contains(&p.cvid) {
                        out.ion_mobility_terms.push(p.cvid);
                    }
                }
            }
        }
        out
    }
}

/// Statistics over the spectra of one or more runs.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RunStats {
    /// Spectrum count per MS level (`0`: no MS level).
    pub by_ms_level: BTreeMap<i32, u64>,
    pub spectra: u64,
    /// Spectra observed only without binary data (m/z range does not cover them).
    pub spectra_without_binary: u64,
    pub chromatograms: u64,
    pub rt_seconds: Range,
    pub mz: Range,
    pub centroid: u64,
    pub profile: u64,
    pub ion_mobility: Range,
    pub ion_mobility_terms: Vec<CVID>,
}

impl RunStats {
    /// Counts a spectrum seen for the first time.
    pub fn add_spectrum(&mut self, s: &SpectrumSummary) {
        self.spectra += 1;
        *self.by_ms_level.entry(s.ms_level.unwrap_or(0)).or_default() += 1;
        if let Some(rt) = s.rt_seconds {
            self.rt_seconds.add(rt);
        }
        self.centroid += u64::from(s.centroid);
        self.profile += u64::from(s.profile);
        if !s.has_binary {
            self.spectra_without_binary += 1;
        }
        self.add_data(s);
    }

    /// Adds the binary-data part of a spectrum first seen without binary data.
    pub fn add_binary_later(&mut self, s: &SpectrumSummary) {
        self.spectra_without_binary = self.spectra_without_binary.saturating_sub(1);
        self.add_data(s);
    }

    fn add_data(&mut self, s: &SpectrumSummary) {
        self.mz.merge(s.mz);
        self.ion_mobility.merge(s.ion_mobility);
        for t in &s.ion_mobility_terms {
            if !self.ion_mobility_terms.contains(t) {
                self.ion_mobility_terms.push(*t);
            }
        }
    }

    /// Adds the statistics of another run.
    pub fn merge(&mut self, o: &RunStats) {
        for (k, v) in &o.by_ms_level {
            *self.by_ms_level.entry(*k).or_default() += v;
        }
        self.spectra += o.spectra;
        self.spectra_without_binary += o.spectra_without_binary;
        self.chromatograms += o.chromatograms;
        self.rt_seconds.merge(o.rt_seconds);
        self.mz.merge(o.mz);
        self.centroid += o.centroid;
        self.profile += o.profile;
        self.ion_mobility.merge(o.ion_mobility);
        for t in &o.ion_mobility_terms {
            if !self.ion_mobility_terms.contains(t) {
                self.ion_mobility_terms.push(*t);
            }
        }
    }

    /// The JSON form.
    pub fn to_json(&self) -> StatsJson {
        let range = |r: &Range| r.get().map(|(min, max)| RangeJson { min, max });
        StatsJson {
            spectra: SpectraJson {
                total: self.spectra,
                by_ms_level: self
                    .by_ms_level
                    .iter()
                    .map(|(k, v)| {
                        let key = if *k == 0 {
                            "unknown".to_string()
                        } else {
                            k.to_string()
                        };
                        (key, *v)
                    })
                    .collect(),
                centroid: self.centroid,
                profile: self.profile,
                without_binary_data: self.spectra_without_binary,
            },
            chromatograms: self.chromatograms,
            rt_seconds: range(&self.rt_seconds),
            mz: range(&self.mz),
            ion_mobility: IonMobilityJson {
                present: !self.ion_mobility_terms.is_empty(),
                terms: self
                    .ion_mobility_terms
                    .iter()
                    .map(|t| {
                        try_cv_term_info(*t)
                            .map(|i| i.name.to_string())
                            .unwrap_or_else(|| format!("{t:?}"))
                    })
                    .collect(),
                range: range(&self.ion_mobility),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[non_exhaustive]
pub struct RangeJson {
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[non_exhaustive]
pub struct SpectraJson {
    pub total: u64,
    pub by_ms_level: BTreeMap<String, u64>,
    pub centroid: u64,
    pub profile: u64,
    pub without_binary_data: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[non_exhaustive]
pub struct IonMobilityJson {
    pub present: bool,
    pub terms: Vec<String>,
    pub range: Option<RangeJson>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[non_exhaustive]
pub struct StatsJson {
    pub spectra: SpectraJson,
    pub chromatograms: u64,
    pub rt_seconds: Option<RangeJson>,
    pub mz: Option<RangeJson>,
    pub ion_mobility: IonMobilityJson,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_msdata::model::{
        BinaryDataArray, CVParam, MS_inverse_reduced_ion_mobility,
        MS_mean_inverse_reduced_ion_mobility_array, MS_number_of_detector_counts, Scan, UO_minute,
        UO_second,
    };
    use std::sync::Arc;

    fn spectrum(level: i32, rt: f64, rt_units: CVID, mz: &[f64], centroid: bool) -> Spectrum {
        let mut s = Spectrum::default();
        s.params
            .cv_params
            .push(CVParam::with_value(MS_ms_level, level));
        s.params.cv_params.push(CVParam::new(if centroid {
            MS_centroid_spectrum
        } else {
            MS_profile_spectrum
        }));
        let mut scan = Scan::default();
        scan.params
            .cv_params
            .push(CVParam::with_units(MS_scan_start_time, rt, rt_units));
        s.scan_list.scans.push(scan);
        let inten = vec![1.0; mz.len()];
        s.set_mz_intensity_arrays(mz, &inten, MS_number_of_detector_counts)
            .unwrap();
        s
    }

    #[test]
    fn range_ignores_nan_and_merges() {
        let mut r = Range::default();
        assert_eq!(r.get(), None);
        r.add(f64::NAN);
        assert_eq!(r.get(), None);
        r.add(3.0);
        r.add(1.0);
        let mut o = Range::default();
        o.add_slice(&[f64::NAN, 7.0, 2.0]);
        r.merge(o);
        assert_eq!(r.get(), Some((1.0, 7.0)));
        let mut empty = Range::default();
        empty.add_slice(&[]);
        assert_eq!(empty.get(), None);
    }

    #[test]
    fn summary_reads_level_rt_representation_and_mz() {
        let s = spectrum(2, 1.5, UO_minute, &[400.0, 150.5, 999.25], true);
        let sum = SpectrumSummary::of(&s, true);
        assert_eq!(sum.ms_level, Some(2));
        assert_eq!(sum.rt_seconds, Some(90.0));
        assert!(sum.centroid && !sum.profile);
        assert_eq!(sum.mz.get(), Some((150.5, 999.25)));
        assert!(sum.ion_mobility_terms.is_empty());

        let no_bin = SpectrumSummary::of(&s, false);
        assert_eq!(no_bin.mz.get(), None);
        assert!(!no_bin.has_binary);
    }

    #[test]
    fn run_stats_counts_by_level_and_merges() {
        let mut a = RunStats::default();
        a.add_spectrum(&SpectrumSummary::of(
            &spectrum(1, 10.0, UO_second, &[100.0, 200.0], false),
            true,
        ));
        a.add_spectrum(&SpectrumSummary::of(
            &spectrum(2, 12.0, UO_second, &[50.0], true),
            true,
        ));
        let mut b = RunStats::default();
        b.add_spectrum(&SpectrumSummary::of(
            &spectrum(2, 5.0, UO_second, &[300.0], true),
            false,
        ));
        b.chromatograms = 2;
        assert_eq!(b.spectra_without_binary, 1);
        b.add_binary_later(&SpectrumSummary::of(
            &spectrum(2, 5.0, UO_second, &[300.0], true),
            true,
        ));
        assert_eq!(b.spectra_without_binary, 0);
        a.merge(&b);
        assert_eq!(a.spectra, 3);
        assert_eq!(a.by_ms_level.get(&1), Some(&1));
        assert_eq!(a.by_ms_level.get(&2), Some(&2));
        assert_eq!(a.centroid, 2);
        assert_eq!(a.profile, 1);
        assert_eq!(a.chromatograms, 2);
        assert_eq!(a.rt_seconds.get(), Some((5.0, 12.0)));
        assert_eq!(a.mz.get(), Some((50.0, 300.0)));

        let j = a.to_json();
        assert_eq!(j.spectra.by_ms_level.get("2"), Some(&2));
        assert!(!j.ion_mobility.present);
        assert_eq!(j.ion_mobility.range, None);
        assert_eq!(
            j.mz,
            Some(RangeJson {
                min: 50.0,
                max: 300.0
            })
        );
    }

    #[test]
    fn missing_ms_level_is_unknown() {
        let mut st = RunStats::default();
        st.add_spectrum(&SpectrumSummary::of(&Spectrum::default(), true));
        assert_eq!(st.by_ms_level.get(&0), Some(&1));
        assert_eq!(st.to_json().spectra.by_ms_level.get("unknown"), Some(&1));
        assert_eq!(st.to_json().rt_seconds, None);
    }

    #[test]
    fn ion_mobility_from_scan_and_array() {
        let mut s = spectrum(1, 1.0, UO_second, &[100.0, 101.0], false);
        s.scan_list.scans[0]
            .params
            .cv_params
            .push(CVParam::with_value(MS_inverse_reduced_ion_mobility, 0.9));
        let mut arr = BinaryDataArray::default();
        arr.params
            .cv_params
            .push(CVParam::new(MS_mean_inverse_reduced_ion_mobility_array));
        arr.data = vec![0.7, 1.3];
        s.binary_data_array_ptrs.push(Arc::new(arr));
        let mut st = RunStats::default();
        st.add_spectrum(&SpectrumSummary::of(&s, true));
        let j = st.to_json();
        assert!(j.ion_mobility.present);
        assert_eq!(j.ion_mobility.range, Some(RangeJson { min: 0.7, max: 1.3 }));
        assert_eq!(
            j.ion_mobility.terms,
            vec![
                "inverse reduced ion mobility".to_string(),
                "mean inverse reduced ion mobility array".to_string()
            ]
        );
    }
}
