// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ScanSummerTest.cpp at
// ed8dc8a (Apache-2.0). See NOTICE.

use super::*;
use crate::factory::wrap;
use rawbridge_msdata::model::*;

fn parse(text: &str) -> Vec<f64> {
    text.split_whitespace()
        .map(|t| f64::lexical_cast(t).unwrap())
        .collect()
}

struct Case {
    mz: &'static str,
    intensity: &'static str,
    precursor_mz: f64,
    r_time: f64,
    ion_mobility: f64,
    ms_level: i32,
}

const fn case(
    mz: &'static str,
    intensity: &'static str,
    precursor_mz: f64,
    r_time: f64,
    ion_mobility: f64,
    ms_level: i32,
) -> Case {
    Case {
        mz,
        intensity,
        precursor_mz,
        r_time,
        ion_mobility,
        ms_level,
    }
}

const INPUT: [Case; 8] = [
    case(
        "112 112.0000001 112.1 120 121 123 124 128 129 112 112.0000001 112.1 120 121 123 124 128 129",
        "  3           2     6   0   1   4   2   1   7   3           2     6   0   1   4   2   1   7",
        0.0,
        20.0,
        0.0,
        1,
    ),
    case(
        "112.0001 119 120 121 122 123 124 127 128 129",
        "       1   4   5   6   7   8   9  10  11  12",
        0.0,
        20.1,
        0.0,
        1,
    ),
    case(
        "112 112.0000001 112.1 120 121 123 124 128 129",
        "  3           2     5   0   1   4   2   1   7",
        120.0,
        20.0,
        0.0,
        2,
    ),
    case(
        "112.0001 119 120 121 122 123 124 127 128 129",
        "       1   4   5   6   7   8   9  10  11  12",
        120.01,
        20.1,
        0.0,
        2,
    ),
    case(
        "200 200.1 200.2 200.9 202",
        "1.0 3.0 1.0 0.0 3.0",
        401.23,
        21.1,
        1.0,
        2,
    ),
    case("120 126 127", "7 7 7", 119.96, 21.05, 0.0, 2),
    case(
        "200.1 200.2 200.3 200.8 200.9",
        "1.0 3.0 1.0 1.0 4.0",
        401.19,
        21.2,
        1.01,
        2,
    ),
    case(
        "200.1 200.2 200.3 200.8 200.9",
        "1.0 3.0 1.0 1.0 4.0",
        401.21,
        21.3,
        2.0,
        2,
    ),
];

const GOLD: [Case; 5] = [
    case(
        "112 112.1 120 121 123 124 128 129",
        " 10    12   0   2   8   4   2  14",
        0.0,
        20.0,
        0.0,
        1,
    ),
    case(
        "112.0001 119 120 121 122 123 124 127 128 129",
        "       1   4   5   6   7   8   9  10  11  12",
        0.0,
        20.1,
        0.0,
        1,
    ),
    case(
        "112 112.1 119 120 121 122 123 124 126 127 128 129",
        "6       5   4  12   7   7  12  11   7  17  12  19",
        120.0,
        20.1, // median of 20 20.1 21.05
        0.0,
        2,
    ),
    case(
        "200 200.1 200.2 200.3 200.8 200.9 202",
        "1.0 4.0 4.0 1.0 1.0 4.0 3.0",
        401.21, // median of 401.19 401.23
        21.15,  // median of 21.1 21.2
        1.005,  // median of 1 1.01
        2,
    ),
    case(
        "200.1 200.2 200.3 200.8 200.9",
        "1.0 3.0 1.0 1.0 4.0",
        401.21,
        21.3,
        2.0,
        2,
    ),
];

fn build(cases: &[Case]) -> SpectrumListPtr {
    let mut sl = SpectrumListSimple::default();
    for t in cases {
        let mut s = Spectrum::default();
        s.set_cv(MS_MSn_spectrum);
        s.set_value(MS_ms_level, t.ms_level);
        s.identity.index = sl.spectra.len();
        s.identity.id = format!("scan={}", sl.spectra.len() + 1);
        let mut scan = Scan::default();
        scan.set(MS_scan_start_time, t.r_time, UO_second);
        if t.ion_mobility > 0.0 {
            scan.set(
                MS_inverse_reduced_ion_mobility,
                t.ion_mobility,
                MS_volt_second_per_square_centimeter,
            );
        }
        if t.ms_level > 1 {
            s.precursors.push(Precursor::new(t.precursor_mz));
        }
        let (m, i) = (parse(t.mz), parse(t.intensity));
        s.set_mz_intensity_arrays(&m, &i, MS_number_of_detector_counts)
            .unwrap();
        s.default_array_length = m.len();

        let mut mobility = BinaryDataArray {
            data: vec![0.0; m.len()],
            ..Default::default()
        };
        mobility.set(MS_raw_ion_mobility_array, "", UO_millisecond);
        s.binary_data_array_ptrs.push(Arc::new(mobility));

        let mut window = ScanWindow::default();
        window.set_value(MS_scan_window_lower_limit, m[0]);
        window.set_value(MS_scan_window_upper_limit, m[m.len() - 1]);
        scan.scan_windows.push(window);
        s.scan_list.scans.push(scan);
        sl.spectra.push(Arc::new(s));
    }
    Arc::new(sl)
}

/// SpectrumList_ScanSummerTest.cpp `test()`.
#[test]
fn scan_summer_gold_standard() {
    let summer = SpectrumListScanSummer::new(build(&INPUT), 0.05, 10.0, 0.5, true, None).unwrap();
    assert_eq!(summer.size(), GOLD.len());
    for (i, gold) in GOLD.iter().enumerate() {
        let s = summer.spectrum(i, true).unwrap();
        let mzs = &s.get_mz_array().unwrap().data;
        let intensities = &s.get_intensity_array().unwrap().data;
        let scan = &s.scan_list.scans[0];
        let r_time = scan.cv_param(MS_scan_start_time).time_in_seconds().unwrap();
        let ion_mobility = scan
            .cv_param_value_or_default(MS_inverse_reduced_ion_mobility, 0.0)
            .unwrap();

        let (gold_mz, gold_intensity) = (parse(gold.mz), parse(gold.intensity));
        assert_eq!(s.binary_data_array_ptrs.len(), 2); // mobility array dropped
        assert_eq!(mzs.len(), gold_mz.len(), "spectrum {i}: {mzs:?}");
        assert_eq!(intensities.len(), gold_intensity.len());
        assert!((gold.r_time - r_time).abs() <= 1e-8, "{i}: {r_time}");
        assert!((gold.ion_mobility - ion_mobility).abs() <= 1e-8);
        assert_eq!(s.identity.index, i);
        assert_eq!(s.default_array_length, mzs.len());

        if gold.ms_level > 1 {
            let precursor_mz = s.precursors[0].selected_ions[0]
                .cv_param(MS_selected_ion_m_z)
                .value_as::<f64>()
                .unwrap();
            assert!((gold.precursor_mz - precursor_mz).abs() <= 1e-8);
        }
        for j in 0..mzs.len() {
            assert!((mzs[j] - gold_mz[j]).abs() <= 1e-5, "{i}: {mzs:?}");
            assert!(
                (intensities[j] - gold_intensity[j]).abs() <= 1e-5,
                "{i}: {intensities:?}"
            );
        }
    }
    // the output keeps each group's first native ID
    let ids: Vec<String> = (0..summer.size())
        .map(|i| summer.spectrum_identity(i).unwrap().id.clone())
        .collect();
    assert_eq!(ids, ["scan=1", "scan=2", "scan=3", "scan=5", "scan=8"]);
}

#[test]
fn ms1_untouched_without_sum_ms1() {
    let summer = SpectrumListScanSummer::new(build(&INPUT), 0.05, 10.0, 0.5, false, None).unwrap();
    let s = summer.spectrum(0, true).unwrap();
    // neither binned nor stripped of the mobility array
    assert_eq!(s.get_mz_array().unwrap().data.len(), 18);
    assert_eq!(s.binary_data_array_ptrs.len(), 3);
}

#[test]
fn processing_method_and_values() {
    let summer = SpectrumListScanSummer::new(build(&INPUT), 0.05, 10.0, 0.5, true, None).unwrap();
    let dp = summer.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    let ups: Vec<(&str, &str, &str)> = m
        .user_params
        .iter()
        .map(|u| (u.name.as_str(), u.value.as_str(), u.type_.as_str()))
        .collect();
    assert_eq!(
        ups,
        [
            (
                "summing of spectra from the same precursor adjacent in time and/or mobility space",
                "",
                ""
            ),
            ("m/z tolerance", "0.05", "xsd:double"),
            ("scan time tolerance", "10.0", "xsd:double"),
            ("ion mobility tolerance", "0.5", "xsd:double"),
            ("sumMS1", "true", "xsd:boolean"),
        ]
    );
    // the median is written with lexical_cast<string> (17 significant digits)
    let s = summer.spectrum(2, true).unwrap();
    assert_eq!(
        s.scan_list.scans[0].cv_param(MS_scan_start_time).value,
        "20.100000000000001"
    );
}

#[test]
fn factory_arguments() {
    let mut msd = crate::tests::tiny();
    wrap(
        &mut msd,
        "scanSumming precursorTol=0.1 scanTimeTol=5 ionMobilityTol=0.02",
    )
    .unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    for i in 0..sl.size() {
        sl.spectrum(i, true).unwrap();
    }
    let m = sl
        .data_processing_ptr()
        .unwrap()
        .processing_methods
        .last()
        .unwrap()
        .clone();
    assert_eq!(m.user_params[1].value, "0.1");
    assert_eq!(m.user_params[2].value, "5.0");
    assert_eq!(m.user_params[3].value, "0.02");
    assert_eq!(m.user_params[4].value, "false");

    // sumMs1 is a bool token without '=': anything but 0/false after it is true
    for (arg, expected) in [
        ("scanSumming sumMs11", "true"),
        ("scanSumming sumMs10", "false"),
        ("scanSumming sumMs1=false", "true"),
    ] {
        let mut msd = crate::tests::tiny();
        wrap(&mut msd, arg).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let dp = sl.data_processing_ptr().unwrap();
        assert_eq!(
            dp.processing_methods.last().unwrap().user_params[4].value,
            expected,
            "{arg}"
        );
    }

    let mut msd = crate::tests::tiny();
    let e = wrap(&mut msd, "scanSumming precursorTol=0.1 foo=1").unwrap_err();
    assert!(e.is_user_error());
    assert_eq!(
        e.what(),
        "[SpectrumList_ScanSummer] unused argument (key=value) in   foo=1; supported arguments are precursorTol, scanTimeTol, ionMobilityTol, and sumMs1"
    );
    let mut msd = crate::tests::tiny();
    let e = wrap(&mut msd, "scanSumming precursorTol=abc").unwrap_err();
    assert!(!e.is_user_error());
}
