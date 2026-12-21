//! Ported from pwiz/analysis/spectrum_processing/SpectrumList_PeakFilterTest.cpp
//! (testPrecursorMassRemoval) and SpectrumListFactoryTest.cpp (testWrapETDFilter) at ed8dc8a.

use super::*;
use crate::factory::wrap;
use crate::tests::tiny;
use rawbridge_msdata::model::*;

const PRECURSOR_CHARGE: i32 = 3;
const PRECURSOR_MZ: f64 = 445.34;

fn parse(a: &str) -> Vec<f64> {
    a.split_whitespace().map(|t| t.parse().unwrap()).collect()
}

struct Case {
    input_mz: &'static str,
    input_intensity: &'static str,
    output_mz: &'static str,
    output_intensity: &'static str,
    matching_tolerance: f64,
    use_ppm: bool,
    has_charge: bool,
    remove_precursor: bool,
    remove_reduced_charge_precursors: bool,
    remove_neutral_loss_precursors: bool,
    blanket_removal_of_neutral_loss: bool,
}

const MZ_A: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 445.34 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_A: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 150 160 170 180 190 200 210 220 230 240 250 260 270 280";
const MZ_B: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 445.34 445.35 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_B: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 150 160 170 180 190 200 210 220 230 240 250 260 270 280 290";
const MZ_B_OUT: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_B_OUT: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 170 180 190 200 210 220 230 240 250 260 270 280 290";
const MZ_C: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 445.34 668.01 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_C: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 150 155 160 170 180 190 200 210 220 230 240 250 260 270 280";
const MZ_C_OUT_KEEP_PRECURSOR: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 445.34 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_C_OUT_KEEP_PRECURSOR: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 150 160 170 180 190 200 210 220 230 240 250 260 270 280";
const MZ_C_OUT: &str = "100 110 120 130 415.8215 422.337 422.8295 423.3215 427.3295 427.8215 428.3135 429.327 431.3425 436.3345 831.632 844.674 845.659 846.643 854.659 855.643 856.627 858.654 862.685 872.669 873.653 890.68 1000.0";
const INT_C_OUT: &str = "10 20 30 40 50 60 70 80 90 100 110 120 130 140 160 170 180 190 200 210 220 230 240 250 260 270 280";

const fn case(
    input_mz: &'static str,
    input_intensity: &'static str,
    output_mz: &'static str,
    output_intensity: &'static str,
    matching_tolerance: f64,
    flags: [bool; 6],
) -> Case {
    Case {
        input_mz,
        input_intensity,
        output_mz,
        output_intensity,
        matching_tolerance,
        use_ppm: flags[0],
        has_charge: flags[1],
        remove_precursor: flags[2],
        remove_reduced_charge_precursors: flags[3],
        remove_neutral_loss_precursors: flags[4],
        blanket_removal_of_neutral_loss: flags[5],
    }
}

const CASES: [Case; 7] = [
    // do nothing
    case(MZ_A, INT_A, MZ_A, INT_A, 0.1234, [false; 6]),
    // remove precursor only
    case(
        MZ_B,
        INT_B,
        MZ_B_OUT,
        INT_B_OUT,
        0.1234,
        [false, true, true, false, false, false],
    ),
    // remove precursor without charge state
    case(
        MZ_B,
        INT_B,
        MZ_B_OUT,
        INT_B_OUT,
        0.1234,
        [false, false, true, false, false, false],
    ),
    // remove charge reduced precursors only
    case(
        MZ_C,
        INT_C,
        MZ_C_OUT_KEEP_PRECURSOR,
        INT_C_OUT_KEEP_PRECURSOR,
        0.1234,
        [false, true, false, true, false, false],
    ),
    // remove precursor and charge reduced precursors
    case(
        MZ_C,
        INT_C,
        MZ_C_OUT,
        INT_C_OUT,
        0.1234,
        [false, true, true, true, false, false],
    ),
    // remove precursor charge reduced precursors, and neutral losses
    case(
        "100 120 445.34 667.51 668.01 1335.02 1336.02 1400.",
        "10 20 30 40 50 60 70 80",
        "100 120",
        "10 20",
        0.01,
        [false, true, true, true, true, false],
    ),
    // ... -- blanket removal of neutral losses (60 Da window)
    case(
        "100 120 445.34 667.51 668.01 1335.02 1336.02 1400.",
        "10 20 30 40 50 60 70 80",
        "100 120",
        "10 20",
        0.01,
        [false, true, true, true, true, true],
    ),
];

fn etd_spectrum(mz: &[f64], intensity: &[f64], has_charge: bool) -> Spectrum {
    let mut s = Spectrum::default();
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.set_mz_intensity_arrays(mz, intensity, MS_number_of_detector_counts)
        .unwrap();
    s.precursors.resize(1, Precursor::default());
    s.precursors[0]
        .activation
        .set_cv(MS_electron_transfer_dissociation);
    s.precursors[0]
        .selected_ions
        .resize(1, SelectedIon::default());
    s.precursors[0].selected_ions[0].set(MS_selected_ion_m_z, PRECURSOR_MZ, MS_m_z);
    if has_charge {
        s.precursors[0].selected_ions[0].set_value(MS_charge_state, PRECURSOR_CHARGE);
    }
    s
}

fn filtered(s: Spectrum, config: PrecursorMassFilterConfig) -> SpectrumPtr {
    let mut sl = SpectrumListSimple::default();
    sl.spectra.push(Arc::new(s));
    SpectrumListPeakFilter::new(
        Arc::new(sl),
        Box::new(PrecursorMassFilter { params: config }),
    )
    .spectrum(0, true)
    .unwrap()
}

#[test]
fn precursor_mass_removal() {
    for (n, t) in CASES.iter().enumerate() {
        let s = etd_spectrum(&parse(t.input_mz), &parse(t.input_intensity), t.has_charge);
        let tol = MzTolerance::new(
            t.matching_tolerance,
            if t.use_ppm { MzUnits::Ppm } else { MzUnits::Mz },
        );
        let config = PrecursorMassFilterConfig::new(
            tol,
            t.remove_precursor,
            t.remove_reduced_charge_precursors,
            t.blanket_removal_of_neutral_loss,
            if t.remove_neutral_loss_precursors {
                DEFAULT_NEUTRAL_LOSS_FORMULAE.len()
            } else {
                0
            },
        );
        let f = filtered(s, config);
        let (out_mz, out_int) = (parse(t.output_mz), parse(t.output_intensity));
        let mz = &f.get_mz_array().unwrap().data;
        let int = &f.get_intensity_array().unwrap().data;
        assert_eq!(mz.len(), out_mz.len(), "case {n}");
        assert_eq!(int.len(), out_int.len(), "case {n}");
        for i in 0..out_mz.len() {
            assert!((mz[i] - out_mz[i]).abs() <= 0.001, "case {n} mz[{i}]");
            assert!((int[i] - out_int[i]).abs() <= 0.001, "case {n} int[{i}]");
        }
    }
}

#[test]
fn chemistry_and_describe() {
    // pwiz Formula("H2O1").monoisotopicMass(), Formula("C9H9N1")
    assert!((formula_monoisotopic_mass("H2O1") - 18.0105646863).abs() < 1e-9);
    assert!((formula_monoisotopic_mass("C9H9N1") - 131.0734992941).abs() < 1e-9);
    assert!((formula_monoisotopic_mass("C3H6S1") - 74.0190208826).abs() < 1e-9);
    // [M+3H]3+ at 445.34 -> neutral 1333.998..., 2+ charge-reduced at 667.0+
    let neutral = ion_neutral_mass(445.34, 3);
    assert!((neutral - (445.34 * 3.0 - 3.0 * PROTON)).abs() < 1e-12);
    assert!((ion_mz(neutral, 3, 1) - (neutral + 3.0 * PROTON + ELECTRON) / 2.0).abs() < 1e-12);

    let config =
        PrecursorMassFilterConfig::new(MzTolerance::new(3.1, MzUnits::Mz), true, true, true, 25);
    assert!(config.neutral_loss_species.is_empty()); // blanket filtering uses no species
    let mut m = ProcessingMethod::default();
    PrecursorMassFilter { params: config }.describe(&mut m);
    assert!(m.has_cv_param(MS_data_filtering));
    let ups: Vec<(&str, &str)> = m
        .user_params
        .iter()
        .map(|u| (u.name.as_str(), u.value.as_str()))
        .collect();
    assert_eq!(
        ups,
        [
            ("remove precursor", "1"),
            ("filter charge reduced precursors", "1"),
            ("remove neutral loss masses", "0"),
            ("blanket removal of neutral loss masses", "1"),
            ("matching tolerance", "3.1mz")
        ]
    );
}

#[test]
fn skips_non_etd_and_multiple_charges() {
    let mz = parse("100 120 445.34 667.51 668.01");
    let int = parse("1 2 3 4 5");
    let config = || {
        PrecursorMassFilterConfig::new(MzTolerance::new(0.01, MzUnits::Mz), true, true, true, 25)
    };
    // CID activation: untouched
    let mut s = etd_spectrum(&mz, &int, true);
    s.precursors[0].activation = Activation::default();
    s.precursors[0]
        .activation
        .set_cv(MS_collision_induced_dissociation);
    assert_eq!(filtered(s, config()).get_mz_array().unwrap().data, mz);
    // two charged selected ions: untouched
    let mut s = etd_spectrum(&mz, &int, true);
    let si = s.precursors[0].selected_ions[0].clone();
    s.precursors[0].selected_ions.push(si);
    assert_eq!(filtered(s, config()).get_mz_array().unwrap().data, mz);
    // MS1: untouched
    let mut s = etd_spectrum(&mz, &int, true);
    s.set_value(MS_ms_level, 1);
    assert_eq!(filtered(s, config()).get_mz_array().unwrap().data, mz);
}

#[test]
fn wrap_etd_filter() {
    // testWrapETDFilter: the parser accepts every argument form
    let mut msd = tiny();
    for f in [
        "ETDFilter",
        "ETDFilter true",
        "ETDFilter true true",
        "ETDFilter true true false",
        "ETDFilter true true false false",
        "ETDFilter true true false false 50.0 PPM",
    ] {
        wrap(&mut msd, f).unwrap();
    }
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    for i in 0..sl.size() {
        sl.spectrum(i, true).unwrap();
    }
    let dp = sl.data_processing_ptr().unwrap();
    let last = dp.processing_methods.last().unwrap();
    let values: Vec<&str> = last.user_params.iter().map(|u| u.value.as_str()).collect();
    assert_eq!(values, ["1", "1", "0", "0", "50ppm"]);
    // removeNeutralLoss without blanket removal uses the 25 species
    let mut msd = tiny();
    wrap(&mut msd, "ETDFilter 1 1 1 0 0.5 mz").unwrap();
    let dp = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .data_processing_ptr()
        .unwrap();
    let values: Vec<String> = dp
        .processing_methods
        .last()
        .unwrap()
        .user_params
        .iter()
        .map(|u| u.value.clone())
        .collect();
    assert_eq!(values, ["1", "1", "1", "0", "0.5mz"]);
    // a bad tolerance is a runtime error
    let mut msd = tiny();
    let e = wrap(&mut msd, "ETDFilter true true true true 5 furlongs").unwrap_err();
    assert_eq!(
        e,
        crate::error::FilterError::runtime(
            "[MZTolerance::operator>>] Unable to parse units: furlongs"
        )
    );
    let e = wrap(&mut msd, "ETDFilter true true true true ").unwrap_err();
    assert!(!e.is_user_error());
}
