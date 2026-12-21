// Ported from ProteoWizard pwiz/analysis/spectrum_processing/MS2DeisotoperTest.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

use super::*;
use crate::factory::wrap;
use rawbridge_msdata::model::*;

fn parse(text: &str) -> Vec<f64> {
    text.split_whitespace()
        .map(|t| f64::lexical_cast(t).unwrap())
        .collect()
}

fn ms2(mz: &str, intensity: &str) -> SpectrumPtr {
    let mut s = Spectrum::default();
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.precursors.push(Precursor::new(100.0)); // dummy precursor m/z
    let (m, i) = (parse(mz), parse(intensity));
    s.set_mz_intensity_arrays(&m, &i, MS_number_of_detector_counts)
        .unwrap();
    s.default_array_length = m.len();
    Arc::new(s)
}

fn list(spectra: Vec<SpectrumPtr>) -> SpectrumListPtr {
    let mut sl = SpectrumListSimple::default();
    for (i, mut s) in spectra.into_iter().enumerate() {
        Arc::make_mut(&mut s).identity.index = i;
        sl.spectra.push(s);
    }
    Arc::new(sl)
}

fn run(config: Config, spectra: Vec<SpectrumPtr>) -> Vec<(Vec<f64>, Vec<f64>)> {
    let filtered = SpectrumListPeakFilter::new(list(spectra), Box::new(MS2Deisotoper::new(config)));
    (0..filtered.size())
        .map(|i| {
            let s = filtered.spectrum(i, true).unwrap();
            let m = s.get_mz_array().unwrap().data.clone();
            let n = s.get_intensity_array().unwrap().data.clone();
            assert_eq!(s.default_array_length, m.len());
            (m, n)
        })
        .collect()
}

fn assert_close(a: &[f64], b: &[f64]) {
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() <= 1e-5, "{a:?} vs {b:?}");
    }
}

/// MS2DeisotoperTest.cpp `test()`: Poisson mode, charges 1-3.
#[test]
fn poisson_gold_standard() {
    let input = [
        ("300.0 302.1 303.11 304.12 305.20", "1.0 85.0 15.0 3.0 3.0"),
        ("299.5 300.01 300.52 301.03", "10.0 75.0 25.0 40.0"),
        (
            "302.1 302.435 302.77 302.94 303.11",
            "61.0 31.0 8.0 45.0 40.0",
        ),
    ];
    let gold = [
        ("300.0 302.1 305.20", "1.0 85.0 3.0"),
        ("299.5 300.01 301.03", "10.0 75.0 40.0"),
        ("302.1 302.94 303.11", "61.0 45.0 40.0"),
    ];
    let config = Config {
        matching_tolerance: 0.5,
        hires: false,
        poisson: true,
        max_charge: 3,
        min_charge: 1,
    };
    let out = run(config, input.iter().map(|(m, i)| ms2(m, i)).collect());
    for ((m, i), (gm, gi)) in out.iter().zip(gold) {
        assert_close(m, &parse(gm));
        assert_close(i, &parse(gi));
    }
}

#[test]
fn markey_low_res() {
    // 500 (most intense) removes everything in (500-0.5, 502.5); 600 is kept
    let out = run(
        Config::default(),
        vec![ms2(
            "499.4 499.6 500.0 501.0 502.4 502.6 600.0",
            "5 1 100 50 20 7 30",
        )],
    );
    assert_eq!(out[0].0, vec![499.4, 500.0, 502.6, 600.0]);
    assert_eq!(out[0].1, vec![5.0, 100.0, 7.0, 30.0]);
}

#[test]
fn markey_hi_res() {
    // hi_res only looks to the right and only removes less intense points
    let config = Config {
        hires: true,
        ..Config::default()
    };
    let out = run(
        config,
        vec![ms2(
            "499.9 500.0 500.5 501.0 502.4 503.0",
            "5 100 200 50 20 7",
        )],
    );
    // 500.5 (200) removes 501.0 and 502.4; 500.0 (100) keeps 500.5 (more intense)
    assert_eq!(out[0].0, vec![499.9, 500.0, 500.5, 503.0]);
    assert_eq!(out[0].1, vec![5.0, 100.0, 200.0, 7.0]);
}

#[test]
fn ms1_and_precursorless_untouched() {
    let mut ms1 = (*ms2("500 501", "10 5")).clone();
    ms1.set_value(MS_ms_level, 1);
    let mut no_precursor = (*ms2("500 501", "10 5")).clone();
    no_precursor.precursors.clear();
    let out = run(
        Config::default(),
        vec![Arc::new(ms1), Arc::new(no_precursor)],
    );
    assert_eq!(out[0].0.len(), 2);
    assert_eq!(out[1].0.len(), 2);
}

fn wrap_tiny(arg: &str) -> std::result::Result<MSData, FilterError> {
    let mut msd = crate::tests::tiny();
    wrap(&mut msd, arg)?;
    Ok(msd)
}

#[test]
fn factory_arguments() {
    for ok in [
        "MS2Deisotope",
        "MS2Deisotope hi_res",
        "MS2Deisotope hi_res 0.01",
        "MS2Deisotope hi_res mzTol=0.01",
        "MS2Deisotope Poisson",
        "MS2Deisotope poisson minCharge=2 maxCharge=4",
        "MS2Deisotope Poisson mzTol=0.3",
    ] {
        let msd = wrap_tiny(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
        assert_eq!(sl.size(), 5);
        for i in 0..sl.size() {
            sl.spectrum(i, true).unwrap();
        }
    }
    for (bad, msg) in [
        (
            "MS2Deisotope foo",
            "[filterCreator_MS2Deisotope] Invalid keyword entered: foo",
        ),
        (
            "MS2Deisotope Poisson 0.01",
            "[filterCreator_MS2Deisotope] = sign required after keyword argument: 0.01",
        ),
        (
            "MS2Deisotope hi_res mzTol=0.01 0.02",
            "[filterCreator_MS2Deisotope] = sign required after keyword argument: 0.02",
        ),
        (
            "MS2Deisotope Poisson minCharge=x",
            "[filterCreator_MS2Deisotope] An integer must follow the minCharge argument.",
        ),
        (
            "MS2Deisotope Poisson maxCharge=-1",
            "[filterCreator_MS2Deisotope] maxCharge must be a positive integer.",
        ),
        (
            "MS2Deisotope hi_res mzTol=-1",
            "[filterCreator_MS2Deisotope] mzTol must be a positive.",
        ),
        (
            "MS2Deisotope Poisson minCharge=4",
            "[filterCreator_MS2Deisotope] minCharge must be less than maxCharge.",
        ),
        (
            "MS2Deisotope Poisson charge=4",
            "[filterCreator_MS2Deisotope] Invalid keyword entered: charge",
        ),
    ] {
        let e = wrap_tiny(bad).err().unwrap_or_else(|| panic!("{bad}"));
        assert!(e.is_user_error(), "{bad}");
        assert_eq!(e.what(), msg);
    }
}

#[test]
fn factory_tolerance_default_is_half_dalton_even_in_hi_res() {
    // pwiz builds MZTolerance(hires ? 0.01 : 0.5) before reading hi_res
    let inner = list(vec![ms2("500.0 502.3", "100 50")]);
    let msd_list = create(&FilterContext::new(&MSData::new()), inner, " hi_res").unwrap();
    let s = msd_list.spectrum(0, true).unwrap();
    // 502.3 - 500.0 < 2.0 + 0.5, so it is removed; with 0.01 it would be kept
    assert_eq!(s.get_mz_array().unwrap().data, vec![500.0]);
}
