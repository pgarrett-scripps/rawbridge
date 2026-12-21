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

/// A vendor list whose profile spectra the open pickers are known not to pick as pwiz does
/// (Waters drift-bin spectra) refuses every `peakPicking` form, also through another filter.
#[test]
fn open_picking_refused_by_the_inner_list_fails_closed() {
    struct Refusing(SpectrumListPtr);
    impl SpectrumList for Refusing {
        fn size(&self) -> usize {
            self.0.size()
        }
        fn spectrum_identity(
            &self,
            index: usize,
        ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
            self.0.spectrum_identity(index)
        }
        fn spectrum(&self, index: usize, b: bool) -> rawbridge_msdata::model::Result<SpectrumPtr> {
            self.0.spectrum(index, b)
        }
        fn open_peak_picking_refusal(&self) -> Option<String> {
            Some("drift-bin m/z unverified".into())
        }
    }
    for chain in [
        &["peakPicking vendor"][..],
        &["peakPicking true 1-"],
        &["peakPicking"],
        &["peakPicking cwt"],
        &["msLevel 1-", "peakPicking true 1-"],
    ] {
        let mut msd = tiny();
        let inner = msd.run.spectrum_list_ptr.clone().unwrap();
        msd.run.spectrum_list_ptr = Some(Arc::new(Refusing(inner)));
        let mut err = None;
        for w in chain {
            if let Err(e) = wrap(&mut msd, w) {
                err = Some(e);
                break;
            }
        }
        let err = err.unwrap_or_else(|| panic!("{chain:?} was accepted"));
        assert!(
            err.what().contains("drift-bin m/z unverified"),
            "{chain:?}: {}",
            err.what()
        );
    }
    // a list without the refusal still picks
    let mut msd = tiny();
    wrap(&mut msd, "peakPicking true 1-").unwrap();
}
