//! Tests ported from pwiz/analysis/demux/{DemuxHelpersTest, DemuxSolverTest, PrecursorMaskCodecTest,
//! SpectrumPeakExtractorTest, CubicHermiteSplineTest}.cpp and the argument handling of
//! SpectrumListFactory.cpp (filterCreator_demux) at ed8dc8a, plus the invariants of
//! pwiz/analysis/spectrum_processing/SpectrumList_DemuxTest.cpp on simulated data (the
//! SpectrumList_DemuxTest.data files and their expected intensities are checked as parity cells,
//! docs/differences/filters-demux.md).

use super::codec::{CodecParams, PrecursorMaskCodec};
use super::extractor::SpectrumPeakExtractor;
use super::helpers::*;
use super::matrix::Mat;
use super::nnls::NnlsSolver;
use super::nnls_textbook;
use super::spline::CubicHermiteSpline;
use super::*;
use crate::factory::wrap;
use crate::tests::{edit_tiny_spectrum, tiny};
use rawbridge_msdata::model::*;
use std::sync::Arc;

fn tiny_list(msd: &MSData) -> SpectrumListPtr {
    msd.run.spectrum_list_ptr.clone().unwrap()
}

// ---------------------------------------------------------------------------
// DemuxHelpersTest
// ---------------------------------------------------------------------------

const MS1_INDEX_0: usize = 0;
const MS2_INDEX_0: usize = 1;
const MS1_INDEX_1: usize = 2;
const MS2_INDEX_1: usize = 3;
const MS1_INDEX_2: usize = 4;

#[test]
fn scan_id_tokens() {
    let msd = tiny();
    let s10 = tiny_list(&msd).spectrum(MS1_INDEX_0, true).unwrap();
    assert_eq!(try_get_scan_id_token(&s10.identity.id, "blah"), None);
    assert_eq!(
        try_get_scan_id_token(&s10.identity.id, "scan").as_deref(),
        Some("19")
    );
    assert_eq!(try_get_scan_index(&s10.identity.id).unwrap(), Some(19));
    assert_eq!(try_get_scan_index("").unwrap(), None);
    assert_eq!(try_get_demux_index(&s10.identity.id).unwrap(), None);
    let id = " originalScan=19 demux=0 scan=2";
    assert_eq!(try_get_demux_index(id).unwrap(), Some(0));
    assert_eq!(try_get_original_index(id).unwrap(), Some(19));
    assert_eq!(try_get_original_index("").unwrap(), None);
}

#[test]
fn ms_level_precursors_start_time() {
    let msd = tiny();
    let sl = tiny_list(&msd);
    let s10 = sl.spectrum(MS1_INDEX_0, true).unwrap();
    let s20 = sl.spectrum(MS2_INDEX_0, true).unwrap();
    let empty = Spectrum::default();
    let mut ms_level = 0;
    assert!(try_get_ms_level(&s10, &mut ms_level).unwrap());
    assert_eq!(ms_level, 1);
    assert!(try_get_ms_level(&s20, &mut ms_level).unwrap());
    assert_eq!(ms_level, 2);
    assert!(!try_get_ms_level(&empty, &mut ms_level).unwrap());

    assert_eq!(try_get_num_precursors(&empty).unwrap(), None);
    assert_eq!(try_get_num_precursors(&s10).unwrap(), Some(0));
    assert_eq!(try_get_num_precursors(&s20).unwrap(), Some(1));

    assert!((try_get_start_time(&s10).unwrap().unwrap() - 5.8905).abs() < 1e-6);
    assert_eq!(try_get_start_time(&empty).unwrap(), None);
}

/// pwiz `initializeLarge`: `num_cycles` x (one MS1 + `cycle_size` MS2).
fn large_list(cycle_size: usize, num_cycles: usize) -> SpectrumListPtr {
    let mut list = SpectrumListSimple::default();
    let mut scan_num = 0;
    for _ in 0..num_cycles {
        for level in std::iter::once(1).chain(std::iter::repeat_n(2, cycle_size)) {
            let mut s = Spectrum::default();
            s.identity.id = format!("scan={scan_num}");
            s.identity.index = scan_num;
            s.set(MS_ms_level, level, CVID_Unknown);
            list.spectra.push(Arc::new(s));
            scan_num += 1;
        }
    }
    Arc::new(list)
}

#[test]
fn find_nearby_spectra_test() {
    let msd = tiny();
    let sl = tiny_list(&msd);
    let mut idx = Vec::new();
    assert!(find_nearby_spectra(&mut idx, &*sl, MS2_INDEX_0, 2, 1).unwrap());
    assert_eq!(idx, vec![MS2_INDEX_0, MS2_INDEX_1]);
    assert!(find_nearby_spectra(&mut idx, &*sl, MS2_INDEX_1, 2, 1).unwrap());
    assert_eq!(idx, vec![MS2_INDEX_0, MS2_INDEX_1]);
    assert!(find_nearby_spectra(&mut idx, &*sl, MS2_INDEX_0, 1, 1).unwrap());
    assert_eq!(idx, vec![MS2_INDEX_0]);
    assert!(!find_nearby_spectra(&mut idx, &*sl, MS2_INDEX_0, 3, 1).unwrap());
    assert_eq!(
        find_nearby_spectra(&mut idx, &*sl, MS1_INDEX_0, 2, 1)
            .unwrap_err()
            .what(),
        "Center index must be an MS2 spectrum"
    );
    assert_eq!(
        find_nearby_spectra(&mut idx, &*sl, sl.size() + 1, 2, 1)
            .unwrap_err()
            .what(),
        "Spectrum index not in range of the given spectrum list"
    );

    let cycle_size = 4;
    let large = large_list(cycle_size, 5);
    let center = 2 * (cycle_size + 1) + 1;
    assert_eq!(center, 11);
    assert!(find_nearby_spectra(&mut idx, &*large, center, 3, 1).unwrap());
    assert_eq!(idx, vec![9, 11, 12]);
    assert!(find_nearby_spectra(&mut idx, &*large, center, 5, cycle_size).unwrap());
    assert_eq!(idx, vec![1, 6, 11, 16, 21]);
}

#[test]
fn msvc_fixed2_format() {
    assert_eq!(format_fixed2_msvc(578.51), "578.51");
    assert_eq!(format_fixed2_msvc(500.125), "500.13"); // exact tie: away from zero
    assert_eq!(format_fixed2_msvc(0.0), "0.00");
    assert_eq!(format_fixed2_msvc(9.999), "10.00");
    assert_eq!(format_fixed2_msvc(-1.005), "-1.00"); // -1.00499999999999989...
}

// ---------------------------------------------------------------------------
// DemuxSolverTest
// ---------------------------------------------------------------------------

fn overlap_mask(n: usize) -> Mat {
    let mut masks = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            if j == i || j == i + 1 {
                *masks.get_mut(i, j) = 1.0;
            }
        }
    }
    masks
}

fn overlap_signal(expected: &[f64], trailing: f64) -> Mat {
    let n = expected.len();
    let mut signal = Mat::zeros(n, 1);
    for i in 0..n {
        let next = if i + 1 < n { expected[i + 1] } else { trailing };
        *signal.get_mut(i, 0) = expected[i] + next;
    }
    signal
}

#[test]
fn nnls_solver_test() {
    for expected in [
        vec![0.0, 0.0, 0.0, 11.0, 13.0, 0.0, 0.0],
        vec![5.0, 3.0, 2.0, 11.0, 13.0, 9.0, 3.0],
    ] {
        let solution =
            nnls_solve(&overlap_mask(7), &overlap_signal(&expected, 0.0), 50, 1e-10).unwrap();
        for (i, e) in expected.iter().enumerate() {
            assert!((solution.get(i, 0) - e).abs() < 1e-4);
        }
    }
}

/// Deterministic pseudo-random numbers in [0, 1) (xorshift).
fn lcg(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

#[test]
fn nnls_matches_textbook_lawson_hanson() {
    // the MPL port and an independent textbook solver agree on random weighted MSX-like systems
    let mut seed = 0x9e3779b97f4a7c15u64;
    let mut worst: f64 = 0.0;
    let mut max_dx: f64 = 0.0;
    for trial in 0..200 {
        let rows = 6 + trial % 20;
        let cols = 3 + trial % (rows - 2);
        let mut a = Mat::zeros(rows, cols);
        for r in 0..rows {
            let w = 1.0 / (1.0 + lcg(&mut seed));
            for c in 0..cols {
                if lcg(&mut seed) < 0.4 {
                    *a.get_mut(r, c) = w;
                }
            }
            *a.get_mut(r, r % cols) = w;
        }
        let truth: Vec<f64> = (0..cols)
            .map(|_| {
                if lcg(&mut seed) < 0.3 {
                    0.0
                } else {
                    1000.0 * lcg(&mut seed)
                }
            })
            .collect();
        let b: Vec<f64> = (0..rows)
            .map(|r| {
                (0..cols).map(|c| a.get(r, c) * truth[c]).sum::<f64>()
                    + 10.0 * (lcg(&mut seed) - 0.5)
            })
            .collect();
        let mut s = NnlsSolver::new(&a, 500, 1e-10);
        s.solve(&b).unwrap();
        let reference = nnls_textbook::nnls(&a, &b, 500, 1e-10);
        let residual = |x: &[f64]| -> f64 {
            (0..rows)
                .map(|r| {
                    let d = b[r] - (0..cols).map(|c| a.get(r, c) * x[c]).sum::<f64>();
                    d * d
                })
                .sum::<f64>()
                .sqrt()
        };
        assert!(s.x().iter().all(|&v| v >= 0.0));
        let (r1, r2) = (residual(s.x()), residual(&reference));
        worst = worst.max((r1 - r2) / r2.max(1.0));
        let scale = b.iter().fold(1.0f64, |m, v| m.max(v.abs()));
        let dx = s
            .x()
            .iter()
            .zip(&reference)
            .fold(0.0f64, |m, (x, y)| m.max((x - y).abs() / scale));
        max_dx = max_dx.max(dx);
    }
    eprintln!(
        "NNLS port vs textbook: max residual excess {worst:e}, max scaled solution difference {max_dx:e}"
    );
    // the port never finds a worse least-squares optimum than the textbook solver
    assert!(worst < 1e-9, "residual excess {worst}");
}

// ---------------------------------------------------------------------------
// CubicHermiteSplineTest
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::approx_constant)] // pwiz's test uses PI = 3.1415
fn spline_interpolation() {
    let y = [
        -5.89868e-005,
        0.233061,
        0.216427,
        0.0486148,
        -0.133157,
        -0.172031,
        -0.0456079,
        0.0906686,
        0.116462,
        0.0557287,
        -0.03875,
        -0.10346,
        -0.0734111,
        0.0298435,
        0.094886,
        0.0588743,
        -0.0171021,
        -0.0630512,
        -0.0601684,
        -0.00994154,
    ];
    const PI: f64 = 3.1415;
    let n = 12;
    let mut x_in = Vec::new();
    let mut y_in = Vec::new();
    let mut xx = PI;
    let step = 4.0 * PI / (n - 1) as f64;
    for _ in 0..n {
        x_in.push(xx);
        y_in.push((2.0 * xx).sin() / xx);
        xx += step;
    }
    let spline = CubicHermiteSpline::new(&x_in, &y_in).unwrap();
    let n_out = 20;
    let mut xx = PI;
    let step = 3.0 * PI / (n_out - 1) as f64;
    for expected in y {
        assert!((spline.interpolate(xx) - expected).abs() < 1.0);
        xx += step;
    }
    assert!(!spline.is_differentiable());
    assert!(!spline.is_integrable());
    assert_eq!(
        spline.differentiate(2.0).unwrap_err().what(),
        "[CubicHermiteSpline] attempted to differentiate a non-differentiable implementation of IInterpolation."
    );
    assert_eq!(
        spline.integrate(1.0, 2.0).unwrap_err().what(),
        "[CubicHermiteSpline] attempted to integrate a non-integrable implementation of IInterpolation."
    );
}

#[test]
fn spline_errors() {
    let msg = "[CubicHermiteSpline] unusable values were provided to the spline function.";
    for (x, y) in [
        (vec![], vec![]),
        (vec![1.0, 0.0, 2.0], vec![0.0; 3]),
        (vec![1.0, 2.0, 2.0], vec![0.0; 3]),
        (vec![1.0, 2.0, 3.0], vec![0.0; 4]),
        (vec![1.0, 2.0, 3.0], vec![0.0; 2]),
    ] {
        assert_eq!(CubicHermiteSpline::new(&x, &y).unwrap_err().what(), msg);
    }
}

// ---------------------------------------------------------------------------
// SpectrumPeakExtractorTest
// ---------------------------------------------------------------------------

#[test]
fn extract_peaks() {
    let msd = tiny();
    let sl = tiny_list(&msd);
    let s20 = sl.spectrum(MS2_INDEX_0, true).unwrap();
    let mut s21 = (*sl.spectrum(MS2_INDEX_1, true).unwrap()).clone();
    s21.binary_data_array_ptrs.clear();
    let new_mzs = vec![
        0.0, 2.0, 2.000001, 3.999999, 4.0, 4.000001, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0,
    ];
    s21.set_mz_intensity_arrays(
        &new_mzs,
        &vec![1.0; new_mzs.len()],
        MS_number_of_detector_counts,
    )
    .unwrap();
    let s20_intensities = s20.get_intensity_array().unwrap().data.clone();
    let mut s21_expected = vec![1.0, 2.0, 3.0];
    while s21_expected.len() < s20_intensities.len() {
        s21_expected.push(1.0);
    }
    let mzs_to_demux = s20.get_mz_array().unwrap().data.clone();
    let tol = MzTolerance::new(10.0, MzUnits::Ppm);
    let extractor = SpectrumPeakExtractor::new(&mzs_to_demux, &tol);
    assert_eq!(extractor.num_peaks(), mzs_to_demux.len());
    let mut signal = Mat::zeros(2, mzs_to_demux.len());
    extractor.extract(&s20, &mut signal, 0, 1.0).unwrap();
    extractor.extract(&s21, &mut signal, 1, 1.0).unwrap();
    for (i, v) in s20_intensities.iter().enumerate() {
        assert!((signal.get(0, i) - v).abs() < 1e-4);
    }
    for (i, v) in s21_expected.iter().enumerate() {
        assert!((signal.get(1, i) - v).abs() < 1e-4);
    }

    let bin_extractor = SpectrumPeakExtractor::new(&new_mzs, &tol);
    assert_eq!(bin_extractor.num_peaks(), new_mzs.len());
    let mut signal = Mat::zeros(2, new_mzs.len());
    bin_extractor.extract(&s21, &mut signal, 0, 1.0).unwrap();
    bin_extractor.extract(&s20, &mut signal, 1, 1.0).unwrap();
    for i in 0..new_mzs.len() {
        assert!((signal.get(0, i) - 1.0).abs() < 1e-4);
    }
}

// ---------------------------------------------------------------------------
// PrecursorMaskCodecTest
// ---------------------------------------------------------------------------

fn codec(
    sl: &dyn SpectrumList,
    variable_fill: bool,
) -> rawbridge_msdata::model::Result<PrecursorMaskCodec> {
    PrecursorMaskCodec::new(
        sl,
        CodecParams {
            variable_fill,
            ..CodecParams::default()
        },
    )
}

#[test]
fn codec_too_few_spectra() {
    let msd = tiny();
    for vf in [false, true] {
        assert_eq!(
            codec(&*tiny_list(&msd), vf).unwrap_err().what(),
            "IdentifyCycle() Could not determine demultiplexing scheme. Too few spectra to determine the number of precursor windows."
        );
    }
}

#[test]
fn codec_varying_precursors() {
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, MS2_INDEX_1, |s| {
        let id = s.identity.id.clone();
        s.precursors.resize(2, Precursor::default());
        let p = s.precursors.last_mut().unwrap();
        p.spectrum_id = id;
        p.isolation_window
            .set(MS_isolation_window_target_m_z, 455.3, MS_m_z);
        p.isolation_window
            .set(MS_isolation_window_lower_offset, 0.5, MS_m_z);
        p.isolation_window
            .set(MS_isolation_window_upper_offset, 0.5, MS_m_z);
    });
    for vf in [false, true] {
        assert_eq!(
            codec(&*tiny_list(&msd), vf).unwrap_err().what(),
            "IdentifyCycle() Number of precursors is varying between individual MS2 scans. Cannot infer demultiplexing scheme."
        );
    }
}

#[test]
fn codec_missing_precursor() {
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, MS2_INDEX_0, |s| s.precursors.clear());
    for vf in [false, true] {
        assert_eq!(
            codec(&*tiny_list(&msd), vf).unwrap_err().what(),
            "IdentifyCycle() MS2 spectrum is missing precursor information."
        );
    }
}

#[test]
fn codec_no_ms2() {
    let msd = tiny();
    let sl = tiny_list(&msd);
    let mut list = SpectrumListSimple::default();
    for i in [MS1_INDEX_0, MS1_INDEX_1, MS1_INDEX_2] {
        list.spectra.push(sl.spectrum(i, true).unwrap());
    }
    for vf in [false, true] {
        assert_eq!(
            codec(&list, vf).unwrap_err().what(),
            "IdentifyCycle() No MS2 scans found for this experiment."
        );
    }
}

/// `test::initializeMSDDemux` acquisition: an `OverlapAcquisitionScheme` (MS1 then
/// `scans_per_cycle` MS2 windows, repeated with the windows shifted by `1/(overlaps+1)` of a
/// width) for `cycles` cycles at 20 scans per second, start times in minutes. Fragment peaks are
/// deterministic: each MS2 window carries a few fragments whose intensities depend on time.
fn simulated_overlap(scans_per_cycle: usize, overlaps: usize, cycles: usize) -> SpectrumListPtr {
    let (start_mz, end_mz) = (500.0, 900.0);
    let width = (end_mz - start_mz) / scans_per_cycle as f64;
    let mut scheme: Vec<Option<f64>> = Vec::new();
    for overlap_num in 0..=overlaps {
        scheme.push(None);
        let offset = overlap_num as f64 * width / (overlaps + 1) as f64;
        for scan_num in 0..scans_per_cycle {
            scheme.push(Some(
                offset + start_mz + width / 2.0 + scan_num as f64 * width,
            ));
        }
    }
    let mut list = SpectrumListSimple::default();
    for scan in 0..scheme.len() * cycles {
        let mut s = Spectrum::default();
        s.identity.index = scan;
        s.identity.id = format!("scan={scan}");
        let time = scan as f64 / 20.0;
        let mut sc = Scan::default();
        sc.set(MS_scan_start_time, time / 60.0, UO_minute);
        s.scan_list.scans.push(sc);
        s.set_cv(MS_centroid_spectrum);
        let (mzs, ints): (Vec<f64>, Vec<f64>) = match scheme[scan % scheme.len()] {
            None => {
                s.set_cv(MS_MS1_spectrum);
                s.set(MS_ms_level, 1, CVID_Unknown);
                (vec![500.0], vec![1000.0])
            }
            Some(center) => {
                s.set_cv(MS_MSn_spectrum);
                s.set(MS_ms_level, 2, CVID_Unknown);
                let mut p = Precursor::default();
                p.isolation_window
                    .set(MS_isolation_window_target_m_z, center, MS_m_z);
                p.isolation_window
                    .set(MS_isolation_window_upper_offset, width / 2.0, MS_m_z);
                p.isolation_window
                    .set(MS_isolation_window_lower_offset, width / 2.0, MS_m_z);
                p.selected_ions.push(SelectedIon::with_intensity(
                    center,
                    1000.0,
                    MS_number_of_detector_counts,
                ));
                s.precursors.push(p);
                // fragments of the analytes at sub-window precision: one per half window
                let lo = center - width / 2.0;
                let mut mzs = Vec::new();
                let mut ints = Vec::new();
                for k in 0..((end_mz - start_mz) / (width / 2.0)) as usize + 2 {
                    let analyte = start_mz - width / 2.0 + width / 4.0 + k as f64 * width / 2.0;
                    if analyte > lo && analyte < lo + width {
                        let frag = 200.0 + 7.0 * k as f64;
                        mzs.push(frag);
                        ints.push(100.0 * (1.0 + k as f64) * (1.5 + (time * 0.7 + k as f64).sin()));
                    }
                }
                (mzs, ints)
            }
        };
        s.set_mz_intensity_arrays(&mzs, &ints, MS_number_of_detector_counts)
            .unwrap();
        list.spectra.push(Arc::new(s));
    }
    Arc::new(list)
}

#[test]
fn codec_single_overlap() {
    let sl = simulated_overlap(25, 1, 5);
    let pmc = codec(&*sl, false).unwrap();
    assert_eq!(pmc.overlaps_per_cycle(), 2);
    assert_eq!(pmc.precursors_per_spectrum(), 1);
    assert_eq!(pmc.spectra_per_cycle(), 50);
    assert_eq!(pmc.num_demux_windows(), 51);
    assert_eq!(pmc.demux_block_size(), 100);
}

// ---------------------------------------------------------------------------
// SpectrumList_Demux and filterCreator_demux
// ---------------------------------------------------------------------------

#[test]
fn inject_scan_id_test() {
    assert_eq!(
        inject_scan_id("controllerType=0 controllerNumber=1 scan=18142", 6, 0),
        "controllerType=0 controllerNumber=1 originalScan=18142 demux=0 scan=6"
    );
    assert_eq!(inject_scan_id("index=5  a=b=c", 3, 1), "index=5 a=b=c");
}

fn demux_list(sl: SpectrumListPtr, params: DemuxParams) -> SpectrumListDemux {
    SpectrumListDemux::new(sl, params).unwrap()
}

/// SpectrumList_DemuxTest invariants: demultiplexed intensities sum to the multiplexed spectrum,
/// and the demux windows split the original isolation window evenly.
fn check_demux_sums(params: DemuxParams) {
    let sl = simulated_overlap(9, 1, 6);
    let demux = demux_list(sl.clone(), params);
    // each MS2 spectrum gives 2 demux spectra except the edge windows; MS1 spectra are passed through
    assert!(demux.size() > sl.size());
    let dp = demux.data_processing_ptr().unwrap();
    let method = dp.processing_methods.last().unwrap();
    assert!(method.has_cv_param(MS_data_processing));
    assert_eq!(method.user_params[0].name, "PRISM Demultiplexing");

    let mut checked = 0;
    let mut i = 0;
    while i < demux.size() {
        let id = demux.spectrum_identity(i).unwrap().id.clone();
        let orig = try_get_original_index(&id).unwrap().unwrap();
        let original = sl.spectrum(orig, true).unwrap();
        let ms_level = ms_level_of(&original).unwrap();
        if ms_level != 2 {
            let s = demux.spectrum(i, true).unwrap();
            assert_eq!(s.identity.index, i);
            assert_eq!(s.identity.id, id);
            i += 1;
            continue;
        }
        // gather all demux spectra of this original
        let mut j = i;
        let mut sums = vec![0.0; original.default_array_length];
        let omz = original.get_mz_array().unwrap().data.clone();
        let oint = original.get_intensity_array().unwrap().data.clone();
        let mut parts = 0;
        while j < demux.size()
            && try_get_original_index(&demux.spectrum_identity(j).unwrap().id)
                .unwrap()
                .unwrap()
                == orig
        {
            let s = demux.spectrum(j, true).unwrap();
            assert_eq!(s.precursors.len(), 1);
            assert_eq!(s.precursors[0].spectrum_id, s.identity.id);
            let p = &s.precursors[0];
            let lower = precursor_lower_offset(p).unwrap();
            let upper = precursor_upper_offset(p).unwrap();
            assert!((lower - upper).abs() < 1e-9);
            let w = (precursor_lower_offset(&original.precursors[0]).unwrap()
                + precursor_upper_offset(&original.precursors[0]).unwrap())
                / 2.0;
            assert!((lower - w / 2.0).abs() < 0.01);
            let mz = s.get_mz_array().unwrap().data.clone();
            let int = s.get_intensity_array().unwrap().data.clone();
            for (m, v) in mz.iter().zip(&int) {
                let k = omz.iter().position(|o| (o - m).abs() < 1e-5).unwrap();
                sums[k] += v;
            }
            parts += 1;
            j += 1;
        }
        if parts == 2 {
            for (k, s) in sums.iter().enumerate() {
                if *s > 0.0 {
                    assert!(
                        (s - oint[k]).abs() <= 1e-7 * oint[k].max(1.0),
                        "{s} vs {}",
                        oint[k]
                    );
                }
            }
            checked += 1;
        }
        i = j;
    }
    assert!(checked > 10);
}

#[test]
fn demux_msx_on_overlap_sums_to_original() {
    check_demux_sums(DemuxParams::default());
}

#[test]
fn demux_overlap_only_sums_to_original() {
    check_demux_sums(DemuxParams {
        optimization: DemuxOptimization::OverlapOnly,
        ..DemuxParams::default()
    });
}

#[test]
fn demux_overlap_no_interpolation_sums_to_original() {
    check_demux_sums(DemuxParams {
        optimization: DemuxOptimization::OverlapOnly,
        interpolate_retention_time: false,
        ..DemuxParams::default()
    });
}

#[test]
fn demux_remove_edges() {
    let sl = simulated_overlap(9, 1, 6);
    let all = demux_list(sl.clone(), DemuxParams::default());
    let trimmed = demux_list(
        sl,
        DemuxParams {
            remove_non_overlapping_edges: true,
            ..DemuxParams::default()
        },
    );
    assert!(trimmed.size() < all.size());
}

#[test]
fn factory_arguments() {
    let mut msd = tiny();
    // user_error for non-positive values
    for arg in [
        "demultiplex massError=0ppm",
        "demultiplex nnlsEps=0",
        "demultiplex demuxBlockExtra=-1",
    ] {
        let e = wrap(&mut msd, arg).unwrap_err();
        assert!(e.is_user_error(), "{arg}");
        assert_eq!(
            e.what(),
            "massError, nnlsEps must be positive real numbers; demuxBlockExtra must be a positive real number or 0"
        );
    }
    let e = wrap(&mut msd, "demultiplex bogus").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[demultiplex] unhandled text remaining in argument string: \"bogus\""
    );
    let e = wrap(&mut msd, "demultiplex optimization=bogus").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(e.what(), "no optimization method corresponding to 'bogus'");
    let e = wrap(&mut msd, "demultiplex noWeighting=yes").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[parseKeyValuePair] error parsing \"yes\" as value for \"noWeighting=\"; expected true or false"
    );
    // tiny has too few spectra: the codec's runtime error
    let e = wrap(&mut msd, "demultiplex optimization=OVERLAP_ONLY").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "IdentifyCycle() Could not determine demultiplexing scheme. Too few spectra to determine the number of precursor windows."
    );
}

#[test]
fn factory_builds_list() {
    let mut msd = MSData::new();
    msd.run.spectrum_list_ptr = Some(simulated_overlap(9, 1, 6));
    wrap(
        &mut msd,
        "demultiplex massError=0.05Da nnlsMaxIter=20 nnlsEps=1e-9 noWeighting=true demuxBlockExtra=0.5 noSumNormalize=true optimization=overlap_only interpolateRT=false minWindowSize=0.1",
    )
    .unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert!(sl.size() > 0);
    let s = sl.spectrum(sl.size() / 2, true).unwrap();
    assert_eq!(s.identity.index, sl.size() / 2);
}

// ---------------------------------------------------------------------------
// SpectrumListCacheTest (pwiz/data/msdata/SpectrumListCacheTest.cpp): the MRU list and the
// metadata-and-binary-data mode, the only mode pwiz's demultiplexer uses. The other three modes
// (off, metadata only, binary data only) have no caller in msconvert and no counterpart here.
// ---------------------------------------------------------------------------

/// `makeSpectrumPtr`.
fn cache_spectrum(index: usize, id: &str) -> SpectrumPtr {
    let mut s = Spectrum::default();
    s.identity.id = id.into();
    s.identity.index = index;
    s.set_cv(MS_MSn_spectrum);
    s.set(MS_ms_level, 2, CVID_Unknown);
    s.precursors.push(Precursor::new(123.4));
    let mz: Vec<f64> = (0..(index + 1) * 10).map(|i| i as f64).collect();
    let intensity: Vec<f64> = mz.iter().map(|x| x * 100.0).collect();
    s.set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
        .unwrap();
    Arc::new(s)
}

/// Builds each spectrum anew on every access, as a file reader does (pwiz writes the list to MGF
/// and reads it back for this), so a shared pointer can only come from the cache.
struct FreshSpectra(SpectrumListSimple);

impl SpectrumList for FreshSpectra {
    fn size(&self) -> usize {
        self.0.size()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.0.spectrum_identity(index)
    }
    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let mut s = (*self.0.spectrum(index, true)?).clone();
        if !get_binary_data {
            s.binary_data_array_ptrs.clear();
        }
        Ok(Arc::new(s))
    }
}

fn cache_of_two() -> SpectrumCache {
    let spectra = (0..4)
        .map(|i| cache_spectrum(i, &format!("S{}", i + 1)))
        .collect();
    let list = SpectrumListSimple {
        spectra,
        ..Default::default()
    };
    SpectrumCache::with_capacity(Arc::new(FreshSpectra(list)), 2)
}

/// Cached spectrum indices from most to least recently used, each entry checked to hold its
/// metadata and its binary data.
fn mru(cache: &SpectrumCache) -> Vec<usize> {
    let guard = cache.entries.lock().unwrap();
    let mut entries: Vec<_> = guard.1.iter().collect();
    entries.sort_by_key(|(_, (used, _))| std::cmp::Reverse(*used));
    for (index, (_, s)) in &entries {
        assert_eq!(s.identity.index, **index);
        assert!(s.has_binary_data() && !s.precursors.is_empty());
    }
    entries.into_iter().map(|(i, _)| *i).collect()
}

#[test]
fn cache_is_most_recently_used() {
    // testMemoryMRUCache
    let cache = cache_of_two();
    assert!(mru(&cache).is_empty());
    for (access, expected) in [
        (0, vec![0]),
        (1, vec![1, 0]),
        (0, vec![0, 1]),
        (2, vec![2, 0]),
    ] {
        cache.spectrum(access, true).unwrap();
        assert_eq!(mru(&cache), expected, "after spectrum {access}");
    }
}

#[test]
fn cache_metadata_and_binary_data_mode() {
    // testModeMetaDataAndBinaryData
    let cache = cache_of_two();
    // metadata-only access does not affect the cache
    assert!(!cache.spectrum(0, false).unwrap().has_binary_data());
    assert!(mru(&cache).is_empty());

    let s = cache.spectrum(1, true).unwrap();
    assert!(Arc::ptr_eq(&s, &cache.spectrum(1, true).unwrap()));
    assert_eq!(mru(&cache), [1]);

    cache.spectrum(2, false).unwrap();
    assert_eq!(mru(&cache), [1]);

    let s = cache.spectrum(3, true).unwrap();
    assert!(Arc::ptr_eq(&s, &cache.spectrum(3, true).unwrap()));
    assert_eq!(mru(&cache), [3, 1]);

    cache.spectrum(2, true).unwrap();
    assert_eq!(mru(&cache), [2, 3]);

    // not in pwiz's test, but its code: a cached spectrum's metadata-only access has no binary
    // data and does not count as a use
    assert!(!cache.spectrum(3, false).unwrap().has_binary_data());
    assert_eq!(mru(&cache), [2, 3]);
}

/// Vendor lists give no precursors at `InstantMetadata`; every window of a spectrum is still written.
#[test]
fn demux_waits_for_the_precursors() {
    let whole = demux_list(simulated_overlap(5, 1, 8), DemuxParams::default());
    let list = crate::tests::StepwiseList(simulated_overlap(5, 1, 8));
    let stepwise = demux_list(Arc::new(list), DemuxParams::default());
    assert!(whole.size() > 5 * 2 * 8 * 3 / 2);
    assert_eq!(stepwise.size(), whole.size());
}

#[test]
fn demux_with_one_window_leaves_the_spectra() {
    let mut msd = tiny();
    msd.run.spectrum_list_ptr = Some(simulated_overlap(1, 0, 8));
    let ((), warnings) = rawbridge_msdata::warning::collect(|| {
        wrap(&mut msd, "demultiplex").unwrap();
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let (before, after) = (simulated_overlap(1, 0, 8), tiny_list(&msd));
    assert_eq!(after.size(), 16);
    for i in 0..16 {
        let (a, b) = (
            before.spectrum(i, true).unwrap(),
            after.spectrum(i, true).unwrap(),
        );
        assert_eq!(a.identity.id, b.identity.id);
        assert_eq!(
            a.get_mz_array().unwrap().data,
            b.get_mz_array().unwrap().data
        );
        assert_eq!(a.precursors.len(), b.precursors.len());
    }
}

/// Instruments record the target of one window with small differences between the cycles.
#[test]
fn demux_keeps_the_edge_windows_of_shifted_targets() {
    let sl = simulated_overlap(5, 1, 8);
    let mut shifted = SpectrumListSimple::default();
    for i in 0..sl.size() {
        let mut s = sl.spectrum(i, true).unwrap();
        for p in &mut Arc::make_mut(&mut s).precursors {
            let target = precursor_target(p).unwrap() + 2e-4 * (i / 12) as f64;
            p.isolation_window
                .set(MS_isolation_window_target_m_z, target, MS_m_z);
        }
        shifted.spectra.push(s);
    }
    let whole = demux_list(sl, DemuxParams::default());
    let shifted = demux_list(Arc::new(shifted), DemuxParams::default());
    assert_eq!(shifted.size(), whole.size());
}
