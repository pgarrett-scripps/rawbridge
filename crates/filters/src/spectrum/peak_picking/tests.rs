// Ported from ProteoWizard pwiz/analysis/common/LocalMaximumPeakDetectorTest.cpp,
// CwtPeakDetectorTest.cpp, ZeroSampleFillerTest.cpp and the peakPicking part of
// pwiz/analysis/spectrum_processing/SpectrumListFactoryTest.cpp (testWrap) at ed8dc8a
// (Apache-2.0). See NOTICE.

use super::*;
use crate::factory::wrap;
use crate::tests::{edit_tiny_spectrum, tiny};
use rawbridge_msdata::model::*;

fn parse_double_array(s: &str) -> Vec<f64> {
    s.split_whitespace()
        .map(|t| f64::lexical_cast(t).unwrap())
        .collect()
}

fn assert_close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b} (eps {eps})");
}

#[test]
fn local_maximum_peak_detector() {
    // LocalMaximumPeakDetectorTest.cpp
    let cases = [
        (
            3,
            "1 2 3 4 5 6 7 8 9",
            "0 1 0 1 2 3 0 0 4",
            "2 6 9",
            "1 3 4",
        ),
        (
            5,
            "1 2 3 4 5 6 7 8 9",
            "0 1 0 1 2 3 0 0 4",
            "2 6 9",
            "1 3 4",
        ),
        (7, "1 2 3 4 5 6 7 8 9", "0 1 0 1 2 3 0 0 4", "9", "4"),
    ];
    for (window, x, y, xp, yp) in cases {
        let (x, y) = (parse_double_array(x), parse_double_array(y));
        let (txp, typ) = (parse_double_array(xp), parse_double_array(yp));
        let d = LocalMaximumPeakDetector::new(window);
        let (mut xo, mut yo) = (Vec::new(), Vec::new());
        d.detect(&x, &y, &mut xo, &mut yo).unwrap();
        assert_eq!(xo.len(), txp.len(), "window {window}");
        for j in 0..xo.len() {
            assert_close(xo[j], txp[j], 1e-5);
            assert_close(yo[j], typ[j], 1e-5);
        }
    }
    let d = LocalMaximumPeakDetector::new(3);
    let e = d
        .detect(&[1.0, 2.0], &[1.0], &mut Vec::new(), &mut Vec::new())
        .unwrap_err();
    assert_eq!(
        e,
        "[LocalMaximumPeakDetector::detect()] x and y arrays must be the same size"
    );
}

#[test]
fn zero_sample_filler() {
    // ZeroSampleFillerTest.cpp (the small cases)
    let cases = [
        (
            1,
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
        ),
        (
            5,
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
            "16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34",
            "00 00 00 00 00 10 20 30 40 50 40 30 20 10 00 00 00 00 00",
        ),
        (
            2,
            "20 21 22 23 24       27 28 29 30",
            "00 10 20 10 00       00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28 29 30 31",
            "00 00 10 20 10 00 00 00 00 10 10 00 00",
        ),
        (
            2,
            "20 21 22 23 24    26 27 28 29",
            "00 10 20 10 00    00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28 29 30",
            "00 00 10 20 10 00 00 00 10 10 00 00",
        ),
        (
            2,
            "20 21 22 23 24 25 26 27",
            "00 10 20 10 00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28",
            "00 00 10 20 10 00 10 10 00 00",
        ),
        (
            2,
            "1.000001 1.000002 1.000003                   1000.001 1000.002 1000.003",
            "0        1        0                          0        1        0",
            "1.000000 1.000001 1.000002 1.000003 1.000004 1000.000 1000.001 1000.002 1000.003 1000.004",
            "0        0        1        0        0        0        0        1        0        0",
        ),
        (
            2,
            "1.000001 1.000002 1.0000035                    1000.00001 1000.00002 1000.000035",
            "0        1        0                            0          1          0",
            "1.000000 1.000001 1.000002 1.0000035 1.0000050 1000.000 1000.00001 1000.00002 1000.000035 1000.000050",
            "0        0        1        0         0         0        0          1          0           0",
        ),
    ];
    for (k, (n, x, y, xf, yf)) in cases.into_iter().enumerate() {
        let (x, y) = (parse_double_array(x), parse_double_array(y));
        let (txf, tyf) = (parse_double_array(xf), parse_double_array(yf));
        let (mut xo, mut yo) = (Vec::new(), Vec::new());
        zero_sample_filler::fill(&x, &y, &mut xo, &mut yo, n).unwrap();
        assert_eq!(xo.len(), txf.len(), "case {}", k + 1);
        assert_eq!(xo.len(), yo.len());
        for j in 0..xo.len() {
            assert_close(xo[j], txf[j], 1e-5);
            assert_close(yo[j], tyf[j], 1e-5);
        }
    }
}

/// Small deterministic generator (xorshift64*), so the test needs no crate.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A profile-like spectrum: islands of signal separated by runs of zeros or
/// by gaps in m/z, with sampling that drifts like TOF or Orbitrap data and
/// the odd irregular step, missing flank, single sample or edge island.
fn random_profile(rng: &mut Rng) -> (Vec<f64>, Vec<f64>) {
    let len = rng.below(60) as usize;
    let mut x = Vec::with_capacity(len);
    let mut y = Vec::with_capacity(len);
    let mut mz = 100.0 + rng.unit() * 900.0;
    let mut step = 1e-4 + rng.unit() * 0.02;
    let drift = (rng.unit() - 0.5) * 1e-4;
    for _ in 0..len {
        x.push(mz);
        let v = match rng.below(10) {
            0..=3 => 0.0,
            4 => -rng.unit(),
            _ => (rng.unit() * 1000.0).floor() * if rng.below(4) == 0 { 1e-3 } else { 1.0 },
        };
        y.push(v);
        step = (step * (1.0 + drift)).max(1e-6);
        mz += match rng.below(12) {
            0 => step * (2.0 + rng.below(5) as f64),
            1 => step * (0.5 + rng.unit()),
            2 => 1.0 + rng.unit() * 5.0,
            _ => step,
        };
    }
    (x, y)
}

#[test]
fn zero_sample_filler_matches_pwiz_form() {
    // The linear fill must give pwiz's quadratic insert-based output bit for bit.
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..200_000 {
        let (x, y) = random_profile(&mut rng);
        let zsc = rng.below(7) as usize;
        let (mut xa, mut ya) = (Vec::new(), Vec::new());
        let (mut xb, mut yb) = (Vec::new(), Vec::new());
        zero_sample_filler::fill(&x, &y, &mut xa, &mut ya, zsc).unwrap();
        zero_sample_filler::fill_quadratic(&x, &y, &mut xb, &mut yb, zsc).unwrap();
        let bits = |v: &[f64]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
        assert_eq!(
            bits(&xa),
            bits(&xb),
            "case {case} zsc {zsc} x {x:?} y {y:?}"
        );
        assert_eq!(
            bits(&ya),
            bits(&yb),
            "case {case} zsc {zsc} x {x:?} y {y:?}"
        );
    }
}

#[test]
fn zero_sample_filler_reuses_output_buffers() {
    // fill clears what the output vectors held before
    let (x, y) = (vec![1.0, 2.0, 3.0], vec![0.0, 5.0, 0.0]);
    let (mut xa, mut ya) = (vec![9.0; 4], vec![9.0; 4]);
    let (mut xb, mut yb) = (Vec::new(), Vec::new());
    zero_sample_filler::fill(&x, &y, &mut xa, &mut ya, 2).unwrap();
    zero_sample_filler::fill_quadratic(&x, &y, &mut xb, &mut yb, 2).unwrap();
    assert_eq!((xa, ya), (xb, yb));
}

#[test]
fn cwt_peak_detector() {
    // CwtPeakDetectorTest.cpp; data copied verbatim to cwt_test_data.txt
    let lines: Vec<&str> = include_str!("cwt_test_data.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect();
    assert_eq!(lines.len(), 40);
    for (case, c) in lines.chunks(4).enumerate() {
        let (x, y) = (parse_double_array(c[0]), parse_double_array(c[1]));
        let (txp, typ) = (parse_double_array(c[2]), parse_double_array(c[3]));
        assert_eq!(x.len(), y.len());
        assert_eq!(txp.len(), typ.len());
        let d = CwtPeakDetector::new(1.0, 0, 0.01, false);
        let (mut xo, mut yo) = (Vec::new(), Vec::new());
        d.detect(&x, &y, &mut xo, &mut yo).unwrap();
        assert_eq!(xo.len(), txp.len(), "case {case}: {xo:?}");
        for j in 0..xo.len() {
            assert_close(xo[j], txp[j], 1e-5);
            // the expected intensities are printed with 6 significant digits
            assert_close(yo[j], typ[j], 1e-5 + typ[j] * 1e-5);
        }
    }
}

#[test]
fn cwt_small_inputs_and_errors() {
    let d = CwtPeakDetector::new(1.0, 0, 0.1, false);
    let (mut xo, mut yo) = (Vec::new(), Vec::new());
    // two points or fewer: nothing
    d.detect(&[1.0, 2.0], &[1.0, 2.0], &mut xo, &mut yo)
        .unwrap();
    assert!(xo.is_empty());
    // identical m/z values are binned (here down to two points: nothing)
    d.detect(&[1.0, 1.0, 2.0], &[1.0, 2.0, 3.0], &mut xo, &mut yo)
        .unwrap();
    assert!(xo.is_empty());
    assert_eq!(
        d.detect(&[1.0, 2.0, 3.0], &[1.0], &mut xo, &mut yo)
            .unwrap_err(),
        "[CwtPeakDetector::detect()] x and y arrays must be the same size"
    );
    assert_eq!(
        d.detect(&[1.0, 20.0, 40.0], &[1.0, 2.0, 1.0], &mut xo, &mut yo)
            .unwrap_err(),
        "[CwtPeakDetector::getScales] m/z profile data seems to lack flanking zeros between peak profiles"
    );
}

#[test]
fn factory_wrap() {
    // SpectrumListFactoryTest.cpp testWrap (peakPicking part)
    let mut msd = tiny();
    wrap(&mut msd, "scanNumber [19,20]").unwrap();
    wrap(&mut msd, "'index [1,1]'").unwrap();
    assert_eq!(msd.all_data_processing_ptrs().len(), 2);
    assert_eq!(
        msd.all_data_processing_ptrs()[1].processing_methods.len(),
        1
    );

    wrap(&mut msd, "peakPicking true [1,6]").unwrap(); // backwards compatible syntax
    wrap(&mut msd, "peakPicking false").unwrap(); // backwards compatible syntax
    wrap(&mut msd, "peakPicking cwt msLevel=[1,6]").unwrap();
    wrap(&mut msd, "peakPicking cwt snr=1.2 msLevel=2-").unwrap();
    wrap(&mut msd, "peakPicking cwt peakSpace=0.05").unwrap();

    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let peak_data = sl
        .spectrum(0, false)
        .unwrap()
        .get_mz_array()
        .unwrap()
        .data
        .clone();
    assert_eq!(peak_data, vec![0.0]);

    assert_eq!(msd.all_data_processing_ptrs().len(), 2);
    let dp = &msd.all_data_processing_ptrs()[1];
    assert_eq!(dp.processing_methods.len(), 6);

    // processing method contents (pwiz constructor)
    let m = &dp.processing_methods[1];
    assert_eq!(m.order, 1);
    assert!(m.has_cv_param(MS_peak_picking));
    let names: Vec<(&str, &str)> = m
        .user_params
        .iter()
        .map(|u| (u.name.as_str(), u.value.as_str()))
        .collect();
    assert_eq!(
        names,
        vec![("local maximum peak picker", ""), ("ms levels", "[1,6]")]
    );
    let names: Vec<&str> = dp.processing_methods[3]
        .user_params
        .iter()
        .map(|u| u.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "CantWaiT (continuous wavelet transform) peak picker",
            "ms levels"
        ]
    );
    assert_eq!(dp.processing_methods[5].user_params.len(), 1);
    assert_eq!(
        dp.processing_methods[5]
            .software_ptr
            .as_ref()
            .map(|s| s.id.clone()),
        dp.processing_methods[0]
            .software_ptr
            .as_ref()
            .map(|s| s.id.clone())
    );
}

#[test]
fn picked_spectrum_metadata() {
    let mut msd = tiny();
    wrap(&mut msd, "peakPicking vendor msLevel=1-").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert!(sl.benefits_from_worker_threads());
    // scan=20: profile MS2 -> centroid, one peak at the first sample
    let s = sl.spectrum(1, true).unwrap();
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert!(!s.has_cv_param(MS_profile_spectrum));
    assert_eq!(s.get_mz_array().unwrap().data, vec![0.0]);
    assert_eq!(s.get_intensity_array().unwrap().data, vec![20.0]);
    assert_eq!(s.default_array_length, 1);
    assert!(Arc::ptr_eq(
        s.data_processing_ptr.as_ref().unwrap(),
        &sl.data_processing_ptr().unwrap()
    ));
    // the inner list is untouched
    let inner = tiny();
    let orig = inner
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(1, true)
        .unwrap();
    assert_eq!(orig.get_mz_array().unwrap().data.len(), 10);

    // scan=21: centroid already, returned as is
    let s = sl.spectrum(2, true).unwrap();
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert!(
        s.data_processing_ptr.is_none()
            || !Arc::ptr_eq(
                s.data_processing_ptr.as_ref().unwrap(),
                &sl.data_processing_ptr().unwrap()
            )
    );

    // ms level outside the set: untouched
    let mut msd = tiny();
    wrap(&mut msd, "peakPicking cwt msLevel=1").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let s = sl.spectrum(1, true).unwrap();
    assert!(s.has_cv_param(MS_profile_spectrum));
    assert_eq!(s.get_mz_array().unwrap().data.len(), 10);
}

#[test]
fn profile_term_in_param_group_and_undeclared() {
    // profile term moved into a param group: its terms migrate to the spectrum
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 1, |s| {
        s.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
        let mut pg = ParamGroup::new("pp");
        pg.cv_params.push(CVParam::new(MS_profile_spectrum));
        s.param_group_ptrs.push(Arc::new(pg));
    });
    wrap(&mut msd, "peakPicking").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let s = sl.spectrum(1, true).unwrap();
    assert!(s.cv_params.iter().any(|p| *p == MS_centroid_spectrum));
    // pwiz's remove without erase leaves the (last) group reference in place
    assert_eq!(s.param_group_ptrs.last().unwrap().id, "pp");

    // undeclared representation: assumed profile
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 1, |s| {
        s.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
    });
    wrap(&mut msd, "peakPicking").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let s = sl.spectrum(1, true).unwrap();
    assert!(!s.has_cv_param(MS_centroid_spectrum));
    assert_eq!(s.get_mz_array().unwrap().data, vec![0.0]);

    // undeclared representation at low detail: retried at the next level
    let s = sl
        .spectrum_with_detail(1, DetailLevel::InstantMetadata)
        .unwrap();
    assert_eq!(s.get_mz_array().unwrap().data, vec![0.0]);
}

#[test]
fn argument_errors() {
    let mut msd = tiny();
    let user = |msd: &mut MSData, a: &str| {
        let e = wrap(msd, a).unwrap_err();
        assert!(e.is_user_error(), "{a}: {e}");
        e.what().to_string()
    };
    assert_eq!(
        user(&mut msd, "peakPicking cwt snr"),
        "[SpectrumList_PeakPicker] = sign required after keyword argument: snr"
    );
    assert_eq!(
        user(&mut msd, "peakPicking cwt bogus=1"),
        "[SpectrumList_PeakPicker] Invalid keyword argument: bogus"
    );
    assert_eq!(
        user(&mut msd, "peakPicking cwt snr=-1"),
        "[SpectrumList_PeakPicker] snr must be greater than or equal to zero."
    );
    assert_eq!(
        user(&mut msd, "peakPicking cwt peakSpace=-0.1"),
        "[SpectrumList_PeakPicker] peakSpace must be greater than or equal to zero."
    );
    assert_eq!(
        user(&mut msd, "peakPicking CWT Vendor=1"),
        "[SpectrumList_PeakPicker] Invalid keyword argument: Vendor"
    );
    // runtime errors: bad numbers and int_set syntax
    let e = wrap(&mut msd, "peakPicking cwt snr=abc").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[parseKeyValuePair] error parsing \"abc\" as value for \"snr=\"; expected a real number"
    );
    let e = wrap(&mut msd, "peakPicking true 1,2").unwrap_err();
    assert!(!e.is_user_error());
    // keywords match case-insensitively but the value lookup is case-sensitive,
    // so SNR=5 keeps the default (pwiz quirk)
    wrap(&mut msd, "peakPicking cwt SNR=5 MSLEVEL=2").unwrap();
    assert_eq!(msd.count_filters_applied(), 1);
}

#[test]
fn mismatched_arrays_fail_the_spectrum() {
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 1, |s| {
        let a = s.get_intensity_array().unwrap();
        let idx = s
            .binary_data_array_ptrs
            .iter()
            .position(|p| Arc::ptr_eq(p, &a))
            .unwrap();
        Arc::make_mut(&mut s.binary_data_array_ptrs[idx]).data.pop();
    });
    wrap(&mut msd, "peakPicking").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let e = sl.spectrum(1, true).unwrap_err();
    assert_eq!(
        e.what(),
        "[SpectrumList_PeakPicker::spectrum()] Error picking peaks: [LocalMaximumPeakDetector::detect()] x and y arrays must be the same size"
    );
}

/// Stand-in for a vendor reader list. `stored[i]` says whether the file has centroids for
/// spectrum `i`: its first two samples.
struct FakeStored {
    inner: SpectrumListPtr,
    stored: Vec<bool>,
}

impl FakeStored {
    fn selected_profile(&self, index: usize, ms_levels: &IntegerSet) -> bool {
        let s = self.inner.spectrum(index, true).unwrap();
        let ms_level: i32 = s.cv_param(MS_ms_level).value_as().unwrap();
        ms_levels.contains(ms_level) && s.has_cv_param(MS_profile_spectrum)
    }
}

impl SpectrumList for FakeStored {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.inner.spectrum_identity(index)
    }
    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.inner.spectrum(index, get_binary_data)
    }
}

impl StoredCentroids for FakeStored {
    fn processing_method_name(&self) -> &'static str {
        "Fake vendor peak picking"
    }
    fn coverage(&self, ms_levels: &IntegerSet) -> StoredCentroidCoverage {
        StoredCentroidCoverage::of(
            (0..self.size())
                .filter(|&i| self.selected_profile(i, ms_levels))
                .map(|i| self.stored[i]),
        )
    }
    fn spectrum_with_stored_centroids(
        &self,
        index: usize,
        _detail_level: DetailLevel,
        ms_levels: &IntegerSet,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let mut s = self.inner.spectrum(index, true)?;
        if self.stored[index] && self.selected_profile(index, ms_levels) {
            let sp = Arc::make_mut(&mut s);
            sp.set_cv(MS_centroid_spectrum);
            for a in &mut sp.binary_data_array_ptrs {
                Arc::make_mut(a).data.truncate(2);
            }
            sp.default_array_length = 2;
        }
        Ok(s)
    }
}

/// tiny()'s spectra with 0 (MS1) and 1 (MS2) both profile; the rest are stored as 0 is.
fn fake_stored(stored: [bool; 2]) -> SpectrumListPtr {
    register_stored_centroids::<FakeStored>();
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 0, |s| {
        s.cv_params
            .retain(|p| p.cvid != MS_centroid_spectrum && p.cvid != MS_profile_spectrum);
        s.set_cv(MS_profile_spectrum);
    });
    let inner = msd.run.spectrum_list_ptr.unwrap();
    let mut all = vec![stored[0]; inner.size()];
    all[..2].copy_from_slice(&stored);
    Arc::new(FakeStored { inner, stored: all })
}

fn picker_names(sl: &dyn SpectrumList) -> Vec<String> {
    let dp = sl.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    assert!(m.has_cv_param(MS_peak_picking));
    m.user_params.iter().map(|u| u.name.clone()).collect()
}

fn vendor_picker(
    inner: SpectrumListPtr,
    levels: &str,
) -> (SpectrumListPeakPicker, StoredCentroidCoverage) {
    SpectrumListPeakPicker::with_stored_centroids(
        inner,
        Arc::new(LocalMaximumPeakDetector::new(3)),
        IntegerSet::parsed(levels).unwrap(),
    )
}

fn open_picked(s: &Spectrum) -> bool {
    s.user_params.iter().any(|u| u.name == OPEN_PICKED_PARAM)
}

fn mz(s: &Spectrum) -> Vec<f64> {
    s.get_mz_array().unwrap().data.clone()
}

#[test]
fn coverage_of_profile_spectra() {
    use StoredCentroidCoverage as C;
    assert_eq!(C::of([]), C::All);
    assert_eq!(C::of([true, true]), C::All);
    assert_eq!(C::of([false, false]), C::None);
    assert_eq!(C::of([true, false]), C::Some);
    assert_eq!(C::of([false, true]), C::Some);
}

#[test]
fn stored_centroids_are_returned_and_named() {
    let inner = fake_stored([true, true]);
    let (pp, coverage) = vendor_picker(inner.clone(), "1-");
    assert_eq!(coverage, StoredCentroidCoverage::All);
    assert_eq!(picker_names(&pp), ["Fake vendor peak picking"]);
    for i in 0..2 {
        let s = pp.spectrum(i, true).unwrap();
        assert!(s.has_cv_param(MS_centroid_spectrum));
        assert!(!s.has_cv_param(MS_profile_spectrum));
        assert_eq!(mz(&s), mz(&inner.spectrum(i, true).unwrap())[..2]);
        assert!(!open_picked(&s));
    }

    // a level outside the set stays profile
    let (pp, _) = vendor_picker(inner, "1");
    assert_eq!(picker_names(&pp), ["Fake vendor peak picking", "ms levels"]);
    let s = pp.spectrum(1, true).unwrap();
    assert!(s.has_cv_param(MS_profile_spectrum));
    assert_eq!(mz(&s).len(), 10);
}

#[test]
fn no_stored_centroids_is_the_open_picker_only() {
    let (pp, coverage) = vendor_picker(fake_stored([false, false]), "1-");
    assert_eq!(coverage, StoredCentroidCoverage::None);
    assert_eq!(picker_names(&pp), ["local maximum peak picker"]);
    // the file as a whole is open-picked: no per-spectrum mark, as for `peakPicking true`
    assert!(!open_picked(&pp.spectrum(1, true).unwrap()));
}

#[test]
fn mixed_file_names_both_and_marks_each_open_picked_spectrum() {
    let inner = fake_stored([true, false]);
    let (pp, coverage) = vendor_picker(inner.clone(), "1-");
    assert_eq!(coverage, StoredCentroidCoverage::Some);
    assert_eq!(
        picker_names(&pp),
        ["Fake vendor peak picking", "local maximum peak picker"]
    );
    let vendor = pp.spectrum(0, true).unwrap();
    assert_eq!(mz(&vendor).len(), 2);
    assert!(!open_picked(&vendor));

    let open = pp.spectrum(1, true).unwrap();
    let mark = open
        .user_params
        .iter()
        .find(|u| u.name == OPEN_PICKED_PARAM)
        .unwrap();
    assert_eq!(mark.value, "local maximum peak picker");
    let reference = SpectrumListPeakPicker::new(
        inner.clone(),
        Some(Arc::new(LocalMaximumPeakDetector::new(3))),
        IntegerSet::parsed("1-").unwrap(),
    );
    assert_eq!(mz(&open), mz(&reference.spectrum(1, true).unwrap()));

    // only the selected levels count
    let (pp, coverage) = vendor_picker(inner, "1");
    assert_eq!(coverage, StoredCentroidCoverage::All);
    assert_eq!(picker_names(&pp), ["Fake vendor peak picking", "ms levels"]);
}

#[test]
fn only_vendor_directly_above_the_reader_list_uses_stored_centroids() {
    let mut msd = tiny();
    for (filter, name) in [
        ("peakPicking vendor", "Fake vendor peak picking"),
        ("peakPicking VENDOR msLevel=1-", "Fake vendor peak picking"),
        ("peakPicking", "local maximum peak picker"),
        ("peakPicking true 1-", "local maximum peak picker"),
        ("peakPicking false 1-", "local maximum peak picker"),
        ("peakPicking cwt", "CantWaiT"),
    ] {
        msd.run.spectrum_list_ptr = Some(fake_stored([true, true]));
        wrap(&mut msd, filter).unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let names = picker_names(list.as_ref());
        assert!(names[0].contains(name), "{filter}: {names:?}");
    }
    // another filter in between: pwiz casts only the list directly below
    msd.run.spectrum_list_ptr = Some(fake_stored([true, true]));
    wrap(&mut msd, "msLevel 1-").unwrap();
    wrap(&mut msd, "peakPicking vendor").unwrap();
    let list = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(picker_names(list.as_ref()), ["local maximum peak picker"]);
}
