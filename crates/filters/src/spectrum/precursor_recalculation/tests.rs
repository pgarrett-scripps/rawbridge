// Ported from ProteoWizard pwiz/analysis/spectrum_processing/PrecursorRecalculatorDefaultTest.cpp,
// SpectrumList_PrecursorRecalculatorTest.cpp, pwiz/analysis/peakdetect/PeakFamilyDetectorFTTest.cpp,
// pwiz/utility/chemistry/IsotopeCalculatorTest.cpp, IsotopeEnvelopeEstimatorTest.cpp and
// pwiz/data/misc/CalibrationParametersTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// Test data: testdata/*.txt, extracted from the pwiz test data at ed8dc8a (see each file's
// header). The *.b64 spectra and 5peptideFT.mzML are cut to the m/z windows the filter reads.

use super::chemistry::{
    Element, Formula, IsotopeCalculator, IsotopeEnvelopeEstimator, MassAbundance,
    NORMALIZE_ABUNDANCE, NORMALIZE_MASS,
};
use super::ft_detector::{CalibrationParameters, PeakFamilyDetectorFt};
use super::*;
use crate::error::FilterError;
use rawbridge_msdata::model::{
    Component, ComponentType, InstrumentConfiguration, MS_FT_ICR, MS_MSn_spectrum, MS_m_z,
    MS_ms_level, MS_radial_ejection_linear_ion_trap, MS_time_of_flight, MSData, Precursor, Scan,
    SpectrumListSimple,
};

pub(crate) fn unit_assert_equal(a: f64, b: f64, epsilon: f64) {
    assert!((a - b).abs() <= epsilon, "{a} != {b} (epsilon {epsilon})");
}

fn parse_pairs<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<MZIntensityPair> {
    lines
        .map(|l| {
            let mut it = l.split_whitespace();
            MZIntensityPair {
                mz: it.next().unwrap().parse().unwrap(),
                intensity: it.next().unwrap().parse().unwrap(),
            }
        })
        .collect()
}

fn data_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
}

fn recalculator(left: f64, right: f64) -> PrecursorRecalculatorDefault {
    PrecursorRecalculatorDefault {
        peak_family_detector: PeakFamilyDetectorFt::new(CalibrationParameters::thermo_ft())
            .unwrap(),
        mz_left_width: left,
        mz_right_width: right,
    }
}

fn estimate(mz: f64) -> PrecursorInfo {
    PrecursorInfo {
        mz,
        ..PrecursorInfo::default()
    }
}

#[test]
fn test() {
    let data = parse_pairs(data_lines(include_str!("testdata/test_data.txt")));
    let pr = recalculator(1.0, 2.5);
    let result = pr.recalculate(&data, &estimate(821.92)).unwrap();
    assert_eq!(result.len(), 1);
    unit_assert_equal(result[0].mz, 821.41, 1e-2);
}

#[test]
fn test2() {
    let data = parse_pairs(data_lines(include_str!("testdata/test_data.txt")));
    let pr = recalculator(4.0, 2.5);
    let result = pr.recalculate(&data, &estimate(821.92)).unwrap();
    assert_eq!(result.len(), 2);
    unit_assert_equal(result[0].mz, 821.41, 1e-2);
    unit_assert_equal(result[1].mz, 818.42, 1e-2);
}

/// test5peptide and runSpecialTest: msprefix defaults (3, 1.6) on each window.
#[test]
fn test5peptide_and_special_tests() {
    let text = include_str!("testdata/default_windows.txt");
    let pr = recalculator(3.0, 1.6);
    let mut cases = 0;
    let mut lines = data_lines(text).peekable();
    while let Some(header) = lines.next() {
        let f: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(f[0], "case");
        let (name, est, mz_true, charge_true): (&str, f64, f64, i32) = (
            f[1],
            f[3].parse().unwrap(),
            f[4].parse().unwrap(),
            f[5].parse().unwrap(),
        );
        let mut block = Vec::new();
        while let Some(l) = lines.peek() {
            if l.starts_with("case") {
                break;
            }
            block.push(lines.next().unwrap());
        }
        let data = parse_pairs(block.into_iter());
        let result = pr.recalculate(&data, &estimate(est)).unwrap();
        assert!(!result.is_empty(), "{name} {est}: no result");
        assert!(
            (result[0].mz - mz_true).abs() <= 1e-2 && result[0].charge == charge_true,
            "{name} {est}: got {} {}, expected {mz_true} {charge_true}",
            result[0].mz,
            result[0].charge
        );
        cases += 1;
    }
    assert_eq!(cases, 13 + 19);
}

#[test]
fn peak_family_detector_ft() {
    let data = parse_pairs(data_lines(include_str!(
        "testdata/peak_family_detector_ft.txt"
    )));
    let detector = PeakFamilyDetectorFt::new(CalibrationParameters::thermo_ft()).unwrap();
    let result = detector.detect(&data).unwrap();
    assert_eq!(result.len(), 1);
    unit_assert_equal(result[0].mz_monoisotopic, 810.4148, 0.005);
}

#[test]
fn calibration_parameters() {
    // CalibrationParametersTest: mz(frequency(mz)) round trip
    for cp in [
        CalibrationParameters::thermo_ft(),
        CalibrationParameters::thermo_orbitrap(),
    ] {
        for mz in [200.0, 810.42, 1999.5] {
            unit_assert_equal(cp.mz(cp.frequency(mz).unwrap()).unwrap(), mz, 1e-9);
        }
        assert!(cp.mz(0.0).is_err() && cp.frequency(0.0).is_err());
    }
}

/// IsotopeCalculatorTest `probability`: multinomial probability computed
/// with interleaved factors to stay in range.
fn probability(p: &[f64], i: &[i32]) -> f64 {
    let n: i32 = i.iter().sum();
    let mut p_count = i.to_vec();
    let mut c_count = i.to_vec();
    let mut n_count = n;
    let mut result = 1.0;
    let mut count = 0;
    while count < 3 * n {
        if n_count != 0 && result <= 1.0 {
            result *= n_count as f64;
            n_count -= 1;
            count += 1;
        }
        while (result >= 1.0 || n_count == 0) && c_count.iter().sum::<i32>() != 0 {
            let it = c_count.iter_mut().find(|c| **c != 0).unwrap();
            result /= *it as f64;
            *it -= 1;
            count += 1;
        }
        while (result >= 1.0 || n_count == 0) && p_count.iter().sum::<i32>() != 0 {
            let index = p_count.iter().position(|c| *c != 0).unwrap();
            result *= p[index];
            p_count[index] -= 1;
            count += 1;
        }
    }
    result
}

fn c100() -> Formula {
    let mut f = Formula::default();
    f.set(Element::C, 100);
    f
}

#[test]
fn isotope_calculator_probabilities() {
    let calc = IsotopeCalculator::new(1e-3, 0.2).unwrap();
    let p: Vec<f64> = Element::C
        .isotopes()
        .iter()
        .map(|ma| ma.abundance)
        .collect();
    let md_c100 = calc.distribution(&c100(), 0, 0).unwrap();
    let neutrons: [&[i32]; 5] = [&[100], &[99, 1], &[98, 2], &[97, 3], &[96, 4]];
    for (i, n) in neutrons.iter().enumerate() {
        unit_assert_equal(probability(&p, n), md_c100[i].abundance, 1e-10);
    }
}

#[test]
fn isotope_calculator_normalization() {
    let calc = IsotopeCalculator::new(1e-3, 0.2).unwrap();
    let md = calc
        .distribution(&c100(), 0, NORMALIZE_MASS | NORMALIZE_ABUNDANCE)
        .unwrap();
    let sum_squares: f64 = md.iter().map(|ma| ma.abundance * ma.abundance).sum();
    unit_assert_equal(sum_squares, 1.0, 1e-12);
    assert_eq!(md[0].mass, 0.0);
}

#[test]
fn isotope_calculator_neurotensin_charge_2() {
    // IsotopeCalculatorTest::testUsage: C78 H121 N21 O20 at charge 2
    let calc = IsotopeCalculator::new(1e-3, 0.2).unwrap();
    let mut f = Formula::default();
    f.set(Element::C, 78);
    f.set(Element::H, 121);
    f.set(Element::N, 21);
    f.set(Element::O, 20);
    let md = calc.distribution(&f, 2, 0).unwrap();
    // monoisotopic [M+2H]2+ of neurotensin
    unit_assert_equal(md[0].mass, 836.962, 1e-2);
}

#[test]
fn isotope_envelope_estimator() {
    // IsotopeEnvelopeEstimatorTest: the estimate is mass- and norm-normalized
    let estimator = IsotopeEnvelopeEstimator::for_peak_family_detector_ft().unwrap();
    for mass in [500.0, 1000.0, 2000.0, 5000.0] {
        let md = estimator.isotope_envelope(mass).unwrap();
        assert_eq!(md[0].mass, 0.0);
        let s: f64 = md.iter().map(|ma| ma.abundance * ma.abundance).sum();
        unit_assert_equal(s, 1.0, 1e-12);
        unit_assert_equal(md[1].mass, 1.003, 0.01);
    }
    assert!(estimator.isotope_envelope(100000.0).is_err());
    let _ = estimator.calculator();
    let _ = MassAbundance::default();
}

// --- SpectrumList_PrecursorRecalculatorTest ---------------------------------

pub(crate) fn instrument_configuration(id: &str, analyzer: CVID) -> Arc<InstrumentConfiguration> {
    let mut ic = InstrumentConfiguration {
        id: id.to_string(),
        ..InstrumentConfiguration::default()
    };
    ic.component_list
        .push(Component::new(ComponentType::Source, 1));
    ic.component_list
        .push(Component::from_cvid(analyzer, 2).unwrap());
    Arc::new(ic)
}

/// Builds an `MSData` from a testdata spectrum fixture (see the file header).
pub(crate) fn msdata_from_fixture(text: &str, ics: &[Arc<InstrumentConfiguration>]) -> MSData {
    let mut msd = MSData::default();
    msd.instrument_configuration_ptrs = ics.to_vec();
    let mut spectra: Vec<(Spectrum, Vec<MZIntensityPair>)> = Vec::new();
    for l in data_lines(text) {
        if let Some(rest) = l.strip_prefix("spectrum ") {
            let f: Vec<&str> = rest.split_whitespace().collect();
            let mut s = Spectrum::default();
            s.identity.index = f[0].parse().unwrap();
            s.identity.id = f[1].replace('_', " ");
            s.params
                .set_value(MS_ms_level, f[2].parse::<i32>().unwrap());
            if f[3] == "1" {
                s.params.set_cv(MS_MSn_spectrum);
            } else {
                s.params.set_cv(rawbridge_msdata::model::MS_MS1_spectrum);
            }
            let ic = ics.iter().find(|ic| ic.id == f[4]).unwrap().clone();
            s.scan_list.scans.push(Scan {
                instrument_configuration_ptr: Some(ic),
                ..Scan::default()
            });
            if f[5] != "-" {
                let mut p = Precursor::default();
                let mut ion = SelectedIon::default();
                ion.params.cv_params.push(rawbridge_msdata::model::CVParam {
                    cvid: MS_selected_ion_m_z,
                    value: f[5].to_string(),
                    units: MS_m_z,
                });
                if f[6] != "-" {
                    ion.params.cv_params.push(rawbridge_msdata::model::CVParam {
                        cvid: MS_charge_state,
                        value: f[6].to_string(),
                        units: rawbridge_msdata::model::CVID_Unknown,
                    });
                }
                p.selected_ions.push(ion);
                s.precursors.push(p);
            }
            spectra.push((s, Vec::new()));
        } else {
            let pair = parse_pairs(std::iter::once(l));
            spectra.last_mut().unwrap().1.extend(pair);
        }
    }
    let spectra = spectra
        .into_iter()
        .map(|(mut s, pairs)| {
            s.set_mz_intensity_pairs(
                &pairs,
                rawbridge_msdata::model::MS_number_of_detector_counts,
            );
            Arc::new(s)
        })
        .collect();
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple { spectra, dp: None }));
    msd
}

fn verify_precursor_info(spectrum: &Spectrum, precursor_mz: f64, precursor_charge: i32) {
    let selected_ion = &spectrum.precursors[0].selected_ions[0];
    unit_assert_equal(
        selected_ion
            .params
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()
            .unwrap(),
        precursor_mz,
        1e-2,
    );
    if precursor_charge != 0 {
        assert_eq!(
            selected_ion
                .params
                .cv_param(MS_charge_state)
                .value_as::<i32>()
                .unwrap(),
            precursor_charge
        );
    }
}

fn five_peptide_ft() -> MSData {
    msdata_from_fixture(
        include_str!("testdata/5peptideFT.txt"),
        &[
            instrument_configuration("IC1", MS_FT_ICR),
            instrument_configuration("IC2", MS_radial_ejection_linear_ion_trap),
        ],
    )
}

#[test]
fn test5peptide_ft() {
    let msd = five_peptide_ft();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 7);
    verify_precursor_info(&sl.spectrum(2, false).unwrap(), 810.79, 0);
    verify_precursor_info(&sl.spectrum(3, false).unwrap(), 837.34, 0);
    verify_precursor_info(&sl.spectrum(4, false).unwrap(), 725.36, 0);
    verify_precursor_info(&sl.spectrum(5, false).unwrap(), 558.87, 0);
    verify_precursor_info(&sl.spectrum(6, false).unwrap(), 812.33, 0);

    let recalculated = SpectrumListPrecursorRecalculator::new(&msd, sl).unwrap();
    assert_eq!(recalculated.size(), 7);
    verify_precursor_info(&recalculated.spectrum(2, false).unwrap(), 810.42, 2);
    verify_precursor_info(&recalculated.spectrum(3, false).unwrap(), 836.96, 2);
    verify_precursor_info(&recalculated.spectrum(4, false).unwrap(), 724.91, 2);
    verify_precursor_info(&recalculated.spectrum(5, false).unwrap(), 558.31, 3);
    verify_precursor_info(&recalculated.spectrum(6, false).unwrap(), 810.42, 2);

    // encodePrecursorInfo: unit-less params plus the msprefix score
    let s = recalculated.spectrum(2, false).unwrap();
    let ion = &s.precursors[0].selected_ions[0];
    assert!(
        ion.params
            .cv_params
            .iter()
            .all(|p| p.units == rawbridge_msdata::model::CVID_Unknown)
    );
    assert_eq!(
        ion.params
            .cv_params
            .iter()
            .map(|p| p.cvid)
            .collect::<Vec<_>>(),
        vec![MS_selected_ion_m_z, MS_peak_intensity, MS_charge_state]
    );
    let score = &ion.params.user_params[0];
    assert_eq!(
        (score.name.as_str(), score.type_.as_str()),
        ("msprefix score", "xsd:float")
    );
    assert!(score.value_as::<f64>().unwrap() > 0.0);

    // MS1 spectra pass through unchanged
    let ms1 = recalculated.spectrum(0, true).unwrap();
    assert!(ms1.precursors.is_empty());

    // processing method
    let dp = recalculated.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    assert_eq!(m.user_params[0].name, "precursor recalculation");
    assert_eq!(m.user_params[0].value, "msPrefix defaults");
}

fn runtime_message(r: Result<SpectrumListPrecursorRecalculator>) -> String {
    match r {
        Err(FilterError::Runtime(m)) => m,
        Err(e) => panic!("expected runtime error, got {e:?}"),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn unsupported_mass_analyzer() {
    let mut msd = five_peptide_ft();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    msd.instrument_configuration_ptrs = vec![instrument_configuration(
        "IC2",
        MS_radial_ejection_linear_ion_trap,
    )];
    assert_eq!(
        runtime_message(SpectrumListPrecursorRecalculator::new(&msd, sl.clone())),
        "[SpectrumList_PrecursorRecalculator] Mass analyzer not supported: radial ejection linear ion trap"
    );
    msd.instrument_configuration_ptrs = vec![instrument_configuration("IC", MS_time_of_flight)];
    assert_eq!(
        runtime_message(SpectrumListPrecursorRecalculator::new(&msd, sl.clone())),
        "[SpectrumList_PrecursorRecalculator] Mass analyzer not supported: time-of-flight"
    );
    msd.instrument_configuration_ptrs.clear();
    assert_eq!(
        runtime_message(SpectrumListPrecursorRecalculator::new(&msd, sl)),
        "[SpectrumList_PrecursorRecalculator] Mass analyzer not supported: CVID_Unknown"
    );
}

#[test]
fn analyzer_order_sticks_on_first_ft() {
    // FT then ion trap: the FT analyzer is kept; ion trap then orbitrap: orbitrap
    let mut msd = MSData::default();
    msd.instrument_configuration_ptrs = vec![
        instrument_configuration("a", MS_FT_ICR),
        instrument_configuration("b", MS_radial_ejection_linear_ion_trap),
    ];
    assert_eq!(
        target_mass_analyzer_type(&msd, &[MS_FT_ICR, MS_orbitrap]),
        MS_FT_ICR
    );
    msd.instrument_configuration_ptrs.reverse();
    assert_eq!(
        target_mass_analyzer_type(&msd, &[MS_FT_ICR, MS_orbitrap]),
        MS_FT_ICR
    );
    msd.instrument_configuration_ptrs = vec![
        instrument_configuration("a", MS_orbitrap),
        instrument_configuration("b", MS_time_of_flight),
    ];
    assert_eq!(
        target_mass_analyzer_type(&msd, &[MS_FT_ICR, MS_orbitrap]),
        MS_orbitrap
    );
}

#[test]
fn factory_wrap() {
    // tiny has no FT analyzer: a runtime error (the file fails, msconvert continues)
    let mut msd = crate::tests::tiny();
    match crate::factory::wrap(&mut msd, "precursorRecalculation") {
        Err(FilterError::Runtime(m)) => {
            assert!(
                m.starts_with("[SpectrumList_PrecursorRecalculator] Mass analyzer not supported: ")
            )
        }
        other => panic!("{other:?}"),
    }
    let mut msd = five_peptide_ft();
    crate::factory::wrap(&mut msd, "precursorRecalculation").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    verify_precursor_info(&sl.spectrum(6, true).unwrap(), 810.42, 2);
}

/// Two spectra: an MS1 with `ms1` points and an MS2 with precursor `mz`.
pub(crate) fn two_spectrum_fixture(ms1: &[(f64, f64)], mz: f64, more_ms1: usize) -> String {
    let mut text = String::from("spectrum 0 scan=1 1 0 IC1 - -\n");
    for (m, i) in ms1 {
        text.push_str(&format!("{m} {i}\n"));
    }
    text.push_str(&format!("spectrum 1 scan=2 2 1 IC1 {mz} 2\n"));
    for k in 0..more_ms1 {
        text.push_str(&format!("spectrum {} scan={} 1 0 IC1 - -\n", k + 2, k + 3));
        for (m, i) in ms1 {
            text.push_str(&format!("{m} {i}\n"));
        }
    }
    text
}

#[test]
fn pwiz_exception_keeps_original_spectrum() {
    // three irregularly spaced points: calculateFrequencyStep throws "I am insane!",
    // which pwiz catches (original spectrum, message on stderr)
    let text = two_spectrum_fixture(&[(500.0, 10.0), (500.5, 20.0), (502.0, 30.0)], 501.0, 0);
    let msd = msdata_from_fixture(&text, &[instrument_configuration("IC1", MS_FT_ICR)]);
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let r = SpectrumListPrecursorRecalculator::new(&msd, sl).unwrap();
    let s = r.spectrum(1, false).unwrap();
    let ion = &s.precursors[0].selected_ions[0];
    assert_eq!(ion.params.cv_param(MS_selected_ion_m_z).value, "501");
    assert_eq!(ion.params.cv_param(MS_selected_ion_m_z).units, MS_m_z);
}

#[test]
fn pwiz_endless_loop_fails_closed() {
    // two non-zero points: two frequency samples, where pwiz's matched filter never terminates
    let text = two_spectrum_fixture(&[(500.0, 10.0), (500.5, 20.0)], 501.0, 0);
    let msd = msdata_from_fixture(&text, &[instrument_configuration("IC1", MS_FT_ICR)]);
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let r = SpectrumListPrecursorRecalculator::new(&msd, sl).unwrap();
    let e = r.spectrum(1, false).unwrap_err().to_string();
    assert!(e.contains("unsupported input in spectrum index 1"), "{e}");
    assert!(e.contains("never terminates"), "{e}");
    // the MS1 spectrum itself is fine
    assert!(r.spectrum(0, true).is_ok());
}
