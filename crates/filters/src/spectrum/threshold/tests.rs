// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PeakFilterTest.cpp
// (testIntensityThresholding) at ed8dc8a (Apache-2.0). See NOTICE.
// Factory, describe and extra-array tests are ours.

use super::ThresholdingByType::*;
use super::ThresholdingOrientation::*;
use super::*;
use crate::factory::wrap;
use crate::integer_set::IntegerSet;
use crate::tests::{edit_tiny_spectrum, tiny};
use rawbridge_msdata::model::*;

type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    ThresholdingByType,
    f64,
    ThresholdingOrientation,
);

/// pwiz `testThresholders`: input m/z, input intensity, output m/z, output
/// intensity, type, threshold, orientation.
const ROWS: &[Row] = &[
    // test empty spectrum
    ("", "", "", "", AbsoluteIntensity, 0.1, MostIntense),
    (
        "",
        "",
        "",
        "",
        FractionOfBasePeakIntensity,
        0.1,
        MostIntense,
    ),
    ("", "", "", "", FractionOfTotalIntensity, 0.1, MostIntense),
    (
        "",
        "",
        "",
        "",
        FractionOfTotalIntensityCutoff,
        0.99,
        MostIntense,
    ),
    ("", "", "", "", Count, 5.0, MostIntense),
    // test one peak spectrum
    ("1", "10", "1", "10", AbsoluteIntensity, 0.1, MostIntense),
    (
        "1",
        "10",
        "1",
        "10",
        FractionOfBasePeakIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1",
        "10",
        "1",
        "10",
        FractionOfTotalIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1",
        "10",
        "1",
        "10",
        FractionOfTotalIntensityCutoff,
        0.99,
        MostIntense,
    ),
    ("1", "10", "1", "10", Count, 5.0, MostIntense),
    // test two peak spectrum with a zero data point
    (
        "1 2",
        "10 0",
        "1",
        "10",
        AbsoluteIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1 2",
        "10 0",
        "1",
        "10",
        FractionOfBasePeakIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1 2",
        "10 0",
        "1",
        "10",
        FractionOfTotalIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1 2",
        "10 0",
        "1",
        "10",
        FractionOfTotalIntensityCutoff,
        0.99,
        MostIntense,
    ),
    ("1 2", "10 0", "1 2", "10 0", Count, 5.0, MostIntense),
    // absolute thresholding, keeping the most intense points
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        AbsoluteIntensity,
        5.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        AbsoluteIntensity,
        10.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        AbsoluteIntensity,
        15.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        AbsoluteIntensity,
        30.0,
        MostIntense,
    ),
    // absolute thresholding, keeping the least intense points
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        AbsoluteIntensity,
        5.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        AbsoluteIntensity,
        10.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        AbsoluteIntensity,
        15.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        AbsoluteIntensity,
        30.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        AbsoluteIntensity,
        50.0,
        LeastIntense,
    ),
    // relative thresholding to the base peak, keeping the most intense peaks
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        FractionOfBasePeakIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        FractionOfBasePeakIntensity,
        0.34,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        FractionOfBasePeakIntensity,
        0.65,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "3",
        "30",
        FractionOfBasePeakIntensity,
        0.67,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        FractionOfBasePeakIntensity,
        1.0,
        MostIntense,
    ),
    // relative thresholding to the base peak, keeping the least intense peaks
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        FractionOfBasePeakIntensity,
        0.1,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        FractionOfBasePeakIntensity,
        0.32,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        FractionOfBasePeakIntensity,
        0.34,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        FractionOfBasePeakIntensity,
        0.67,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        FractionOfBasePeakIntensity,
        1.0,
        LeastIntense,
    ),
    // relative thresholding to total intensity, keeping the most intense peaks
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        FractionOfTotalIntensity,
        0.1,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        FractionOfTotalIntensity,
        0.12,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        FractionOfTotalIntensity,
        0.21,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "3",
        "30",
        FractionOfTotalIntensity,
        0.23,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        FractionOfTotalIntensity,
        0.34,
        MostIntense,
    ),
    // relative thresholding to total intensity, keeping the least intense peaks
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        FractionOfTotalIntensity,
        0.1,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        FractionOfTotalIntensity,
        0.12,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        FractionOfTotalIntensity,
        0.21,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        FractionOfTotalIntensity,
        0.23,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        FractionOfTotalIntensity,
        0.34,
        LeastIntense,
    ),
    // threshold against cumulative total intensity fraction, keeping the most intense peaks (ties are included)
    // intensities:     12  2   2   1   1   1   1   0   0  (TIC 20)
    // cumulative:      12  14  16  17  18  19  20  20  20
    // fraction:        .60 .70 .80 .85 .90 .95 1.0 1.0 1.0
    // at threshold 1.0 ---------------------------^ cut here
    // at threshold .99 ---------------------------^ cut here
    // at threshold .90 ---------------------------^ cut here
    // at threshold .80 -----------^ cut here
    // at threshold .65 -----------^ cut here
    // at threshold .60 ---^ cut here
    // at threshold .15 ---^ cut here
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "2 3 4 6 7 8 9",
        "1 2 1 1 2 12 1",
        FractionOfTotalIntensityCutoff,
        1.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "2 3 4 6 7 8 9",
        "1 2 1 1 2 12 1",
        FractionOfTotalIntensityCutoff,
        0.99,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "2 3 4 6 7 8 9",
        "1 2 1 1 2 12 1",
        FractionOfTotalIntensityCutoff,
        0.90,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "3 7 8",
        "2 2 12",
        FractionOfTotalIntensityCutoff,
        0.80,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "3 7 8",
        "2 2 12",
        FractionOfTotalIntensityCutoff,
        0.65,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "8",
        "12",
        FractionOfTotalIntensityCutoff,
        0.60,
        MostIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "8",
        "12",
        FractionOfTotalIntensityCutoff,
        0.15,
        MostIntense,
    ),
    // threshold against cumulative total intensity fraction, keeping the least intense peaks (ties are included)
    // intensities:     0   0   1   1   1   1   2   2   12 (TIC 20)
    // cumulative:      0   0   1   2   3   4   6   8   20
    // fraction:        0   0   .05 .10 .15 .20 .30 .40 1.0
    // at threshold 1.0 -----------------------------------^ cut here
    // at threshold .45 -----------------------------------^ cut here
    // at threshold .40 -------------------------------^ cut here
    // at threshold .35 -------------------------------^ cut here
    // at threshold .25 -------------------------------^ cut here
    // at threshold .20 -----------------------^ cut here
    // at threshold .01 -----------------------^ cut here
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        FractionOfTotalIntensityCutoff,
        1.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        FractionOfTotalIntensityCutoff,
        0.45,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 3 4 5 6 7 9",
        "0 1 2 1 0 1 2 1",
        FractionOfTotalIntensityCutoff,
        0.40,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 3 4 5 6 7 9",
        "0 1 2 1 0 1 2 1",
        FractionOfTotalIntensityCutoff,
        0.35,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 3 4 5 6 7 9",
        "0 1 2 1 0 1 2 1",
        FractionOfTotalIntensityCutoff,
        0.25,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 4 5 6 9",
        "0 1 1 0 1 1",
        FractionOfTotalIntensityCutoff,
        0.20,
        LeastIntense,
    ),
    (
        "1 2 3 4 5 6 7 8 9",
        "0 1 2 1 0 1 2 12 1",
        "1 2 4 5 6 9",
        "0 1 1 0 1 1",
        FractionOfTotalIntensityCutoff,
        0.15,
        LeastIntense,
    ),
    // keep the <threshold> most intense points, excluding ties
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "3",
        "30",
        Count,
        1.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "3",
        "30",
        Count,
        2.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        Count,
        3.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        Count,
        4.0,
        MostIntense,
    ),
    // keep the <threshold> least intense points, excluding ties
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "",
        "",
        Count,
        1.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        Count,
        2.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        Count,
        3.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        Count,
        4.0,
        LeastIntense,
    ),
    // keep the <threshold> most intense points, including ties
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "3",
        "30",
        CountAfterTies,
        1.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        CountAfterTies,
        2.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "2 3 4",
        "20 30 20",
        CountAfterTies,
        3.0,
        MostIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 3 4 5",
        "10 20 30 20 10",
        CountAfterTies,
        4.0,
        MostIntense,
    ),
    // keep the <threshold> least intense points, including ties
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        CountAfterTies,
        1.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 5",
        "10 10",
        CountAfterTies,
        2.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        CountAfterTies,
        3.0,
        LeastIntense,
    ),
    (
        "1 2 3 4 5",
        "10 20 30 20 10",
        "1 2 4 5",
        "10 20 20 10",
        CountAfterTies,
        4.0,
        LeastIntense,
    ),
];

/// pwiz `parseDoubleArray`.
fn parse(s: &str) -> Vec<f64> {
    s.split_whitespace().map(|t| t.parse().unwrap()).collect()
}

fn one_spectrum_list(ms_level: i32, mz: &[f64], intensity: &[f64]) -> SpectrumListPtr {
    let mut s = Spectrum::default();
    s.set(MS_ms_level, ms_level, CVID_Unknown);
    s.set_mz_intensity_arrays(mz, intensity, MS_number_of_detector_counts)
        .unwrap();
    let mut sl = SpectrumListSimple::default();
    sl.spectra.push(Arc::new(s));
    Arc::new(sl)
}

#[test]
fn intensity_thresholding() {
    // default msLevelsToThreshold should include all levels
    for (i, &(in_mz, in_int, out_mz, out_int, by_type, threshold, orientation)) in
        ROWS.iter().enumerate()
    {
        let list = one_spectrum_list(2, &parse(in_mz), &parse(in_int));
        let filter = ThresholdFilter::with_all_levels(by_type, threshold, orientation);
        let thresholder = SpectrumListPeakFilter::new(list, Box::new(filter));
        let s = thresholder.spectrum(0, true).unwrap();
        let (out_mz, out_int) = (parse(out_mz), parse(out_int));
        assert_eq!(s.default_array_length, out_mz.len(), "row {i}");
        assert_eq!(s.get_mz_array().unwrap().data, out_mz, "row {i}");
        assert_eq!(s.get_intensity_array().unwrap().data, out_int, "row {i}");
    }

    // test that msLevelsToThreshold actually works
    for (i, &(in_mz, in_int, _, _, by_type, threshold, orientation)) in ROWS.iter().enumerate() {
        let (in_mz, in_int) = (parse(in_mz), parse(in_int));
        let list = one_spectrum_list(1, &in_mz, &in_int);
        let filter = ThresholdFilter::new(by_type, threshold, orientation, IntegerSet::single(2));
        let thresholder = SpectrumListPeakFilter::new(list, Box::new(filter));
        let s = thresholder.spectrum(0, true).unwrap();
        assert_eq!(s.default_array_length, in_mz.len(), "row {i}");
        assert_eq!(s.get_mz_array().unwrap().data, in_mz, "row {i}");
        assert_eq!(s.get_intensity_array().unwrap().data, in_int, "row {i}");
    }
}

#[test]
fn count_threshold_is_rounded() {
    let f = ThresholdFilter::with_all_levels(Count, 2.5, MostIntense);
    assert_eq!(f.threshold, 3.0);
    let f = ThresholdFilter::with_all_levels(CountAfterTies, 1.4, MostIntense);
    assert_eq!(f.threshold, 1.0);
    let f = ThresholdFilter::with_all_levels(AbsoluteIntensity, 2.5, MostIntense);
    assert_eq!(f.threshold, 2.5);
}

#[test]
fn count_zero_clears_everything() {
    let list = one_spectrum_list(2, &[1.0, 2.0], &[3.0, 4.0]);
    let f = ThresholdFilter::with_all_levels(Count, 0.0, MostIntense);
    let s = SpectrumListPeakFilter::new(list, Box::new(f))
        .spectrum(0, true)
        .unwrap();
    assert_eq!(s.default_array_length, 0);
    assert!(s.get_mz_array().unwrap().data.is_empty());
    assert!(s.get_intensity_array().unwrap().data.is_empty());
}

/// The command line cannot give NaN; a library caller can.
#[test]
fn nan_count_is_an_error() {
    for by_type in [Count, CountAfterTies] {
        let list = one_spectrum_list(1, &[1.0], &[3.0]);
        let f = ThresholdFilter::with_all_levels(by_type, f64::NAN, MostIntense);
        let e = SpectrumListPeakFilter::new(list, Box::new(f))
            .spectrum(0, true)
            .unwrap_err();
        assert!(
            e.to_string().contains("count threshold"),
            "{by_type:?}: {e}"
        );
    }
}

#[test]
fn processing_method_user_param() {
    // pwiz describe(): one userParam named by type and orientation, value lexical_cast<string>(threshold)
    let cases = [
        (
            "count 10 most-intense",
            "most intense count (excluding ties at the threshold)",
            "10",
        ),
        (
            "count-after-ties 9.6 least-intense",
            "least intense count (including ties at the threshold)",
            "10",
        ),
        (
            "absolute 1.5 most-intense",
            "absolute intensity greater than",
            "1.5",
        ),
        (
            "bpi-relative 0.1 least-intense",
            "with less intensity relative to BPI",
            "0.10000000000000001",
        ),
        (
            "tic-relative 0.25 most-intense",
            "with greater intensity relative to TIC",
            "0.25",
        ),
        (
            "tic-cutoff 0.9 least-intense 2",
            "least intense TIC cutoff",
            "0.90000000000000002",
        ),
    ];
    for (arg, name, value) in cases {
        let mut msd = tiny();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let before = sl.data_processing_ptr().unwrap().processing_methods.len();
        wrap(&mut msd, &format!("threshold {arg}")).unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        assert_eq!(dp.processing_methods.len(), before + 1, "{arg}");
        let m = dp.processing_methods.last().unwrap();
        assert!(m.cv_params.is_empty(), "{arg}");
        assert_eq!(m.user_params.len(), 1, "{arg}");
        assert_eq!(m.user_params[0].name, name, "{arg}");
        assert_eq!(m.user_params[0].value, value, "{arg}");
    }
}

#[test]
fn factory_ms_levels() {
    // tiny: s19 (MS1) has 15 points, s20 (MS2) 10 points with intensity falling with m/z
    let mut msd = tiny();
    wrap(&mut msd, "threshold count 2 most-intense 2").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.spectrum(0, true).unwrap().default_array_length, 15);
    let s20 = sl.spectrum(1, true).unwrap();
    assert_eq!(s20.default_array_length, 2);
    assert_eq!(s20.get_mz_array().unwrap().data, vec![0.0, 2.0]);

    let mut msd = tiny();
    wrap(&mut msd, "threshold count 2 most-intense").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.spectrum(0, true).unwrap().default_array_length, 2);
    assert_eq!(sl.spectrum(1, true).unwrap().default_array_length, 2);
}

#[test]
fn factory_errors() {
    let mut msd = tiny();
    assert_eq!(
        wrap(&mut msd, "threshold bogus 5 most-intense").unwrap_err(),
        FilterError::user("unknown ThresholdFilter type bogus")
    );
    assert_eq!(
        wrap(&mut msd, "threshold count 5 sideways").unwrap_err(),
        FilterError::user("unknown ThresholdFilter orientation sideways")
    );
    // a threshold that does not parse leaves the orientation unread
    assert_eq!(
        wrap(&mut msd, "threshold count x most-intense").unwrap_err(),
        FilterError::user("unknown ThresholdFilter orientation ")
    );
    assert_eq!(
        wrap(&mut msd, "threshold").unwrap_err(),
        FilterError::user("unknown ThresholdFilter type ")
    );
    // IntegerSet syntax errors are runtime errors and come first
    let e = wrap(&mut msd, "threshold bogus 5 most-intense a-b").unwrap_err();
    assert!(!e.is_user_error(), "{e:?}");
}

#[test]
fn missing_arrays_fail_closed() {
    let mut s = Spectrum::default();
    s.set(MS_ms_level, 1, CVID_Unknown);
    s.default_array_length = 3;
    let mut sl = SpectrumListSimple::default();
    sl.spectra.push(Arc::new(s));
    let f = ThresholdFilter::with_all_levels(AbsoluteIntensity, 1.0, MostIntense);
    let pf = SpectrumListPeakFilter::new(Arc::new(sl), Box::new(f));
    assert!(pf.spectrum(0, true).is_err());
}

fn extra_array(cvid: CVID, data: Vec<f64>) -> BinaryDataArrayPtr {
    let mut a = BinaryDataArray::default();
    a.set(cvid, "", CVID_Unknown);
    a.data = data;
    Arc::new(a)
}

#[test]
fn extra_arrays_follow_pwiz_set_xy_plus_pairs() {
    // pwiz writes element 0 = (last kept point's extra value) + 1 and zeros elsewhere
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 0, |s| {
        let n = s.default_array_length;
        s.binary_data_array_ptrs.push(extra_array(
            MS_mean_ion_mobility_array,
            (0..n).map(|i| 100.0 + i as f64).collect(),
        ));
        // shorter arrays are not extra arrays and are left alone
        s.binary_data_array_ptrs
            .push(extra_array(MS_time_array, vec![7.0, 8.0]));
    });
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let original = inner.spectrum(0, true).unwrap();
    wrap(&mut msd, "threshold count 3 most-intense").unwrap();
    let s = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(0, true)
        .unwrap();
    // s19: m/z 0..14, intensity 15..1; the 3 most intense are m/z 0,1,2
    assert_eq!(s.get_mz_array().unwrap().data, vec![0.0, 1.0, 2.0]);
    assert_eq!(
        s.get_intensity_array().unwrap().data,
        vec![15.0, 14.0, 13.0]
    );
    let im = s
        .get_array_by_cvid(MS_mean_ion_mobility_array, false)
        .unwrap();
    assert_eq!(im.data, vec![103.0, 0.0, 0.0]);
    let time = s.get_array_by_cvid(MS_time_array, false).unwrap();
    assert_eq!(time.data, vec![7.0, 8.0]);
    // the inner list is not modified
    assert_eq!(
        inner.spectrum(0, true).unwrap().binary_data_array_ptrs[2].data,
        original.binary_data_array_ptrs[2].data
    );
}
