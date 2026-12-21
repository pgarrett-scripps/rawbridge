// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ChargeFromIsotopeTest.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.
//
// Test data: test_data.txt, the ten Thermo Q-Exactive cases of that file, one per three lines.

use super::*;
use rawbridge_msdata::model::{MSData, Precursor, Scan, UO_second};

struct Case {
    mz: Vec<f64>,
    intensity: Vec<f64>,
    precursor_mz: f64,
    true_charge: i32,
    ms1_rtime: f64,
    ms2_rtime: f64,
    min_charge: i32,
    max_charge: i32,
    parents_before: i32,
    parents_after: i32,
    half_isolation_width: f64,
    default_min_charge: i32,
    default_max_charge: i32,
}

fn cases() -> Vec<Case> {
    let lines: Vec<&str> = include_str!("test_data.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect();
    let nums = |l: &str| -> Vec<f64> { l.split_whitespace().map(|t| t.parse().unwrap()).collect() };
    lines
        .chunks(3)
        .map(|c| {
            let p = nums(c[2]);
            Case {
                mz: nums(c[0]),
                intensity: nums(c[1]),
                precursor_mz: p[0],
                true_charge: p[1] as i32,
                ms1_rtime: p[2],
                ms2_rtime: p[3],
                min_charge: p[4] as i32,
                max_charge: p[5] as i32,
                parents_before: p[6] as i32,
                parents_after: p[7] as i32,
                half_isolation_width: p[8],
                default_min_charge: p[9] as i32,
                default_max_charge: p[10] as i32,
            }
        })
        .collect()
}

/// The two-spectrum list of the pwiz test: a profile MS1 and an MS2.
fn list_for(t: &Case) -> SpectrumListPtr {
    let mut s_par = Spectrum::default();
    s_par.set_cv(MS_MSn_spectrum);
    s_par.set_value(MS_ms_level, 1);
    s_par.set_cv(MS_profile_spectrum);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, t.ms1_rtime, UO_second);
    scan.set_value(MS_preset_scan_configuration, 1);
    s_par.scan_list.scans.push(scan);
    s_par
        .set_mz_intensity_arrays(&t.mz, &t.intensity, MS_number_of_detector_counts)
        .unwrap();
    s_par.default_array_length = t.mz.len();
    s_par.identity.index = 0;

    let mut s = Spectrum::default();
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.set_cv(MS_profile_spectrum);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, t.ms2_rtime, UO_second);
    scan.set_value(MS_preset_scan_configuration, 2);
    s.scan_list.scans.push(scan);
    s.precursors.push(Precursor::new(t.precursor_mz));
    s.default_array_length = 10; // arbitrary non-zero value to pass the filter
    s.identity.index = 1;

    Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s_par), Arc::new(s)],
        dp: None,
    })
}

fn charges(s: &Spectrum) -> Vec<CVParam> {
    s.precursors[0].selected_ions[0]
        .cv_params
        .iter()
        .filter(|p| p.cvid == MS_charge_state || p.cvid == MS_possible_charge_state)
        .cloned()
        .collect()
}

#[test]
fn charge_from_isotope_test() {
    let mut unassigned = Vec::new();
    for (i, t) in cases().iter().enumerate() {
        let calculator = SpectrumListChargeFromIsotope::new(
            list_for(t),
            t.max_charge,
            t.min_charge,
            t.parents_before,
            t.parents_after,
            t.half_isolation_width,
            t.default_max_charge,
            t.default_min_charge,
        )
        .unwrap_or_else(|e| panic!("case {}: {e}", i + 1));
        let s = calculator.spectrum(1, true).unwrap();
        // pwiz checks every charge term present: MS_charge_state with the true charge
        let found = charges(&s);
        if found.is_empty() {
            unassigned.push(i + 1);
        }
        for p in found {
            assert_eq!(p.cvid, MS_charge_state, "case {}", i + 1);
            assert_eq!(
                p.value_as::<i32>().unwrap(),
                t.true_charge,
                "case {}",
                i + 1
            );
        }
    }
    // Stricter than pwiz, which passes vacuously when no charge is assigned.
    // Case 10 gets no charge; the Windows oracle (msconvert 3.0.26121 on the
    // same data as an mzML file) assigns none either.
    assert_eq!(unassigned, vec![10]);
}

#[test]
fn old_charges_are_moved_to_user_params_and_defaults_apply() {
    let t = &cases()[0];
    let inner = list_for(t);
    // MS2 with an existing charge and no MS1 peaks near the precursor
    let mut s = (*inner.spectrum(1, true).unwrap()).clone();
    s.precursors[0] = Precursor::new(100.0);
    s.precursors[0].selected_ions[0].set_value(MS_charge_state, 3);
    let s_par = inner.spectrum(0, true).unwrap();
    let list: SpectrumListPtr = Arc::new(SpectrumListSimple {
        spectra: vec![s_par, Arc::new(s)],
        dp: None,
    });
    let calc = SpectrumListChargeFromIsotope::new(list.clone(), 8, 1, 2, 0, 1.25, 4, 1).unwrap();
    let out = calc.spectrum(1, true).unwrap();
    let ion = &out.precursors[0].selected_ions[0];
    assert_eq!(ion.user_params[0].name, "old charge state");
    assert_eq!(ion.user_params[0].value, "3");
    let zs: Vec<String> = charges(&out).iter().map(|p| p.value.clone()).collect();
    // charge 1 is never added as a default
    assert_eq!(zs, vec!["2", "3", "4"]);
    assert!(
        charges(&out)
            .iter()
            .all(|p| p.cvid == MS_possible_charge_state)
    );
    // the inner list's spectrum is untouched
    assert_eq!(charges(&list.spectrum(1, true).unwrap()).len(), 1);
    // the MS1 is returned as-is
    assert!(Arc::ptr_eq(
        &calc.spectrum(0, true).unwrap(),
        &list.spectrum(0, true).unwrap()
    ));
}

#[test]
fn no_survey_scan_is_a_runtime_error() {
    let t = &cases()[0];
    let inner = list_for(t);
    let s = inner.spectrum(1, true).unwrap();
    let list: SpectrumListPtr = Arc::new(SpectrumListSimple {
        spectra: vec![s],
        dp: None,
    });
    let e = SpectrumListChargeFromIsotope::new(list, 8, 1, 2, 0, 1.25, 0, 0)
        .err()
        .unwrap();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[SpectrumList_chargeFromIsotope] No survey scan found!"
    );
}

fn create_err(arg: &str) -> FilterError {
    let msd = MSData::default();
    let ctx = FilterContext::new(&msd);
    let inner: SpectrumListPtr = Arc::new(SpectrumListSimple::default());
    create(&ctx, inner, arg).err().unwrap()
}

#[test]
fn factory_argument_errors() {
    let p = "[filterCreator_turbocharger] ";
    let cases = [
        (
            " minCharge",
            format!("{p}= sign required after keyword argument: minCharge"),
        ),
        (
            " useVendorPeaks=true",
            format!("{p}Invalid keyword entered: useVendorPeaks"),
        ),
        (
            " minCharge=x",
            format!("{p}An integer must follow the minCharge argument."),
        ),
        (
            " maxCharge=-1",
            format!("{p}maxCharge must be a positive integer."),
        ),
        (
            " precursorsBefore=-2",
            format!("{p}precursorsBefore must be a positive integer."),
        ),
        (
            " precursorsAfter=a",
            format!("{p}An integer must follow the precursorsAfter argument."),
        ),
        (
            " halfIsoWidth=0",
            format!("{p}halfIsoWidth must be positive."),
        ),
        (
            " halfIsoWidth=w",
            format!("{p}A numeric value must follow the halfIsoWidth argument."),
        ),
        (
            " defaultMinCharge=-1",
            format!("{p}defaultChargeMin must be a positive integer."),
        ),
        (
            " defaultMaxCharge=q",
            format!("{p}An integer must follow the defaultChargeMax argument."),
        ),
        (
            " minCharge=5 maxCharge=4",
            format!("{p}maxCharge must be greater than or equal to minCharge."),
        ),
        (
            " defaultMinCharge=3",
            format!("{p}defaultMaxCharge must be greater than or equal to defaultMinCharge."),
        ),
    ];
    for (arg, msg) in cases {
        let e = create_err(arg);
        assert!(e.is_user_error(), "{arg}");
        assert_eq!(e.what(), msg, "{arg}");
    }
    // keywords are case-insensitive; the empty list has no survey scan (runtime error)
    let e = create_err(" MINCHARGE=2 maxcharge=3 halfIsoWidth=2.5");
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[SpectrumList_chargeFromIsotope] No survey scan found!"
    );
}

#[test]
fn n_choose_k_and_rank_sums() {
    assert_eq!(n_choose_k(40, 5), 658_008);
    assert_eq!(n_choose_k(40, 3), 9880);
    let mut sums = Vec::new();
    enumerate_rank_sums(4, 2, 0, 0, &mut |s| sums.push(s));
    sums.sort();
    assert_eq!(sums, vec![3, 4, 5, 5, 6, 7]);
}
