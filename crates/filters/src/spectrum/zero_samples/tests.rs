//! Ported from pwiz/analysis/common/ZeroSampleFillerTest.cpp, ExtraZeroSamplesFilterTest.cpp and
//! pwiz/analysis/spectrum_processing/SpectrumList_PeakFilterTest.cpp (testZeroSamplesFilter) at ed8dc8a.
//! `full_spectrum_{x,y}.txt` hold those tests' `fullSpectrumRawX/Y` (identical in all three).

use super::*;
use crate::factory::wrap;
use crate::tests::tiny;
use rawbridge_msdata::model::*;

const FULL_X: &str = include_str!("full_spectrum_x.txt");
const FULL_Y: &str = include_str!("full_spectrum_y.txt");

fn parse(a: &str) -> Vec<f64> {
    a.split_whitespace().map(|t| t.parse().unwrap()).collect()
}

#[test]
fn zero_sample_filler() {
    // (zeroSampleCount, xRaw, yRaw, xFilled, yFilled)
    let cases: [(usize, &str, &str, &str, &str); 7] = [
        // test that raw data are preserved
        (
            1,
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
        ),
        // test that array termini are filled and data with no missing samples are preserved
        (
            5,
            "20 21 22 23 24 25 26 27 28 29 30",
            "00 10 20 30 40 50 40 30 20 10 00",
            "16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34",
            "00 00 00 00 00 10 20 30 40 50 40 30 20 10 00 00 00 00 00",
        ),
        // test that array termini and missing samples are filled
        (
            2,
            "20 21 22 23 24       27 28 29 30",
            "00 10 20 10 00       00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28 29 30 31",
            "00 00 10 20 10 00 00 00 00 10 10 00 00",
        ),
        // test that overlapping missing samples are filled only once
        (
            2,
            "20 21 22 23 24    26 27 28 29",
            "00 10 20 10 00    00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28 29 30",
            "00 00 10 20 10 00 00 00 10 10 00 00",
        ),
        // test that isolated raw zero samples don't cause trouble
        (
            2,
            "20 21 22 23 24 25 26 27",
            "00 10 20 10 00 10 10 00",
            "19 20 21 22 23 24 25 26 27 28",
            "00 00 10 20 10 00 10 10 00 00",
        ),
        // test against profiles with different global sample rates
        (
            2,
            "1.000001 1.000002 1.000003                   1000.001 1000.002 1000.003",
            "0        1        0                          0        1        0",
            "1.000000 1.000001 1.000002 1.000003 1.000004 1000.000 1000.001 1000.002 1000.003 1000.004",
            "0        0        1        0        0        0        0        1        0        0",
        ),
        // test against profiles with different local and global sample rates
        (
            2,
            "1.000001 1.000002 1.0000035                    1000.00001 1000.00002 1000.000035",
            "0        1        0                            0          1          0",
            "1.000000 1.000001 1.000002 1.0000035 1.0000050 1000.000 1000.00001 1000.00002 1000.000035 1000.000050",
            "0        0        1        0         0         0        0          1          0           0",
        ),
    ];
    for (n, (count, xr, yr, xt, yt)) in cases.iter().enumerate() {
        let (xf, yf) = zero_sample_fill(&parse(xr), &parse(yr), *count).unwrap();
        let (xt, yt) = (parse(xt), parse(yt));
        assert_eq!(xf.len(), xt.len(), "case {}", n + 1);
        assert_eq!(xf.len(), yf.len(), "case {}", n + 1);
        for j in 0..xf.len() {
            assert!((xf[j] - xt[j]).abs() <= 1e-5, "case {} x[{j}]", n + 1);
            assert!((yf[j] - yt[j]).abs() <= 1e-5, "case {} y[{j}]", n + 1);
        }
    }

    let (x, y) = (parse(FULL_X), parse(FULL_Y));
    assert_eq!(x.len(), y.len());
    for count in 1..100 {
        zero_sample_fill(&x, &y, count).unwrap();
    }

    // pwiz's default count (-1 as size_t) is (int)-1: nothing is inserted
    let (xf, yf) = zero_sample_fill(&x, &y, usize::MAX).unwrap();
    assert_eq!((xf, yf), (x.clone(), y.clone()));
    assert!(zero_sample_fill(&[1.0], &[1.0, 2.0], 1).is_err());
    // pwiz reads outside the arrays here; we fail instead
    assert!(zero_sample_fill(&[1.0], &[5.0], 1).is_err());
    assert_eq!(
        zero_sample_fill(&[1.0], &[5.0], 0).unwrap(),
        (vec![1.0], vec![5.0])
    );
}

#[test]
fn extra_zero_samples_filter() {
    let (x_raw, y_raw) = (parse(FULL_X), parse(FULL_Y));
    let (xp, yp) = remove_extra_zeros(&x_raw, &y_raw, true).unwrap();
    assert_eq!(xp.len(), yp.len());
    assert_eq!(yp[0], 0.0);
    assert_ne!(yp[1], 0.0);
    assert_eq!(yp[yp.len() - 1], 0.0);
    assert_ne!(yp[yp.len() - 2], 0.0);
    assert_eq!(xp[1], x_raw[9]);
    // now verify that an already processed set doesn't change
    let (xp2, yp2) = remove_extra_zeros(&xp, &yp, true).unwrap();
    assert_eq!((&xp2, &yp2), (&xp, &yp));
    // now verify removal of all zeros
    let (xp, yp) = remove_extra_zeros(&x_raw, &y_raw, false).unwrap();
    assert_eq!(xp.len(), yp.len());
    assert_ne!(yp[0], 0.0);
    assert_ne!(yp[1], 0.0);
    assert_ne!(yp[yp.len() - 1], 0.0);
    assert_ne!(yp[yp.len() - 2], 0.0);
    assert_eq!(xp[0], x_raw[9]);

    // help-text examples
    let x = parse("100.1 100.2 100.3 100.4 100.5 100.6");
    let y = parse("1000 0 0 0 0 1030");
    assert_eq!(
        remove_extra_zeros(&x, &y, true).unwrap(),
        (parse("100.1 100.2 100.5 100.6"), parse("1000 0 0 1030"))
    );
    let x = parse("100.1 100.2 100.3 100.4 100.5 100.6 100.7 100.8 100.9 101.0");
    let y = parse("0 0 0 0 0 1030 0 1020 0 0");
    assert_eq!(
        remove_extra_zeros(&x, &y, true).unwrap(),
        (
            parse("100.5 100.6 100.7 100.8 100.9"),
            parse("0 1030 0 1020 0")
        )
    );
    // three or fewer samples are kept as they are
    assert_eq!(
        remove_extra_zeros(&[1.0, 2.0, 3.0], &[0.0, 0.0, 0.0], true).unwrap(),
        (vec![1.0, 2.0, 3.0], vec![0.0; 3])
    );
}

fn peak_filter_test_list() -> (SpectrumListPtr, Vec<f64>) {
    let input_mz = parse(FULL_X);
    let input_intensity = parse(FULL_Y);
    let mut s = Spectrum::default();
    s.set_mz_intensity_arrays(&input_mz, &input_intensity, MS_number_of_detector_counts)
        .unwrap();
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.precursors.resize(1, Precursor::default());
    s.precursors[0]
        .activation
        .set_cv(MS_electron_transfer_dissociation);
    s.precursors[0]
        .selected_ions
        .resize(1, SelectedIon::default());
    s.precursors[0].selected_ions[0].set(MS_selected_ion_m_z, 1000, MS_m_z);
    s.precursors[0].selected_ions[0].set_value(MS_charge_state, 2);
    let mut sl = SpectrumListSimple::default();
    sl.spectra.push(Arc::new(s));
    (Arc::new(sl), input_intensity)
}

#[test]
fn spectrum_list_zero_samples_filter() {
    // SpectrumList_PeakFilterTest.cpp testZeroSamplesFilter
    let (original, input_intensity) = peak_filter_test_list();

    // should be no change if we specify MS3
    let f2 = SpectrumListZeroSamplesFilter::new(
        original.clone(),
        IntegerSet::single(3),
        ZeroSamplesMode::RemoveExtraZeros,
        0,
    );
    let s2 = f2.spectrum(0, true).unwrap();
    assert_eq!(
        s2.get_intensity_array().unwrap().data[9],
        input_intensity[9]
    );
    assert!(s2.data_processing_ptr.is_none());

    let f = SpectrumListZeroSamplesFilter::new(
        original.clone(),
        IntegerSet::single(2),
        ZeroSamplesMode::RemoveExtraZeros,
        0,
    );
    let s = f.spectrum(0, true).unwrap();
    let y = &s.get_intensity_array().unwrap().data;
    assert_eq!(y.len(), s.get_mz_array().unwrap().data.len());
    assert_eq!(y[0], 0.0);
    assert_ne!(y[1], 0.0);
    assert_eq!(y[y.len() - 1], 0.0);
    assert_ne!(y[y.len() - 2], 0.0);
    assert_eq!(y[1], input_intensity[9]);
    assert_eq!(s.default_array_length, y.len());
    let dp = f.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    assert_eq!(m.user_params[0].name, "removed extra zero samples");
    assert!(Arc::ptr_eq(s.data_processing_ptr.as_ref().unwrap(), &dp));

    // now add missing zeros. pwiz's filter edits the SpectrumListSimple's
    // spectrum in place, so its test fills the removeExtra output; feed that
    // output explicitly (our lists are copy-on-write).
    let mut trimmed = SpectrumListSimple::default();
    let mut ts = (*s).clone();
    ts.data_processing_ptr = None;
    trimmed.spectra.push(Arc::new(ts));
    let nzeros = 10;
    let f3 = SpectrumListZeroSamplesFilter::new(
        Arc::new(trimmed),
        IntegerSet::single(2),
        ZeroSamplesMode::AddMissingZeros,
        nzeros,
    );
    let s = f3.spectrum(0, true).unwrap();
    let y = &s.get_intensity_array().unwrap().data;
    assert_eq!(y[0], 0.0);
    assert_eq!(y[1], 0.0);
    assert_eq!(y[y.len() - 1], 0.0);
    assert_eq!(y[y.len() - 2], 0.0);
    assert_eq!(y[nzeros], input_intensity[9]);
    assert_eq!(
        f3.data_processing_ptr()
            .unwrap()
            .processing_methods
            .last()
            .unwrap()
            .user_params[0]
            .name,
        "added missing zero samples"
    );

    // the inner list is not modified
    assert_eq!(
        original
            .spectrum(0, true)
            .unwrap()
            .get_intensity_array()
            .unwrap()
            .data,
        input_intensity
    );
}

#[test]
fn factory_arguments() {
    // centroid spectra lose all zeros; tiny's spectra are profile or centroid
    let mut msd = tiny();
    wrap(&mut msd, "zeroSamples removeExtra").unwrap();
    assert_eq!(msd.count_filters_applied(), 1);
    let mut msd = tiny();
    wrap(&mut msd, "zeroSamples addMissing=5 2").unwrap();
    let mut msd = tiny();
    wrap(&mut msd, "zeroSamples addMissing 1-").unwrap();

    // unknown modes are user errors (the '=' is stripped before the check)
    let mut msd = tiny();
    let e = wrap(&mut msd, "zeroSamples removeExtra=5").unwrap_err();
    assert_eq!(
        e,
        FilterError::user(
            "[SpectrumListFactory::filterCreator_ZeroSamples()] unknown mode \"removeExtra\""
        )
    );
    let e = wrap(&mut msd, "zeroSamples").unwrap_err();
    assert_eq!(
        e,
        FilterError::user("[SpectrumListFactory::filterCreator_ZeroSamples()] unknown mode \"\"")
    );
    // a bad int_set is a runtime error
    let e = wrap(&mut msd, "zeroSamples removeExtra x").unwrap_err();
    assert!(!e.is_user_error());

    assert_eq!(atoi("5"), 5);
    assert_eq!(atoi(" -3x"), -3);
    assert_eq!(atoi("abc"), 0);
    assert_eq!(atoi("99999999999"), i32::MAX);
}

#[test]
fn factory_applies_ms_levels_and_counts() {
    let (original, _) = peak_filter_test_list();
    let mut msd = MSData::new();
    msd.run.spectrum_list_ptr = Some(original.clone());
    wrap(&mut msd, "zeroSamples addMissing=10 2").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let filtered = sl.spectrum(0, true).unwrap();
    let direct = SpectrumListZeroSamplesFilter::new(
        original.clone(),
        IntegerSet::single(2),
        ZeroSamplesMode::AddMissingZeros,
        10,
    )
    .spectrum(0, true)
    .unwrap();
    assert_eq!(
        filtered.get_mz_array().unwrap().data,
        direct.get_mz_array().unwrap().data
    );

    // no count: nothing inserted (pwiz's (int)(size_t)-1)
    let mut msd = MSData::new();
    msd.run.spectrum_list_ptr = Some(original.clone());
    wrap(&mut msd, "zeroSamples addMissing").unwrap();
    let s = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(0, true)
        .unwrap();
    assert_eq!(
        s.get_mz_array().unwrap().data,
        original
            .spectrum(0, true)
            .unwrap()
            .get_mz_array()
            .unwrap()
            .data
    );
}
