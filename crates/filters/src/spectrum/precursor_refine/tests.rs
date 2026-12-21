// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_PrecursorRefineTest.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.
//
// Test data: testdata/PrecursorRefineOrbi.txt, extracted from
// SpectrumList_PrecursorRecalculatorTest.data/PrecursorRefineOrbi.mzML (pwiz ed8dc8a) with the MS1
// arrays cut to the 30 ppm windows of the tested precursors (see the file header).

use super::*;
use crate::error::FilterError;
use crate::spectrum::precursor_recalculation::tests::{
    instrument_configuration, msdata_from_fixture, unit_assert_equal,
};
use rawbridge_msdata::model::{MS_m_z, MS_radial_ejection_linear_ion_trap, MSData, Spectrum};

fn verify_precursor_mz(spectrum: &Spectrum, precursor_mz: f64) {
    let selected_ion = &spectrum.precursors[0].selected_ions[0];
    unit_assert_equal(
        selected_ion
            .params
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()
            .unwrap(),
        precursor_mz,
        1e-4,
    );
}

fn precursor_refine_orbi() -> MSData {
    msdata_from_fixture(
        include_str!("testdata/PrecursorRefineOrbi.txt"),
        &[
            instrument_configuration("IC1", MS_orbitrap),
            instrument_configuration("IC2", MS_radial_ejection_linear_ion_trap),
        ],
    )
}

#[test]
fn test_precursor_refine() {
    let msd = precursor_refine_orbi();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 51);
    verify_precursor_mz(&sl.spectrum(21, false).unwrap(), 747.37225);
    verify_precursor_mz(&sl.spectrum(22, false).unwrap(), 614.867065);
    verify_precursor_mz(&sl.spectrum(24, false).unwrap(), 547.2510);
    verify_precursor_mz(&sl.spectrum(25, false).unwrap(), 533.2534);
    verify_precursor_mz(&sl.spectrum(26, false).unwrap(), 401.22787);

    let refined = SpectrumListPrecursorRefine::new(&msd, sl).unwrap();
    assert_eq!(refined.size(), 51);
    verify_precursor_mz(&refined.spectrum(21, false).unwrap(), 747.37078);
    verify_precursor_mz(&refined.spectrum(22, false).unwrap(), 614.86648);
    verify_precursor_mz(&refined.spectrum(24, false).unwrap(), 547.2507);
    verify_precursor_mz(&refined.spectrum(25, false).unwrap(), 533.2534);
    verify_precursor_mz(&refined.spectrum(26, false).unwrap(), 401.226957);

    // set() without units drops the m/z unit, as in pwiz
    let s = refined.spectrum(21, false).unwrap();
    let p = s.precursors[0].selected_ions[0]
        .params
        .cv_param(MS_selected_ion_m_z);
    assert_eq!(p.units, CVID_Unknown);
    let original = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(21, false)
        .unwrap();
    assert_eq!(
        original.precursors[0].selected_ions[0]
            .params
            .cv_param(MS_selected_ion_m_z)
            .units,
        MS_m_z
    );

    // MS1 spectra pass through
    let ms1 = refined.spectrum(23, true).unwrap();
    assert!(ms1.precursors.is_empty());

    let dp = refined.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    assert_eq!(m.user_params[0].name, "precursor refinement");
    assert_eq!(m.user_params[0].value, "msPrefix defaults");
}

#[test]
fn unsupported_mass_analyzer() {
    let mut msd = precursor_refine_orbi();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    msd.instrument_configuration_ptrs = vec![instrument_configuration(
        "IC2",
        MS_radial_ejection_linear_ion_trap,
    )];
    match SpectrumListPrecursorRefine::new(&msd, sl.clone()) {
        Err(FilterError::Runtime(m)) => assert_eq!(
            m,
            "[SpectrumList_PrecursorRefine] Mass analyzer not supported: radial ejection linear ion trap"
        ),
        _ => panic!("expected runtime error"),
    }
    msd.instrument_configuration_ptrs.clear();
    match SpectrumListPrecursorRefine::new(&msd, sl.clone()) {
        Err(FilterError::Runtime(m)) => assert_eq!(
            m,
            "[SpectrumList_PrecursorRefine] Mass analyzer not supported: CVID_Unknown"
        ),
        _ => panic!("expected runtime error"),
    }
    // TOF is accepted
    msd.instrument_configuration_ptrs = vec![instrument_configuration("IC", MS_time_of_flight)];
    assert!(SpectrumListPrecursorRefine::new(&msd, sl).is_ok());
}

#[test]
fn factory_wrap() {
    let mut msd = crate::tests::tiny();
    match crate::factory::wrap(&mut msd, "precursorRefine") {
        Err(FilterError::Runtime(m)) => {
            assert!(m.starts_with("[SpectrumList_PrecursorRefine] Mass analyzer not supported: "))
        }
        other => panic!("{other:?}"),
    }
    let mut msd = precursor_refine_orbi();
    crate::factory::wrap(&mut msd, "precursorRefine").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    verify_precursor_mz(&sl.spectrum(26, true).unwrap(), 401.226957);
}

#[test]
fn window_at_end_of_ms1_fails_closed() {
    use crate::spectrum::precursor_recalculation::tests::two_spectrum_fixture;
    // the 30 ppm window around 500 holds the last MS1 points: pwiz reads past the array
    let ms1 = [
        (499.99, 5.0),
        (499.995, 50.0),
        (500.0, 100.0),
        (500.005, 50.0),
        (500.01, 5.0),
    ];
    let text = two_spectrum_fixture(&ms1, 500.0, 3);
    let msd = msdata_from_fixture(&text, &[instrument_configuration("IC1", MS_orbitrap)]);
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let r = SpectrumListPrecursorRefine::new(&msd, sl).unwrap();
    let e = r.spectrum(1, false).unwrap_err().to_string();
    assert!(e.contains("reaches the end of MS1 spectrum"), "{e}");

    // a point above the window: well defined, refined to the weighted centroid
    let mut ms1b = ms1.to_vec();
    ms1b.push((600.0, 1.0));
    let text = two_spectrum_fixture(&ms1b, 500.0, 3);
    let msd = msdata_from_fixture(&text, &[instrument_configuration("IC1", MS_orbitrap)]);
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let r = SpectrumListPrecursorRefine::new(&msd, sl).unwrap();
    let s = r.spectrum(1, false).unwrap();
    let mz = s.precursors[0].selected_ions[0]
        .params
        .cv_param(MS_selected_ion_m_z)
        .value_as::<f64>()
        .unwrap();
    unit_assert_equal(mz, 500.0, 1e-9);
}
