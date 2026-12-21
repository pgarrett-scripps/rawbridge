// Ported from ProteoWizard pwiz/data/msdata/Serializer_MGF_Test.cpp at ed8dc8a (Apache-2.0). See NOTICE.

use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_formats::mgf::{MgfWriter, read_mgf_stream, write_mgf, write_mgf_with_log};
use rawbridge_msdata::io::{Format, NoProgress, WriteConfig, Writer};
use rawbridge_msdata::model::cv::*;
use rawbridge_msdata::model::*;
use std::io::Cursor;
use std::sync::Arc;

fn tiny_spectrum(index: usize, negative: bool, mz: Vec<f64>, intensity: Vec<f64>) -> Spectrum {
    let mut s = Spectrum::default();
    s.identity.id = format!("index={index}");
    s.identity.index = index;
    let id = s.identity.id.clone();
    s.set_value(MS_spectrum_title, id);
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, 2);
    s.set_cv(MS_centroid_spectrum);
    s.set_cv(if negative {
        MS_negative_scan
    } else {
        MS_positive_scan
    });
    s.set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
        .unwrap();
    s
}

/// `initializeTinyMGF`.
fn initialize_tiny_mgf(msd: &mut MSData) {
    let fc = &mut msd.file_description.file_content;
    fc.set_cv(MS_MSn_spectrum);
    fc.set_cv(MS_centroid_spectrum);

    let mut s20 = tiny_spectrum(
        0,
        false,
        (0..10).map(|i| (i * 2) as f64).collect(),
        (0..10).map(|i| ((10 - i) * 2) as f64).collect(),
    );
    s20.set_value(MS_lowest_observed_m_z, 0.0);
    s20.set_value(MS_highest_observed_m_z, 18.0);
    s20.set_value(MS_base_peak_m_z, 0.0);
    s20.set_value(MS_base_peak_intensity, 20.0);
    s20.set_value(MS_total_ion_current, 110.0);
    let mut si = SelectedIon::default();
    si.set(MS_selected_ion_m_z, 445.34, MS_m_z);
    si.set(MS_peak_intensity, 120053.0, MS_number_of_detector_counts);
    si.set_value(MS_charge_state, 2);
    let mut p = Precursor::default();
    p.selected_ions.push(si);
    s20.precursors.push(p);
    s20.scan_list.set_cv(MS_no_combination);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, 4.0, UO_second);
    s20.scan_list.scans.push(scan);

    let mut s21 = tiny_spectrum(
        1,
        true,
        (1..=10).map(|i| (i * 3) as f64).collect(),
        (0..10).map(|i| ((10 - i) * 3) as f64).collect(),
    );
    s21.set_value(MS_lowest_observed_m_z, 3.0);
    s21.set_value(MS_highest_observed_m_z, 30.0);
    s21.set_value(MS_base_peak_m_z, 3.0);
    s21.set_value(MS_base_peak_intensity, 30.0);
    s21.set_value(MS_total_ion_current, 165.0);
    let mut si = SelectedIon::default();
    si.set(MS_selected_ion_m_z, 424.24, MS_m_z);
    si.set(MS_peak_intensity, 4242.0, MS_number_of_detector_counts);
    si.set(
        MS_collisional_cross_sectional_area,
        1.376,
        UO_square_angstrom,
    );
    si.cv_params
        .push(CVParam::with_value(MS_possible_charge_state, 2));
    si.cv_params
        .push(CVParam::with_value(MS_possible_charge_state, 3));
    let mut p = Precursor::default();
    p.selected_ions.push(si);
    s21.precursors.push(p);
    s21.scan_list.set_cv(MS_no_combination);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, 42.0, UO_second);
    scan.set(
        MS_inverse_reduced_ion_mobility,
        421.0,
        MS_volt_second_per_square_centimeter,
    );
    s21.scan_list.scans.push(scan);

    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s20), Arc::new(s21)],
        dp: None,
    }));
}

fn write_to_string(msd: &MSData) -> String {
    let mut out = Vec::new();
    write_mgf(msd, &mut out, false, &mut NoProgress).unwrap();
    String::from_utf8(out).unwrap()
}

const TINY_EXPECTED: &str = "BEGIN IONS
TITLE=index=0
RTINSECONDS=4
PEPMASS=445.34 120053.0

CHARGE=2+
0 20.0
2 18.0
4 16.0
6 14.0
8 12.0
10 10.0
12 8.0
14 6.0
16 4.0
18 2.0
END IONS
BEGIN IONS
TITLE=index=1, ccs=1.376
RTINSECONDS=42
PEPMASS=424.24 4242.0
ION_MOBILITY=424.24 421.0
CHARGE=2- and 3-
3 30.0
6 27.0
9 24.0
12 21.0
15 18.0
18 15.0
21 12.0
24 9.0
27 6.0
30 3.0
END IONS
";

/// `testWriteRead`: write, read back, and diff ignoring identity and chromatograms.
#[test]
fn test_write_read() {
    let mut msd = MSData::new();
    initialize_tiny_mgf(&mut msd);

    let text = write_to_string(&msd);
    assert_eq!(text, TINY_EXPECTED);

    let mut msd2 = MSData::new();
    read_mgf_stream(Box::new(Cursor::new(text.clone().into_bytes())), &mut msd2).unwrap();

    let config = DiffConfig {
        ignore_identity: true,
        ignore_chromatograms: true,
        ..Default::default()
    };
    let diff = diff_msdata(&msd, &msd2, &config).unwrap();
    assert!(!diff.is_different(), "{diff:?}");

    // and the re-read data writes the same text
    assert_eq!(write_to_string(&msd2), text);
}

#[test]
fn writer_trait_and_format_guard() {
    let mut msd = MSData::new();
    initialize_tiny_mgf(&mut msd);
    let mut out = Vec::new();
    let config = WriteConfig {
        format: Format::Mgf,
        ..Default::default()
    };
    MgfWriter
        .write(&msd, &mut out, &config, &mut NoProgress)
        .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), TINY_EXPECTED);
    assert_eq!(MgfWriter.format(), Format::Mgf);

    let mut out = Vec::new();
    let err = MgfWriter
        .write(&msd, &mut out, &WriteConfig::default(), &mut NoProgress)
        .unwrap_err();
    assert!(err.to_string().contains("cannot write format mzML"));
}

/// Writer selection: MS1, no precursor and no selected ion are skipped; Thermo DTA titles;
/// scientific values are written in fixed notation.
#[test]
fn selection_titles_and_fixed_notation() {
    let mut ms1 = tiny_spectrum(0, false, vec![100.0], vec![1.0]);
    ms1.identity.id = "controllerType=0 controllerNumber=1 scan=1".into();
    ms1.params.cv_params.retain(|p| p.cvid != MS_spectrum_title);
    ms1.set_value(MS_ms_level, 1);
    let mut si = SelectedIon::default();
    si.set_value(MS_selected_ion_m_z, 500.0);
    let mut p = Precursor::default();
    p.selected_ions.push(si.clone());
    ms1.precursors.push(p.clone());

    let mut no_precursor = ms1.clone();
    no_precursor.set_value(MS_ms_level, 2);
    no_precursor.precursors.clear();

    let mut no_ion = no_precursor.clone();
    no_ion.precursors.push(Precursor::default());

    let mut dta = no_precursor.clone();
    dta.identity.id = "controllerType=0 controllerNumber=1 scan=17".into();
    let mut si = SelectedIon::default();
    // values stored in scientific notation are re-rendered in fixed notation
    si.params
        .cv_params
        .push(CVParam::with_units(MS_selected_ion_m_z, "1.2345e3", MS_m_z));
    si.params.cv_params.push(CVParam::with_units(
        MS_peak_intensity,
        "2e-05",
        MS_number_of_detector_counts,
    ));
    let mut p = Precursor::default();
    p.selected_ions.push(si);
    dta.precursors.push(p);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, 1.5, UO_minute);
    dta.scan_list.scans.push(scan);

    let mut msd = MSData::new();
    let mut sf = SourceFile::new("RAW1", "C:\\data\\BSA.raw", "file:///C:/data");
    sf.set_cv(MS_Thermo_nativeID_format);
    msd.file_description.source_file_ptrs.push(Arc::new(sf));
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![
            Arc::new(ms1),
            Arc::new(no_precursor),
            Arc::new(no_ion),
            Arc::new(dta),
        ],
        dp: None,
    }));
    assert_eq!(
        write_to_string(&msd),
        "BEGIN IONS\nTITLE=BSA.17.17.\nRTINSECONDS=90\nPEPMASS=1234.5 0.00002\n\n100 1.0\nEND IONS\n"
    );
}

#[test]
fn continue_on_error_skips_bad_spectra() {
    /// A list whose second spectrum fails.
    struct Failing(SpectrumListSimple);
    impl SpectrumList for Failing {
        fn size(&self) -> usize {
            self.0.size()
        }
        fn spectrum_identity(
            &self,
            index: usize,
        ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
            self.0.spectrum_identity(index)
        }
        fn spectrum(&self, index: usize, b: bool) -> rawbridge_msdata::model::Result<SpectrumPtr> {
            if index == 1 {
                Err(rawbridge_msdata::model::Error::runtime("boom"))
            } else {
                self.0.spectrum(index, b)
            }
        }
    }
    let mut tiny = MSData::new();
    initialize_tiny_mgf(&mut tiny);
    let inner = tiny
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .downcast_ref::<SpectrumListSimple>()
        .unwrap()
        .clone();
    let mut msd = MSData::new();
    msd.run.spectrum_list_ptr = Some(Arc::new(Failing(inner)));

    let mut out = Vec::new();
    assert!(write_mgf(&msd, &mut out, false, &mut NoProgress).is_err());

    let mut out = Vec::new();
    let mut log = Vec::new();
    write_mgf_with_log(&msd, &mut out, true, &mut NoProgress, &mut |m| {
        log.push(m.to_string())
    })
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches("BEGIN IONS").count(), 1);
    assert_eq!(
        log,
        vec!["Skipping spectrum 1 \"index=1\": boom".to_string()]
    );
}
