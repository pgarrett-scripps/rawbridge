// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MGF_Test.cpp at ed8dc8a (Apache-2.0). See NOTICE.

use rawbridge_formats::mgf::SpectrumListMgf;
use rawbridge_msdata::model::cv::*;
use rawbridge_msdata::model::*;
use std::io::Cursor;

const TEST_MGF: &str = "BEGIN IONS
PEPMASS=810.790000
TITLE=small.pwiz.0003.0003.2
231.388840 26.545113
233.339828 20.447954
239.396149 17.999159
END IONS
BEGIN IONS
PEPMASS=837.340000
TITLE=small.pwiz.0004.0004.2
RTINSECONDS=123.456
CHARGE=2+
236.047043 11.674493
237.237091 24.431984
238.824036 10.019409
239.531403 6.842983
243.128693 89.586212
END IONS
BEGIN IONS
PEPMASS=123.45
TITLE=small.pwiz.0005.0005.2
RTINSECONDS=234.56
CHARGE=2- and 3-
236.047043 11.674493
237.237091 24.431984
238.824036 10.019409
239.531403 6.842983
243.128693 89.586212
END IONS
";

fn list(text: &str) -> SpectrumListMgf {
    SpectrumListMgf::create(Box::new(Cursor::new(text.as_bytes().to_vec()))).unwrap()
}

fn close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

#[test]
fn test() {
    let sl = list(TEST_MGF);

    // check easy functions
    assert_eq!(sl.size(), 3);
    assert_eq!(sl.find("index=0"), 0);
    assert_eq!(sl.find("index=1"), 1);
    assert_eq!(sl.find("index=2"), 2);

    // check that hack works when looking up MGF spectra by scan
    assert_eq!(sl.find("scan=1"), 0);
    assert_eq!(sl.find("scan=2"), 1);
    assert_eq!(sl.find("scan=3"), 2);

    // find the second spectrum by TITLE field
    assert_eq!(sl.find_spot_id("small.pwiz.0004.0004.2"), vec![1]);
    // look for a non-existent TITLE field
    assert!(sl.find_spot_id("fake title string").is_empty());

    // check scan 0
    assert_eq!(sl.spectrum_identity(0).unwrap().index, 0);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "index=0");
    assert_ne!(sl.spectrum_identity(0).unwrap().source_file_position, -1);

    let s = sl.spectrum(0, false).unwrap();
    assert_eq!(s.id(), "index=0");
    assert_eq!(s.index(), 0);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(
        s.cv_param(MS_spectrum_title).value,
        "small.pwiz.0003.0003.2"
    );
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    close(
        s.cv_param(MS_total_ion_current).value_as::<f64>().unwrap(),
        64.992226,
        1e-5,
    );
    close(
        s.cv_param(MS_base_peak_m_z).value_as::<f64>().unwrap(),
        231.38884,
        1e-5,
    );
    close(
        s.cv_param(MS_base_peak_intensity)
            .value_as::<f64>()
            .unwrap(),
        26.545113,
        1e-5,
    );
    assert_eq!(s.precursors.len(), 1);
    assert_eq!(s.precursors[0].selected_ions.len(), 1);
    close(
        s.precursors[0].selected_ions[0]
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()
            .unwrap(),
        810.79,
        1e-5,
    );
    assert_eq!(s.default_array_length, 3);
    assert!(s.binary_data_array_ptrs.is_empty());

    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 3);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(!s.binary_data_array_ptrs[0].data.is_empty());
    assert!(!s.binary_data_array_ptrs[1].data.is_empty());
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 3);

    // check scan 1
    assert_eq!(sl.spectrum_identity(1).unwrap().index, 1);
    assert_eq!(sl.spectrum_identity(1).unwrap().id, "index=1");
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.id(), "index=1");
    assert_eq!(s.index(), 1);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(
        s.cv_param(MS_spectrum_title).value,
        "small.pwiz.0004.0004.2"
    );
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    assert_eq!(s.scan_list.scans.len(), 1);
    close(
        s.scan_list.scans[0]
            .cv_param(MS_scan_start_time)
            .time_in_seconds()
            .unwrap(),
        123.456,
        1e-5,
    );
    let si = &s.precursors[0].selected_ions[0];
    close(
        si.cv_param(MS_selected_ion_m_z).value_as::<f64>().unwrap(),
        837.34,
        1e-5,
    );
    assert_eq!(si.cv_param(MS_charge_state).value, "2");
    assert_eq!(s.default_array_length, 5);
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), s.default_array_length);

    // check scan 2
    assert_eq!(sl.spectrum_identity(2).unwrap().index, 2);
    assert_eq!(sl.spectrum_identity(2).unwrap().id, "index=2");
    let s = sl.spectrum(2, true).unwrap();
    assert_eq!(s.id(), "index=2");
    assert_eq!(s.index(), 2);
    assert_eq!(
        s.cv_param(MS_spectrum_title).value,
        "small.pwiz.0005.0005.2"
    );
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    assert!(s.has_cv_param(MS_negative_scan));
    let si = &s.precursors[0].selected_ions[0];
    close(
        si.cv_param(MS_selected_ion_m_z).value_as::<f64>().unwrap(),
        123.45,
        1e-5,
    );
    let charges = si.cv_param_children(MS_possible_charge_state);
    assert_eq!(charges[0].value, "2");
    assert_eq!(charges[1].value, "3");
}

/// Parser details beyond the pwiz test: comments, CRLF, whitespace, PEPMASS intensity,
/// ION_MOBILITY, SCANS/RAWSCANS, CCS and retention time in TITLE, param order.
#[test]
fn parser_details() {
    let text = "# comment\r\n; another\r\nBEGIN IONS\r\n  TITLE= Elution: 2 to 4 min, ccs=12.5 rest \r\nSCANS=17 \r\nRAWSCANS=17-18\r\nPEPMASS=400.5 1e3\r\nION_MOBILITY=400.5 0.95\r\nUNKNOWN=x\r\n\r\n100\t5\r\n200  7 extra\r\n300\r\nEND IONS\r\n";
    let sl = list(text);
    assert_eq!(sl.size(), 1);
    let s = sl.spectrum(0, true).unwrap();
    let names: Vec<_> = s
        .cv_params
        .iter()
        .map(|p| (p.cvid, p.value.clone()))
        .collect();
    assert_eq!(
        names,
        vec![
            (MS_MSn_spectrum, String::new()),
            (MS_ms_level, "2".into()),
            (MS_centroid_spectrum, String::new()),
            (MS_spectrum_title, "Elution: 2 to 4 min rest".into()),
            (MS_peak_list_scans, "17 ".into()),
            (MS_peak_list_raw_scans, "17-18".into()),
            (MS_positive_scan, String::new()),
            (MS_lowest_observed_m_z, "100.0".into()),
            (MS_highest_observed_m_z, "200.0".into()),
            (MS_total_ion_current, "12.0".into()),
            (MS_base_peak_m_z, "200.0".into()),
            (MS_base_peak_intensity, "7.0".into()),
        ]
    );
    let scan = &s.scan_list.scans[0];
    assert_eq!(scan.cv_param(MS_scan_start_time).value, "180.0");
    assert_eq!(scan.cv_param(MS_inverse_reduced_ion_mobility).value, "0.95");
    let si = &s.precursors[0].selected_ions[0];
    assert_eq!(si.cv_param(MS_selected_ion_m_z).value, "400.5");
    assert_eq!(si.cv_param(MS_peak_intensity).value, "1e3");
    assert_eq!(
        si.cv_param(MS_collisional_cross_sectional_area).value,
        "12.5"
    );
    assert_eq!(s.default_array_length, 2);
    assert_eq!(s.get_mz_array().unwrap().data, vec![100.0, 200.0]);
    assert_eq!(s.get_intensity_array().unwrap().data, vec![5.0, 7.0]);
}

#[test]
fn malformed_input() {
    let err = SpectrumListMgf::create(Box::new(Cursor::new(b"BEGIN IONS\nBEGIN IONS\n".to_vec())))
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("BEGIN IONS tag found without previous BEGIN IONS being closed at line 2")
    );

    let err = SpectrumListMgf::create(Box::new(Cursor::new(b"END IONS\n".to_vec()))).unwrap_err();
    assert!(
        err.to_string()
            .contains("END IONS tag found without opening BEGIN IONS tag at line 1")
    );

    let sl = list("BEGIN IONS\nCHARGE=x+\nEND IONS\n");
    let err = sl.spectrum(0, true).unwrap_err();
    assert!(
        err.to_string()
            .contains("Error parsing line at offset 11: CHARGE=x+"),
        "{err}"
    );

    let sl = list("BEGIN IONS\n100 abc\nEND IONS\n");
    assert!(sl.spectrum(0, true).is_err());

    // a final unterminated BEGIN IONS line indexes but cannot be read (pwiz tellg() == -1)
    let sl = list("BEGIN IONS");
    assert_eq!(sl.size(), 1);
    assert!(
        sl.spectrum(0, true)
            .unwrap_err()
            .to_string()
            .contains("Error seeking")
    );
    assert!(sl.spectrum(1, true).is_err());
}

#[test]
fn empty_spectrum_extremes() {
    let sl = list("BEGIN IONS\nPEPMASS=1\nEND IONS\n");
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 0);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert_eq!(
        s.cv_param(MS_lowest_observed_m_z).value,
        to_string_f64(f64::MAX, RealConvertPolicy::AutoNotation)
    );
}
