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

fn gaussian(snr: f64, valley: f64, i: PeakIntensity, x: &[f64], y: &[f64]) -> Vec<(f64, f64)> {
    let d = GaussianFitPeakDetector::new(snr, valley, i).unwrap();
    let (mut xo, mut yo) = (Vec::new(), Vec::new());
    d.detect(x, y, &mut xo, &mut yo).unwrap();
    xo.into_iter().zip(yo).collect()
}

/// Samples every 0.01 from `from`, a sum of Gaussians `(center, apex, sigma)`, 0 below 1.
fn profile(from: f64, n: usize, peaks: &[(f64, f64, f64)]) -> (Vec<f64>, Vec<f64>) {
    (0..n)
        .map(|i| {
            let x = from + i as f64 * 0.01;
            let y: f64 = peaks
                .iter()
                .map(|(c, a, s)| a * (-(x - c).powi(2) / (2.0 * s * s)).exp())
                .sum();
            (x, if y < 1.0 { 0.0 } else { y })
        })
        .unzip()
}

#[test]
fn gaussian_fit_recovers_center_and_area() {
    use PeakIntensity::{Apex, Area};
    // the center lies between two samples; every other interval is stretched, as m/z axes are not even
    let (mut x, _) = profile(500.0, 40, &[]);
    for (i, v) in x.iter_mut().enumerate() {
        *v += 1e-4 * (i * i % 7) as f64;
    }
    let y: Vec<f64> = x
        .iter()
        .map(|x| 1e5 * (-(x - 500.2037f64).powi(2) / (2.0 * 0.02 * 0.02)).exp())
        .collect();
    let p = gaussian(0.0, 1.0, Area, &x, &y);
    assert_eq!(p.len(), 1);
    assert_close(p[0].0, 500.2037, 1e-8);
    assert_close(p[0].1, y.iter().sum(), 1e-6);
    let p = gaussian(0.0, 1.0, Apex, &x, &y);
    assert_eq!(p[0].1, y.iter().copied().fold(0.0, f64::max));
}

#[test]
fn gaussian_valley_merges_and_splits() {
    use PeakIntensity::{Apex, Area};
    let x: Vec<f64> = (0..9).map(|i| 100.0 + i as f64 * 0.01).collect();
    // maxima 100 and 90 with 60 between them (0.67 of the lower)
    let y = [0.0, 50.0, 100.0, 80.0, 60.0, 90.0, 40.0, 0.0, 0.0];
    let split = gaussian(0.0, 0.7, Area, &x, &y);
    // the valley sample is shared: 50+100+80+30, 30+90+40
    assert_eq!(
        split.iter().map(|p| p.1).collect::<Vec<_>>(),
        [260.0, 160.0]
    );
    let merged = gaussian(0.0, 0.6, Area, &x, &y);
    assert_eq!(merged.iter().map(|p| p.1).collect::<Vec<_>>(), [420.0]);
    assert!((merged[0].0 - 100.02).abs() < 0.005, "{merged:?}");
    // 100, 70, 95, 90, 200: the last maximum takes over 95 (valley 90) but not 100 (valley 70)
    let y = [0.0, 100.0, 70.0, 95.0, 90.0, 200.0, 50.0, 0.0, 0.0];
    let p = gaussian(0.0, 0.8, Apex, &x, &y);
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [100.0, 200.0]);
    let p = gaussian(0.0, 0.8, Area, &x, &y);
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [135.0, 470.0]);
    // 100, 95, 98, 60, 90: 98 merges into 100, the valley to 90 is still 60
    let y = [0.0, 100.0, 95.0, 98.0, 60.0, 90.0, 10.0, 0.0, 0.0];
    let p = gaussian(0.0, 0.8, Area, &x, &y);
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [323.0, 130.0]);
}

#[test]
fn gaussian_edges_gaps_and_flat_tops() {
    use PeakIntensity::Area;
    let g = |x: &[f64], y: &[f64]| gaussian(0.0, 1.0, Area, x, y);
    assert!(g(&[], &[]).is_empty());
    assert!(g(&[1.0, 2.0, 3.0], &[0.0; 3]).is_empty());
    // lone sample; maximum at the edge of the data: weighted mean of what there is
    assert_eq!(g(&[5.0], &[7.0]), [(5.0, 7.0)]);
    let p = g(&[1.0, 2.0, 3.0], &[0.0, 1.0, 3.0]);
    assert_eq!(p.len(), 1);
    assert_close(p[0].0, 2.75, 1e-12);
    // zeros left out between two peaks: the gap separates them
    let p = g(
        &[1.0, 1.1, 1.2, 1.5, 1.6, 1.7],
        &[1.0, 5.0, 2.0, 2.0, 5.0, 1.0],
    );
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [8.0, 8.0]);
    // one interval much shorter than the sample spacing (two profile chunks meet) splits nothing
    let p = g(
        &[1.0, 1.1, 1.2, 1.3, 1.4, 1.41, 1.5, 1.6, 1.7],
        &[1.0, 5.0, 20.0, 30.0, 20.0, 19.0, 5.0, 2.0, 1.0],
    );
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [103.0]);
    // flat top
    let p = g(&[1.0, 1.1, 1.2, 1.3, 1.4], &[1.0, 9.0, 9.0, 9.0, 1.0]);
    assert_eq!(p.len(), 1);
    assert_close(p[0].0, 1.2, 1e-12);
    // two scans in one spectrum: m/z starts again
    let p = g(
        &[1.0, 1.1, 1.2, 1.0, 1.1, 1.2],
        &[1.0, 5.0, 1.0, 1.0, 6.0, 1.0],
    );
    assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [7.0, 8.0]);
}

#[test]
fn gaussian_noise_floor_is_local() {
    use PeakIntensity::Apex;
    // 20 peaks of 100 and one of 600 near m/z 200, two peaks of 20 near m/z 1000
    let mut peaks: Vec<(f64, f64, f64)> =
        (0..20).map(|i| (200.0 + i as f64, 100.0, 0.02)).collect();
    peaks.push((220.5, 600.0, 0.02));
    let (mut x, mut y) = profile(199.0, 2500, &peaks);
    let (x2, y2) = profile(999.0, 1000, &[(1000.0, 20.0, 0.02), (1005.0, 20.0, 0.02)]);
    x.extend(x2);
    y.extend(y2);
    let count = |snr: f64| {
        let p = gaussian(snr, 0.9, Apex, &x, &y);
        let low = p.iter().filter(|p| p.0 < 300.0).count();
        (low, p.len() - low)
    };
    assert_eq!(count(0.0), (21, 2));
    // noise of the whole spectrum would drop the two weak peaks here
    assert_eq!(count(1.5), (21, 2));
    assert_eq!(count(5.0), (1, 0));
}

#[test]
fn gaussian_rejects_bad_values() {
    let d = GaussianFitPeakDetector::default();
    let e = |x: &[f64], y: &[f64]| {
        d.detect(x, y, &mut Vec::new(), &mut Vec::new())
            .unwrap_err()
    };
    assert!(e(&[1.0, 2.0], &[1.0]).contains("same size"));
    assert!(e(&[1.0, f64::NAN], &[1.0, 1.0]).contains("finite"));
    assert!(e(&[1.0, 2.0], &[1.0, f64::INFINITY]).contains("finite"));
    // extreme but finite values
    let p = gaussian(
        1.0,
        0.9,
        PeakIntensity::Area,
        &[-1e300, 0.0, 1e300],
        &[5e-324, 1e300, 5e-324],
    );
    assert!(p.iter().all(|p| p.0.is_finite()), "{p:?}");
}

/// Peaks stay inside the data, in m/z order, and split areas add up to the samples.
#[test]
fn gaussian_invariants_on_random_profiles() {
    let mut state = 1u64;
    let mut random = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as f64 / (1u64 << 31) as f64
    };
    for case in 0..500 {
        let n = 1 + (random() * 200.0) as usize;
        let mut mz = 100.0;
        let (x, y): (Vec<f64>, Vec<f64>) = (0..n)
            .map(|_| {
                mz += if random() < 0.05 {
                    1.0
                } else {
                    0.01 + 0.002 * random()
                };
                (mz, (random() * 8.0 - 2.0).floor().max(0.0))
            })
            .unzip();
        for valley in [0.3, 0.8, 1.0] {
            let p = gaussian(0.0, valley, PeakIntensity::Area, &x, &y);
            let total: f64 = p.iter().map(|p| p.1).sum();
            assert_close(total, y.iter().sum(), 1e-6);
            assert!(p.windows(2).all(|w| w[0].0 < w[1].0), "case {case}: {p:?}");
            assert!(p.iter().all(|p| p.0 >= x[0] && p.0 <= x[n - 1]));
        }
    }
}

#[test]
fn gaussian_filter_arguments() {
    let mut msd = tiny();
    wrap(&mut msd, "peakPicking gaussian").unwrap();
    wrap(
        &mut msd,
        "peakPicking Gaussian snr=2.5 valley=0.5 intensity=apex msLevel=2-",
    )
    .unwrap();
    let dps = msd.all_data_processing_ptrs();
    let methods = &dps.last().unwrap().processing_methods;
    let params = |i: usize| -> Vec<(String, String)> {
        methods[methods.len() - i]
            .user_params
            .iter()
            .map(|u| (u.name.clone(), u.value.clone()))
            .collect()
    };
    let own = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    assert_eq!(
        params(2),
        own(&[
            ("Gaussian fit peak picker", ""),
            ("snr", "1"),
            ("valley", "0.9"),
            ("intensity", "area"),
        ])
    );
    assert_eq!(
        params(1),
        own(&[
            ("Gaussian fit peak picker", ""),
            ("snr", "2.5"),
            ("valley", "0.5"),
            ("intensity", "apex"),
            ("ms levels", "2-"),
        ])
    );
    for (arg, message) in [
        ("snr", "= sign required after keyword argument: snr"),
        ("snr=x", "expected a number: snr=x"),
        (
            "snr=-1",
            "snr must be a finite number greater than or equal to zero.",
        ),
        (
            "snr=nan",
            "snr must be a finite number greater than or equal to zero.",
        ),
        ("valley=0", "valley must be greater than 0 and at most 1."),
        ("valley=1.1", "valley must be greater than 0 and at most 1."),
        ("intensity=sum", "intensity must be area or apex."),
        ("SNR=1", "Invalid keyword argument: SNR"),
        ("peakSpace=0.1", "Invalid keyword argument: peakSpace"),
    ] {
        let e = wrap(&mut tiny(), &format!("peakPicking gaussian {arg}")).unwrap_err();
        assert!(e.is_user_error(), "{arg}");
        assert_eq!(e.what(), format!("[SpectrumList_PeakPicker] {message}"));
    }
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
