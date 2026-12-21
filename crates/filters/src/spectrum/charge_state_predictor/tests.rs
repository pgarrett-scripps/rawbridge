// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ChargeStateCalculatorTest.cpp
// and SpectrumListFactoryTest.cpp (testWrapChargeStatePredictor) at ed8dc8a (Apache-2.0). See NOTICE.

use super::*;
use crate::factory::wrap;
use rawbridge_msdata::model::*;

mod test_cases;

/// pwiz `TestChargeStateCalculator`.
pub struct Case {
    mz: &'static str,
    intensity: &'static str,
    charge_states: &'static str,
    activation: &'static str,
    precursor_mz: f64,
    override_existing: bool,
    min_multiple_charge: i32,
    max_multiple_charge: i32,
    singly_charged_fraction: f64,
    expected: &'static str,
    max_known_charge: i32,
    make_ms2: bool,
}

fn parse(text: &str) -> Vec<f64> {
    text.split_whitespace()
        .map(|t| f64::lexical_cast(t).unwrap())
        .collect()
}

/// pwiz `CVTranslator::translate` for the activation names the test uses.
fn activation_term(name: &str) -> CVID {
    match name {
        "CID" => MS_collision_induced_dissociation,
        "ETD" => MS_ETD,
        _ => panic!("unknown activation {name}"),
    }
}

fn single_spectrum_list(t: &Case) -> SpectrumListPtr {
    let mut s = Spectrum::default();
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.set_mz_intensity_arrays(
        &parse(t.mz),
        &parse(t.intensity),
        MS_number_of_detector_counts,
    )
    .unwrap();
    s.precursors.push(Precursor::new(t.precursor_mz));
    let input = parse(t.charge_states);
    let term = if input.len() > 1 {
        MS_possible_charge_state
    } else {
        MS_charge_state
    };
    for z in input {
        s.precursors[0].selected_ions[0]
            .cv_params
            .push(CVParam::with_value(term, z as i32));
    }
    for a in t.activation.split(' ').filter(|a| !a.is_empty()) {
        s.precursors[0].activation.set_cv(activation_term(a));
    }
    let mut sl = SpectrumListSimple::default();
    s.identity.index = 0;
    sl.spectra.push(Arc::new(s));
    Arc::new(sl)
}

/// SpectrumList_ChargeStateCalculatorTest.cpp `test()`.
#[test]
fn charge_state_calculator_cases() {
    let mut failures = Vec::new();
    for (i, t) in test_cases::CASES.iter().enumerate() {
        let calculator = SpectrumListChargeStateCalculator::new(
            single_spectrum_list(t),
            t.override_existing,
            t.max_multiple_charge,
            t.min_multiple_charge,
            t.singly_charged_fraction,
            t.max_known_charge,
            t.make_ms2,
        );
        let expected: Vec<i32> = parse(t.expected).iter().map(|&z| z as i32).collect();
        let expected_term = if expected.len() > 1 {
            MS_possible_charge_state
        } else {
            MS_charge_state
        };
        let s = calculator.spectrum(0, true).unwrap();
        let charges: Vec<(CVID, i32)> = s.precursors[0].selected_ions[0]
            .cv_params
            .iter()
            .filter(|p| p.cvid == MS_charge_state || p.cvid == MS_possible_charge_state)
            .map(|p| (p.cvid, p.value_as::<i32>().unwrap()))
            .collect();
        let ok = !charges.is_empty()
            && charges
                .iter()
                .all(|&(cvid, z)| cvid == expected_term && expected.contains(&z));
        if !ok {
            failures.push(format!(
                "case {}: expected {:?} as {:?}, got {charges:?}",
                i + 1,
                expected,
                expected_term
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn old_charge_state_user_param() {
    let t = &test_cases::CASES[0]; // override existing "1"
    let calculator =
        SpectrumListChargeStateCalculator::new(single_spectrum_list(t), true, 3, 2, 0.9, 0, false);
    let s = calculator.spectrum(0, true).unwrap();
    let si = &s.precursors[0].selected_ions[0];
    assert_eq!(si.user_param("old charge state").value, "1");
    assert_eq!(si.cv_param(MS_charge_state).value, "1");
    // the inner list's spectrum is unchanged, no processing method is added
    let inner = calculator.base.inner.spectrum(0, true).unwrap();
    assert!(inner.precursors[0].selected_ions[0].user_params.is_empty());
    assert!(s.data_processing_ptr.is_none());
}

/// SpectrumListFactoryTest.cpp `testWrapChargeStatePredictor`.
#[test]
fn wrap_charge_state_predictor() {
    let mut msd = crate::tests::tiny();
    wrap(
        &mut msd,
        "chargeStatePredictor overrideExistingCharge=false maxMultipleCharge=3 minMultipleCharge=2 singleChargeFractionTIC=0.9 maxKnownCharge=4 makeMS2=true",
    )
    .unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 5);
    for i in 0..sl.size() {
        sl.spectrum(i, true).unwrap();
    }
}

#[test]
fn factory_errors() {
    let mut msd = crate::tests::tiny();
    let e = wrap(&mut msd, "chargeStatePredictor maxMultipleCharge=4 foo").unwrap_err();
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[chargeStatePredictor] unhandled text remaining in argument string: \"foo\""
    );
    let mut msd = crate::tests::tiny();
    // LocaleBool: only true/false
    let e = wrap(&mut msd, "chargeStatePredictor makeMS2=1").unwrap_err();
    assert!(!e.is_user_error());
}
