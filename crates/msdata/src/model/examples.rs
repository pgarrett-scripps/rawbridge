// Ported from ProteoWizard pwiz/data/msdata/examples.cpp (initializeTiny) at ed8dc8a (Apache-2.0). See NOTICE.

//! The "tiny" example document used throughout pwiz's tests.
//!
//! pwiz counterpart: `pwiz::msdata::examples::initializeTiny`. Values are set
//! through the same `set` overloads as pwiz (so `120053` is an int and
//! `1.66755e+007` a double formatted by `toString`), and pwiz's
//! `window2 = s22scan.scanWindows.front()` slip is reproduced (scan=22 keeps
//! an empty scan window).

use crate::model::lists::{ChromatogramListSimple, SpectrumListSimple};
use crate::model::msdata::*;
use crate::model::params::{ParamGroup, UserParam};
use rawbridge_cv::*;
use std::sync::Arc;

fn array(
    dp: &DataProcessingPtr,
    array_type: CVID,
    units: CVID,
    data: Vec<f64>,
) -> BinaryDataArrayPtr {
    let mut a = BinaryDataArray {
        data_processing_ptr: Some(dp.clone()),
        data,
        ..Default::default()
    };
    a.set(array_type, "", units);
    Arc::new(a)
}

/// Fills `msd` with pwiz's tiny example. pwiz: `examples::initializeTiny`.
pub fn initialize_tiny(msd: &mut MSData) {
    msd.id = "urn:lsid:psidev.info:mzML.instanceDocuments.tiny.pwiz".into();
    msd.cvs = default_cv_list();

    let fc = &mut msd.file_description.file_content;
    fc.set_cv(MS_MSn_spectrum);
    fc.set_cv(MS_centroid_spectrum);

    let mut sf = SourceFile::new("tiny1.yep", "tiny1.yep", "file://F:/data/Exp01");
    sf.set_cv(MS_Bruker_Agilent_YEP_format);
    sf.set_value(MS_SHA_1, "1234567890123456789012345678901234567890");
    sf.set_cv(MS_Bruker_Agilent_YEP_nativeID_format);
    let sfp = Arc::new(sf);
    msd.file_description.source_file_ptrs.push(sfp.clone());

    let mut sf2 = SourceFile::new("tiny.wiff", "tiny.wiff", "file://F:/data/Exp01");
    sf2.set_cv(MS_ABI_WIFF_format);
    sf2.set_value(MS_SHA_1, "2345678901234567890123456789012345678901");
    sf2.set_cv(MS_WIFF_nativeID_format);
    let sfp2 = Arc::new(sf2);
    msd.file_description.source_file_ptrs.push(sfp2.clone());

    let mut sfpar = SourceFile::new("sf_parameters", "parameters.par", "file://C:/settings/");
    sfpar.set_cv(MS_parameter_file);
    sfpar.set_value(MS_SHA_1, "3456789012345678901234567890123456789012");
    sfpar.set_cv(MS_no_nativeID_format);
    let sfp_parameters = Arc::new(sfpar);
    msd.file_description
        .source_file_ptrs
        .push(sfp_parameters.clone());

    let mut contact = Contact::default();
    contact.set_value(MS_contact_name, "William Pennington");
    contact.set_value(MS_contact_affiliation, "Higglesworth University");
    contact.set_value(MS_contact_address, "12 Higglesworth Avenue, 12045, HI, USA");
    contact.set_value(MS_contact_URL, "http://www.higglesworth.edu/");
    contact.set_value(MS_contact_email, "wpennington@higglesworth.edu");
    msd.file_description.contacts.push(contact);

    let mut pg1 = ParamGroup::new("CommonMS1SpectrumParams");
    pg1.set_cv(MS_MS1_spectrum);
    pg1.set_cv(MS_positive_scan);
    let pg1 = Arc::new(pg1);
    msd.param_group_ptrs.push(pg1.clone());

    let mut pg2 = ParamGroup::new("CommonMS2SpectrumParams");
    pg2.set_cv(MS_MSn_spectrum);
    pg2.set_cv(MS_negative_scan);
    let pg2 = Arc::new(pg2);
    msd.param_group_ptrs.push(pg2.clone());

    let sample = Arc::new(Sample::new("20090101 - Sample 1", "Sample 1"));
    msd.sample_ptrs.push(sample.clone());

    let mut cxt = Software::new("CompassXtract");
    cxt.set_cv(MS_CompassXtract);
    cxt.version = "2.0.5".into();
    let software_cxt = Arc::new(cxt);

    let mut ic = InstrumentConfiguration::new("LCQ Deca");
    ic.set_cv(MS_LCQ_Deca);
    ic.set_value(MS_instrument_serial_number, "23433");
    ic.component_list
        .push(Component::from_cvid(MS_nanoelectrospray, 1).expect("source"));
    ic.component_list
        .push(Component::from_cvid(MS_quadrupole_ion_trap, 2).expect("analyzer"));
    ic.component_list
        .push(Component::from_cvid(MS_electron_multiplier, 3).expect("detector"));
    ic.software_ptr = Some(software_cxt.clone());
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());

    let mut bioworks = Software::new("Bioworks");
    bioworks.set_cv(MS_Bioworks);
    bioworks.version = "3.3.1 sp1".into();
    let mut pwiz = Software::new("pwiz");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "1.0".into();
    let software_pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(Arc::new(bioworks));
    msd.software_ptrs.push(software_pwiz.clone());
    msd.software_ptrs.push(software_cxt.clone());

    let mut proc_cxt = ProcessingMethod {
        order: 1,
        software_ptr: Some(software_cxt),
        ..Default::default()
    };
    proc_cxt.set_cv(MS_deisotoping);
    proc_cxt.set_cv(MS_charge_deconvolution);
    proc_cxt.set_cv(MS_peak_picking);
    let mut dp_cxt = DataProcessing::new("CompassXtract processing");
    dp_cxt.processing_methods.push(proc_cxt);
    let dp_cxt = Arc::new(dp_cxt);

    let mut proc_pwiz = ProcessingMethod {
        order: 2,
        software_ptr: Some(software_pwiz),
        ..Default::default()
    };
    proc_pwiz.set_cv(MS_Conversion_to_mzML);
    let mut dp_pwiz = DataProcessing::new("pwiz_processing");
    dp_pwiz.processing_methods.push(proc_pwiz);
    let dp_pwiz = Arc::new(dp_pwiz);

    msd.data_processing_ptrs.push(dp_cxt.clone());

    let mut as1 = ScanSettings::new("tiny scan settings");
    as1.source_file_ptrs.push(sfp_parameters);
    let mut t1 = Target::default();
    t1.set(MS_selected_ion_m_z, 1000, MS_m_z);
    let mut t2 = Target::default();
    t2.set(MS_selected_ion_m_z, 1200, MS_m_z);
    as1.targets.push(t1);
    as1.targets.push(t2);
    msd.scan_settings_ptrs.push(Arc::new(as1));

    msd.run.id = "Experiment 1".into();
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    msd.run.sample_ptr = Some(sample);
    msd.run.start_time_stamp = "2007-06-27T15:23:45.00035".into();
    msd.run.default_source_file_ptr = Some(sfp);

    // scan=19
    let mut s19 = Spectrum::default();
    s19.identity.id = "scan=19".into();
    s19.identity.index = 0;
    s19.set(MS_ms_level, 1, CVID_Unknown);
    s19.set_cv(MS_centroid_spectrum);
    s19.set(MS_lowest_observed_m_z, 400.39, MS_m_z);
    s19.set(MS_highest_observed_m_z, 1795.56, MS_m_z);
    s19.set(MS_base_peak_m_z, 445.347, MS_m_z);
    s19.set(MS_base_peak_intensity, 120053, MS_number_of_detector_counts);
    s19.set_value(MS_total_ion_current, 1.66755e+007);
    s19.param_group_ptrs.push(pg1.clone());
    s19.scan_list.set_cv(MS_no_combination);
    let mut s19scan = Scan {
        instrument_configuration_ptr: Some(ic.clone()),
        ..Default::default()
    };
    s19scan.set(MS_scan_start_time, 5.890500, UO_minute);
    s19scan.set_value(MS_filter_string, "+ c NSI Full ms [ 400.00-1800.00]");
    s19scan.set_value(MS_preset_scan_configuration, 3);
    let mut window = ScanWindow::default();
    window.set(MS_scan_window_lower_limit, 400.000000, MS_m_z);
    window.set(MS_scan_window_upper_limit, 1800.000000, MS_m_z);
    s19scan.scan_windows.push(window);
    s19.scan_list.scans.push(s19scan);
    let s19_mz = array(
        &dp_cxt,
        MS_m_z_array,
        MS_m_z,
        (0..15).map(|i| i as f64).collect(),
    );
    let s19_intensity = array(
        &dp_cxt,
        MS_intensity_array,
        MS_number_of_detector_counts,
        (0..15).map(|i| (15 - i) as f64).collect(),
    );
    s19.binary_data_array_ptrs.push(s19_mz.clone());
    s19.binary_data_array_ptrs.push(s19_intensity.clone());
    s19.default_array_length = s19_mz.data.len();

    // scan=20
    let mut s20 = Spectrum::default();
    s20.identity.id = "scan=20".into();
    s20.identity.index = 1;
    s20.param_group_ptrs.push(pg2.clone());
    s20.set(MS_ms_level, 2, CVID_Unknown);
    s20.set_cv(MS_profile_spectrum);
    s20.set(MS_lowest_observed_m_z, 320.39, MS_m_z);
    s20.set(MS_highest_observed_m_z, 1003.56, MS_m_z);
    s20.set(MS_base_peak_m_z, 456.347, MS_m_z);
    s20.set(MS_base_peak_intensity, 23433, MS_number_of_detector_counts);
    s20.set_value(MS_total_ion_current, 1.66755e+007);
    let mut precursor = Precursor {
        spectrum_id: s19.identity.id.clone(),
        ..Default::default()
    };
    precursor
        .isolation_window
        .set(MS_isolation_window_target_m_z, 445.3, MS_m_z);
    precursor
        .isolation_window
        .set(MS_isolation_window_lower_offset, 0.5, MS_m_z);
    precursor
        .isolation_window
        .set(MS_isolation_window_upper_offset, 0.5, MS_m_z);
    let mut si = SelectedIon::default();
    si.set(MS_selected_ion_m_z, 445.34, MS_m_z);
    si.set(MS_peak_intensity, 120053, MS_number_of_detector_counts);
    si.set_value(MS_charge_state, 2);
    precursor.selected_ions.push(si);
    precursor
        .activation
        .set_cv(MS_collision_induced_dissociation);
    precursor
        .activation
        .set(MS_collision_energy, 35.00, UO_electronvolt);
    s20.precursors.push(precursor);
    s20.scan_list.set_cv(MS_no_combination);
    let mut s20scan = Scan {
        instrument_configuration_ptr: Some(ic.clone()),
        ..Default::default()
    };
    s20scan.set(MS_scan_start_time, 5.990500, UO_minute);
    s20scan.set_value(
        MS_filter_string,
        "+ c d Full ms2  445.35@cid35.00 [ 110.00-905.00]",
    );
    s20scan.set_value(MS_preset_scan_configuration, 4);
    let mut window2 = ScanWindow::default();
    window2.set(MS_scan_window_lower_limit, 110.000000, MS_m_z);
    window2.set(MS_scan_window_upper_limit, 905.000000, MS_m_z);
    s20scan.scan_windows.push(window2);
    s20.scan_list.scans.push(s20scan);
    let s20_mz = array(
        &dp_cxt,
        MS_m_z_array,
        MS_m_z,
        (0..10).map(|i| (i * 2) as f64).collect(),
    );
    let s20_intensity = array(
        &dp_cxt,
        MS_intensity_array,
        MS_number_of_detector_counts,
        (0..10).map(|i| ((10 - i) * 2) as f64).collect(),
    );
    s20.default_array_length = s20_mz.data.len();
    s20.binary_data_array_ptrs.push(s20_mz);
    s20.binary_data_array_ptrs.push(s20_intensity);

    // scan=21
    let mut s21 = Spectrum::default();
    s21.identity.id = "scan=21".into();
    s21.identity.index = 2;
    s21.param_group_ptrs.push(pg1.clone());
    s21.set(MS_ms_level, 1, CVID_Unknown);
    s21.set_cv(MS_centroid_spectrum);
    s21.user_params.push(UserParam::new(
        "example",
        "spectrum with no data",
        "",
        CVID_Unknown,
    ));
    s21.set_mz_intensity_arrays(&[], &[], MS_number_of_detector_counts)
        .expect("equal sizes");
    s21.scan_list.scans.push(Scan {
        instrument_configuration_ptr: Some(ic.clone()),
        ..Default::default()
    });
    s21.scan_list.set_cv(MS_no_combination);

    // scan=22
    let mut s22 = Spectrum::default();
    s22.identity.id = "scan=22".into();
    s22.identity.index = 3;
    s22.param_group_ptrs.push(pg2.clone());
    s22.set(MS_ms_level, 2, CVID_Unknown);
    s22.set_cv(MS_profile_spectrum);
    s22.set(MS_lowest_observed_m_z, 320.39, MS_m_z);
    s22.set(MS_highest_observed_m_z, 1003.56, MS_m_z);
    s22.set(MS_base_peak_m_z, 456.347, MS_m_z);
    s22.set(MS_base_peak_intensity, 23433, MS_number_of_detector_counts);
    s22.set_value(MS_total_ion_current, 1.66755e+007);
    let mut precursor22 = Precursor {
        spectrum_id: s19.identity.id.clone(),
        ..Default::default()
    };
    precursor22
        .isolation_window
        .set(MS_isolation_window_target_m_z, 545.3, MS_m_z);
    precursor22
        .isolation_window
        .set(MS_isolation_window_lower_offset, 0.5, MS_m_z);
    precursor22
        .isolation_window
        .set(MS_isolation_window_upper_offset, 0.5, MS_m_z);
    let mut si22 = SelectedIon::default();
    si22.set(MS_selected_ion_m_z, 545.34, MS_m_z);
    si22.set(MS_peak_intensity, 120053, MS_number_of_detector_counts);
    si22.set_value(MS_charge_state, 2);
    precursor22.selected_ions.push(si22);
    precursor22.activation.set_cv(MS_ETD);
    precursor22.activation.set_cv(MS_CID);
    precursor22
        .activation
        .set(MS_collision_energy, 60.00, UO_electronvolt);
    s22.precursors.push(precursor22);
    s22.scan_list.set_cv(MS_no_combination);
    let mut s22scan = Scan {
        instrument_configuration_ptr: Some(ic.clone()),
        ..Default::default()
    };
    s22scan.set(MS_scan_start_time, 6.5, UO_minute);
    s22scan.set_value(
        MS_filter_string,
        "+ c d Full ms2  445.35@etd60.00 [ 110.00-905.00]",
    );
    s22scan.set_value(MS_preset_scan_configuration, 4);
    // pwiz assigns s22's empty window into s20's window reference and sets
    // the limits there again, so scan=22 keeps one empty scan window
    s22scan.scan_windows.push(ScanWindow::default());
    s22.scan_list.scans.push(s22scan);
    let s22_mz = array(
        &dp_cxt,
        MS_m_z_array,
        MS_m_z,
        (0..10).map(|i| (i * 2) as f64).collect(),
    );
    let s22_intensity = array(
        &dp_cxt,
        MS_intensity_array,
        MS_number_of_detector_counts,
        (0..10).map(|i| ((10 - i) * 2) as f64).collect(),
    );
    s22.default_array_length = s22_mz.data.len();
    s22.binary_data_array_ptrs.push(s22_mz);
    s22.binary_data_array_ptrs.push(s22_intensity);

    // sample=1 period=1 cycle=23 experiment=1
    let mut s23 = Spectrum::default();
    s23.identity.id = "sample=1 period=1 cycle=23 experiment=1".into();
    s23.identity.index = 4;
    s23.identity.spot_id = "A1,42x42,4242x4242".into();
    s23.source_file_ptr = Some(sfp2);
    s23.set(MS_ms_level, 1, CVID_Unknown);
    s23.set_cv(MS_centroid_spectrum);
    s23.set(MS_lowest_observed_m_z, 142.39, MS_m_z);
    s23.set(MS_highest_observed_m_z, 942.56, MS_m_z);
    s23.set(MS_base_peak_m_z, 422.42, MS_m_z);
    s23.set(MS_base_peak_intensity, 42, MS_number_of_detector_counts);
    s23.set_value(MS_total_ion_current, 4200);
    s23.user_params.push(UserParam::new(
        "alternate source file",
        "to test a different nativeID format",
        "",
        CVID_Unknown,
    ));
    s23.param_group_ptrs.push(pg1);
    s23.scan_list.set_cv(MS_no_combination);
    let mut s23scan = Scan {
        instrument_configuration_ptr: Some(ic),
        ..Default::default()
    };
    s23scan.set(MS_scan_start_time, 42.0500, UO_second);
    s23scan.set_value(MS_filter_string, "+ c MALDI Full ms [100.00-1000.00]");
    let mut window3 = ScanWindow::default();
    window3.set(MS_scan_window_lower_limit, 100.000000, MS_m_z);
    window3.set(MS_scan_window_upper_limit, 1000.000000, MS_m_z);
    s23scan.scan_windows.push(window3);
    s23.scan_list.scans.push(s23scan);
    s23.default_array_length = s19_mz.data.len();
    s23.binary_data_array_ptrs.push(s19_mz);
    s23.binary_data_array_ptrs.push(s19_intensity);

    let spectrum_list = SpectrumListSimple {
        spectra: vec![
            Arc::new(s19),
            Arc::new(s20),
            Arc::new(s21),
            Arc::new(s22),
            Arc::new(s23),
        ],
        dp: Some(dp_pwiz.clone()),
    };
    msd.run.spectrum_list_ptr = Some(Arc::new(spectrum_list));

    // chromatograms
    let mut tic = Chromatogram::default();
    tic.identity.id = "tic".into();
    tic.identity.index = 0;
    tic.default_array_length = 15;
    tic.data_processing_ptr = Some(dp_cxt);
    tic.set_cv(MS_total_ion_current_chromatogram);
    tic.binary_data_array_ptrs.push(array(
        &dp_pwiz,
        MS_time_array,
        UO_second,
        (0..15).map(|i| i as f64).collect(),
    ));
    tic.binary_data_array_ptrs.push(array(
        &dp_pwiz,
        MS_intensity_array,
        MS_number_of_detector_counts,
        (0..15).map(|i| (15 - i) as f64).collect(),
    ));

    let mut sic = Chromatogram::default();
    sic.identity.id = "sic".into();
    sic.identity.index = 1;
    sic.default_array_length = 10;
    sic.data_processing_ptr = Some(dp_pwiz.clone());
    sic.set_cv(MS_selected_ion_current_chromatogram);
    sic.precursor
        .isolation_window
        .set(MS_isolation_window_target_m_z, 456.7, MS_m_z);
    sic.precursor.activation.set_cv(MS_CID);
    sic.product
        .isolation_window
        .set(MS_isolation_window_target_m_z, 678.9, MS_m_z);
    sic.binary_data_array_ptrs.push(array(
        &dp_pwiz,
        MS_time_array,
        UO_second,
        (0..10).map(|i| i as f64).collect(),
    ));
    sic.binary_data_array_ptrs.push(array(
        &dp_pwiz,
        MS_intensity_array,
        MS_number_of_detector_counts,
        (0..10).map(|i| (10 - i) as f64).collect(),
    ));

    let chromatogram_list = ChromatogramListSimple {
        chromatograms: vec![Arc::new(tic), Arc::new(sic)],
        dp: Some(dp_pwiz),
    };
    msd.run.chromatogram_list_ptr = Some(Arc::new(chromatogram_list));
}
