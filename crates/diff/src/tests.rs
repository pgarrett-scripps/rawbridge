// Ported from ProteoWizard pwiz/data/msdata/DiffTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.

// The ported cases mirror pwiz: build a default object, then set fields.
#![allow(clippy::field_reassign_with_default)]

use super::*;
use rawbridge_msdata::model::examples::initialize_tiny;

fn up(name: &str) -> UserParam {
    UserParam::named(name)
}

fn upv(name: &str, value: &str) -> UserParam {
    UserParam::new(name, value, "", CVID_Unknown)
}

fn diff<T: Diffable>(a: &T, b: &T) -> Diff<T> {
    Diff::new(a, b, &DiffConfig::default()).unwrap()
}

fn diff_with<T: Diffable>(a: &T, b: &T, config: &DiffConfig) -> Diff<T> {
    Diff::new(a, b, config).unwrap()
}

#[test]
fn test_file_content() {
    let mut a = FileContent::default();
    let mut b = FileContent::default();
    a.user_params.push(up("common"));
    b.user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());

    a.user_params.push(upv("different", "1"));
    b.user_params.push(upv("different", "2"));
    let d = diff(&a, &b);
    assert!(d.is_different());
    assert_eq!(d.a_b.user_params, vec![upv("different", "1")]);
    assert_eq!(d.b_a.user_params, vec![upv("different", "2")]);
}

#[test]
fn test_source_file() {
    let mut a = SourceFile::new("id1", "name1", "location1");
    let mut b = SourceFile::new("id1", "name1", "location1");
    a.user_params.push(up("common"));
    b.user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());
    b.location = "location2".into();
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_file_description() {
    let mut a = FileDescription::default();
    let mut b = FileDescription::default();
    a.file_content.user_params.push(up("user param 1"));
    b.file_content.user_params.push(up("user param 1"));

    let contact = |name: &str| {
        let mut c = Contact::default();
        c.cv_params.push(CVParam::with_value(MS_contact_name, name));
        c
    };
    let (contact1, contact2, contact3, contact4) = (
        contact("Darren"),
        contact("Laura Jane"),
        contact("Emma Lee"),
        contact("Isabelle Lynn"),
    );

    // verify vector_diff_diff with differently ordered vectors
    a.contacts.push(contact2.clone());
    a.contacts.push(contact1.clone());
    b.contacts.push(contact1);
    b.contacts.push(contact2);

    let source1 = Arc::new(SourceFile::new("id1", "", ""));
    let mut s2a = SourceFile::new("id2", "", "");
    s2a.cv_params.push(CVParam::new(MS_Thermo_RAW_format));
    let source2a = Arc::new(s2a);
    let source2b = Arc::new(SourceFile::new("id2", "", ""));

    a.source_file_ptrs.push(source1.clone());
    b.source_file_ptrs.push(source1);
    assert!(!diff(&a, &b).is_different());

    a.contacts.push(contact3);
    b.contacts.push(contact4);
    a.source_file_ptrs.push(source2a);
    b.source_file_ptrs.push(source2b);

    let d = diff(&a, &b);
    assert!(d.is_different());
    assert_eq!(d.a_b.contacts.len(), 1);
    assert_eq!(
        d.a_b.contacts[0].cv_param(MS_contact_name).value,
        "Emma Lee"
    );
    assert_eq!(d.b_a.contacts.len(), 1);
    assert_eq!(
        d.b_a.contacts[0].cv_param(MS_contact_name).value,
        "Isabelle Lynn"
    );
    assert_eq!(d.a_b.source_file_ptrs.len(), 1);
    assert!(d.a_b.source_file_ptrs[0].has_cv_param(MS_Thermo_RAW_format));
    assert_eq!(d.b_a.source_file_ptrs.len(), 1);
    assert!(!d.b_a.source_file_ptrs[0].has_cv_param(MS_Thermo_RAW_format));
}

#[test]
fn test_sample() {
    let mut a = Sample::new("id1", "name1");
    let mut b = Sample::new("id1", "name1");
    a.user_params.push(up("common"));
    b.user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());
    a.cv_params.push(CVParam::new(MS_peak_intensity));
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_component_and_source() {
    let mut a = Component::default();
    let mut b = Component::default();
    a.user_params.push(up("common"));
    b.user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());
    a.order = 420;
    b.order = 421;
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_component_type_is_not_compared() {
    // pwiz diffs the type into discarded locals
    let a = Component::new(ComponentType::Source, 1);
    let b = Component::new(ComponentType::Detector, 1);
    assert!(!diff(&a, &b).is_different());
}

#[test]
fn test_component_list() {
    let mut a = ComponentList::default();
    let mut b = ComponentList::default();
    for (t, o) in [
        (ComponentType::Source, 1),
        (ComponentType::Analyzer, 2),
        (ComponentType::Detector, 3),
    ] {
        a.push(Component::new(t, o));
        b.push(Component::new(t, o));
    }
    a[0].user_params.push(up("common"));
    b[0].user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());

    a[1].user_params.push(up("common"));
    b[1].user_params.push(up("common"));
    a[1].user_params.push(up("a only"));
    b[1].user_params.push(up("b only"));
    a[2].user_params.push(up("a only"));
    b[2].user_params.push(up("b only"));
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_software() {
    let mut a = Software::new("msdata");
    a.version = "4.20".into();
    a.set_cv(MS_ionization_type);
    let mut b = a.clone();
    assert!(!diff(&a, &b).is_different());
    b.version = "4.21".into();
    assert!(diff(&a, &b).is_different());

    let mut ignore = DiffConfig::default();
    ignore.ignore_versions = true;
    assert!(!diff_with(&a, &b, &ignore).is_different());
}

#[test]
fn test_instrument_configuration() {
    let mut a = InstrumentConfiguration::new("LCQ Deca");
    a.cv_params.push(CVParam::new(MS_LCQ_Deca));
    a.cv_params
        .push(CVParam::with_value(MS_instrument_serial_number, 23433));
    a.component_list
        .push(Component::from_cvid(MS_nanoelectrospray, 1).unwrap());
    a.component_list
        .push(Component::from_cvid(MS_quadrupole_ion_trap, 2).unwrap());
    a.component_list
        .push(Component::from_cvid(MS_electron_multiplier, 3).unwrap());
    let mut b = a.clone();

    let mut sw = Software::new("XCalibur");
    sw.version = "4.20".into();
    a.software_ptr = Some(Arc::new(sw.clone()));
    b.software_ptr = Some(Arc::new(sw));
    assert!(!diff(&a, &b).is_different());

    b.set_cv(MS_reflectron_off);
    b.component_list.source_mut(0).unwrap().order = 2;
    b.component_list.detector_mut(0).unwrap().order = 1;
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_processing_method() {
    let mut a = ProcessingMethod::default();
    let mut b = ProcessingMethod::default();
    a.user_params.push(up("common"));
    b.user_params.push(up("common"));
    assert!(!diff(&a, &b).is_different());

    a.order = 420;
    b.order = 421;
    assert!(diff(&a, &b).is_different());

    b.order = 420;
    assert!(!diff(&a, &b).is_different());

    a.software_ptr = Some(Arc::new(Software::new("pwiz")));
    b.software_ptr = Some(Arc::new(Software::new("pwiz2")));
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_data_processing() {
    let mut a = DataProcessing::new("dp1");
    let mut b = a.clone();

    let mut pm1 = ProcessingMethod::default();
    let mut pm2 = ProcessingMethod::default();
    let mut pm3 = ProcessingMethod::default();
    pm1.user_params.push(up("abc"));
    pm2.user_params.push(up("def"));
    pm3.user_params.push(up("ghi"));
    let mut sw = Software::new("msdata");
    sw.version = "4.20".into();
    pm1.software_ptr = Some(Arc::new(sw.clone()));
    pm2.software_ptr = Some(Arc::new(sw));

    a.processing_methods.push(pm1.clone());
    a.processing_methods.push(pm2.clone());
    b.processing_methods.push(pm2);
    b.processing_methods.push(pm1);
    assert!(!diff(&a, &b).is_different());

    a.processing_methods.push(pm3);
    assert!(diff(&a, &b).is_different());

    let mut ignore = DiffConfig::default();
    ignore.ignore_data_processing = true;
    assert!(!diff_with(&a, &b, &ignore).is_different());
}

#[test]
fn test_scan_settings() {
    let a = ScanSettings::new("as1");
    let mut b = a.clone();
    let mut a = a;
    assert!(!diff(&a, &b).is_different());

    b.source_file_ptrs
        .push(Arc::new(SourceFile::new("source file", "", "")));
    a.targets.resize(2, Target::default());

    let d = diff(&a, &b);
    assert!(d.is_different());
    assert!(d.a_b.source_file_ptrs.is_empty());
    assert_eq!(d.b_a.source_file_ptrs.len(), 1);
    assert_eq!(d.a_b.targets.len(), 2);
    assert!(d.b_a.targets.is_empty());
}

#[test]
fn test_precursor() {
    let mut a = Precursor::default();
    a.spectrum_id = "1234".into();
    a.activation
        .cv_params
        .push(CVParam::with_value(MS_ionization_type, 420));
    a.selected_ions.resize(1, SelectedIon::default());
    a.selected_ions[0]
        .cv_params
        .push(CVParam::new(MS_reflectron_on));
    a.cv_params.push(CVParam::new(MS_reflectron_off));
    let mut b = a.clone();
    assert!(!diff(&a, &b).is_different());

    a.cv_params.push(CVParam::new(MS_reflectron_on));
    a.selected_ions[0].user_params.push(up("aaaa"));
    b.activation.user_params.push(up("bbbb"));
    b.isolation_window.set(MS_m_z, 200, CVID_Unknown);

    let d = diff(&a, &b);
    assert!(d.is_different());
    assert!(!d.a_b.selected_ions.is_empty());
    assert!(!d.a_b.selected_ions[0].user_params.is_empty());
    assert!(!d.b_a.selected_ions.is_empty());
    assert_eq!(
        d.b_a
            .isolation_window
            .cv_param(MS_m_z)
            .value_as::<i32>()
            .unwrap(),
        200
    );
}

#[test]
fn test_product() {
    let mut a = Product::default();
    a.isolation_window
        .set(MS_ionization_type, 420, CVID_Unknown);
    let mut b = a.clone();
    assert!(!diff(&a, &b).is_different());

    b.isolation_window.set(MS_m_z, 200, CVID_Unknown);
    let d = diff(&a, &b);
    assert!(d.is_different());
    assert!(d.a_b.isolation_window.cv_params.is_empty());
    assert_eq!(d.b_a.isolation_window.cv_params.len(), 1);
}

#[test]
fn test_scan() {
    let mut a = Scan::default();
    let ip = Arc::new(InstrumentConfiguration::new("LTQ FT"));
    a.cv_params
        .push(CVParam::with_value(MS_ionization_type, 420));
    a.instrument_configuration_ptr = Some(ip);
    a.scan_windows.push(ScanWindow::default());
    let mut b = a.clone();
    assert!(!diff(&a, &b).is_different());

    b.scan_windows.push(ScanWindow::new(250.0, 2000.0, MS_m_z));
    let d = diff(&a, &b);
    assert!(d.is_different());
    assert_eq!(d.b_a.scan_windows.len(), 1);
}

#[test]
fn test_scan_list() {
    let mut a = ScanList::default();
    let mut b = ScanList::default();

    let mut a1 = Scan::default();
    a1.set(MS_filter_string, "booger", CVID_Unknown);
    a1.set(MS_scan_start_time, "4.20", UO_minute);
    let a2 = Scan::default();
    // (pwiz sets these on a1 again; kept as written)
    a1.set(MS_filter_string, "goober", CVID_Unknown);
    a1.set(MS_scan_start_time, "6.66", UO_minute);

    a.scans.push(a1.clone());
    a.scans.push(a2.clone());
    b.scans.push(a2);
    b.scans.push(a1);
    assert!(!diff(&a, &b).is_different());

    a.cv_params.push(CVParam::new(MS_reflectron_on));
    assert!(diff(&a, &b).is_different());
}

#[test]
fn test_binary_data_array() {
    let mut a = BinaryDataArray {
        data: (0..10).map(|i| i as f64).collect(),
        data_processing_ptr: Some(Arc::new(DataProcessing::new("dp1"))),
        ..Default::default()
    };
    let mut b = a.clone();
    let config = DiffConfig::with_precision(1e-4);

    a.data[9] = 1.00001e10;
    b.data[9] = 1.00000e10;
    // relative precision diff (1e-5), not absolute diff (1e5)
    assert!(!diff_with(&a, &b, &config).is_different());

    b.data[9] = 1.0002e10;
    assert!(diff_with(&a, &b, &config).is_different());
}

#[test]
fn test_integer_data_array() {
    let mut a = IntegerDataArray {
        data: (0..10).collect(),
        data_processing_ptr: Some(Arc::new(DataProcessing::new("dp1"))),
        ..Default::default()
    };
    let mut b = a.clone();
    let config = DiffConfig::with_precision(1e-4);

    a.data[9] = 10_000_000_000;
    b.data[9] = 10_000_000_001;
    assert!(!diff_with(&a, &b, &config).is_different());

    b.data[9] = 20_000_000_000;
    assert!(diff_with(&a, &b, &config).is_different());
}

fn bda(data: Vec<f64>) -> BinaryDataArrayPtr {
    Arc::new(BinaryDataArray {
        data,
        ..Default::default()
    })
}

#[test]
fn test_spectrum() {
    let mut a = Spectrum::default();
    a.identity.id = "goober".into();
    a.identity.index = 1;
    a.data_processing_ptr = Some(Arc::new(DataProcessing::new("msdata")));
    let mut scan = Scan {
        instrument_configuration_ptr: Some(Arc::new(InstrumentConfiguration::new("LTQ FT"))),
        ..Default::default()
    };
    scan.param_group_ptrs
        .push(Arc::new(ParamGroup::new("CommonMS1SpectrumParams")));
    scan.cv_params
        .push(CVParam::with_units(MS_scan_start_time, 5.890500, UO_minute));
    scan.cv_params.push(CVParam::with_value(
        MS_filter_string,
        "+ c NSI Full ms [ 400.00-1800.00]",
    ));
    scan.scan_windows
        .push(ScanWindow::new(400.0, 1800.0, MS_m_z));
    a.scan_list.scans.push(scan);

    let mut b = a.clone();
    let config = DiffConfig::with_precision(1e-6);
    assert!(!diff_with(&a, &b, &config).is_different());

    b.identity.index = 4;
    b.default_array_length = 22;
    a.data_processing_ptr = Some(Arc::new(DataProcessing::new("msdata 2")));
    b.source_file_ptr = Some(Arc::new(SourceFile::new("test.raw", "", "")));
    a.precursors.push(Precursor {
        spectrum_id: "666".into(),
        ..Default::default()
    });
    let mut product = Product::default();
    product
        .isolation_window
        .set(MS_ionization_type, 420, CVID_Unknown);
    b.products.push(product);
    a.binary_data_array_ptrs.push(bda(vec![0.0; 6]));
    b.binary_data_array_ptrs.push(bda(vec![0.0; 7]));
    b.binary_data_array_ptrs
        .push(a.binary_data_array_ptrs[0].clone());

    let d = diff_with(&a, &b, &config);
    assert!(d.is_different());

    assert_eq!(d.a_b.identity.index, 1);
    assert_eq!(d.a_b.identity.id, "goober");
    assert_eq!(d.a_b.default_array_length, 0);
    assert_eq!(d.a_b.data_processing_ptr.as_ref().unwrap().id, "msdata 2");
    assert_eq!(d.a_b.precursors.len(), 1);
    assert!(d.a_b.products.is_empty());
    assert!(d.a_b.binary_data_array_ptrs.is_empty());

    assert_eq!(d.b_a.identity.index, 4);
    assert_eq!(d.b_a.identity.id, "goober");
    assert_eq!(d.b_a.default_array_length, 22);
    assert_eq!(d.b_a.data_processing_ptr.as_ref().unwrap().id, "msdata");
    assert!(d.b_a.precursors.is_empty());
    assert_eq!(d.b_a.products.len(), 1);
    assert!(d.b_a.binary_data_array_ptrs.is_empty());

    let mut b = a.clone();
    assert_eq!(a.binary_data_array_ptrs.len(), 1);
    let mut a_data = vec![0.0; 6];
    a_data[0] = 420.0;
    a.binary_data_array_ptrs[0] = bda(a_data);
    let mut b_data = vec![0.0; 6];
    b_data[0] = 420.0 + 1e-12;
    b.binary_data_array_ptrs[0] = bda(b_data.clone());
    assert!(!diff_with(&a, &b, &config).is_different());

    b_data[0] += 1e-3;
    b.binary_data_array_ptrs[0] = bda(b_data);
    assert!(diff_with(&a, &b, &config).is_different());
}

#[test]
fn test_chromatogram() {
    let mut a = Chromatogram::default();
    a.identity.id = "goober".into();
    a.identity.index = 1;
    a.data_processing_ptr = Some(Arc::new(DataProcessing::new("msdata")));
    a.binary_data_array_ptrs.push(bda(vec![0.0; 6]));
    let mut b = a.clone();
    let config = DiffConfig::with_precision(1e-6);
    assert!(!diff_with(&a, &b, &config).is_different());

    let mut a_data = vec![0.0; 6];
    a_data[0] = 420.0;
    a.binary_data_array_ptrs[0] = bda(a_data);
    let mut b_data = vec![0.0; 6];
    b_data[0] = 420.0 + 1e-12;
    b.binary_data_array_ptrs[0] = bda(b_data.clone());
    assert!(!diff_with(&a, &b, &config).is_different());

    b_data[0] += 1e-3;
    b.binary_data_array_ptrs[0] = bda(b_data);
    assert!(diff_with(&a, &b, &config).is_different());
}

fn spectrum_with_id(id: &str) -> SpectrumPtr {
    let mut s = Spectrum::default();
    s.identity.id = id.into();
    Arc::new(s)
}

fn chromatogram_with_id(id: &str) -> ChromatogramPtr {
    let mut c = Chromatogram::default();
    c.identity.id = id.into();
    Arc::new(c)
}

fn sl_diff(
    a: &SpectrumListSimple,
    b: &SpectrumListSimple,
    config: &DiffConfig,
) -> Diff<SpectrumListSimple> {
    let mut d = Diff::<SpectrumListSimple>::default();
    diff_spectrum_list(a, b, &mut d.a_b, &mut d.b_a, config).unwrap();
    d
}

fn sl_different(d: &Diff<SpectrumListSimple>) -> bool {
    !(d.a_b.empty() && d.b_a.empty())
}

fn cl_diff(
    a: &ChromatogramListSimple,
    b: &ChromatogramListSimple,
    config: &DiffConfig,
) -> Diff<ChromatogramListSimple> {
    let mut d = Diff::<ChromatogramListSimple>::default();
    diff_chromatogram_list(a, b, &mut d.a_b, &mut d.b_a, config).unwrap();
    d
}

fn cl_different(d: &Diff<ChromatogramListSimple>) -> bool {
    !(d.a_b.empty() && d.b_a.empty())
}

#[test]
fn test_spectrum_list() {
    let dc = DiffConfig::default();
    let mut a = SpectrumListSimple::default();
    let mut b = SpectrumListSimple::default();
    a.spectra.push(spectrum_with_id("420"));
    b.spectra.push(spectrum_with_id("420"));
    assert!(!sl_different(&sl_diff(&a, &b, &dc)));

    // check: dataProcessingPtr
    a.dp = Some(Arc::new(DataProcessing::new("dp")));
    assert!(sl_different(&sl_diff(&a, &b, &dc)));
    let mut ignore = DiffConfig::default();
    ignore.ignore_data_processing = true;
    assert!(!sl_different(&sl_diff(&a, &b, &ignore)));
    a.dp = None;
    assert!(!sl_different(&sl_diff(&a, &b, &dc)));

    // check: different SpectrumList::size()
    a.spectra.push(spectrum_with_id("421"));
    let d = sl_diff(&a, &b, &dc);
    assert!(sl_different(&d));
    assert_eq!(d.a_b.spectra.len(), 1);
    assert_eq!(d.a_b.spectra[0].user_params.len(), 1);

    // check: same SpectrumList::size(), different last scan number
    b.spectra.push(spectrum_with_id("422"));
    let d = sl_diff(&a, &b, &dc);
    assert!(sl_different(&d));
    assert_eq!(d.a_b.spectra.len(), 1);
    assert_eq!(d.a_b.spectra[0].identity.id, "421");
    assert_eq!(d.b_a.spectra.len(), 1);
    assert_eq!(d.b_a.spectra[0].identity.id, "422");

    // check: scan numbers match, binary data slightly different
    let b1: Vec<f64> = (0..10).map(|i| i as f64).collect();
    let mut b2 = b1.clone();
    b2[2] += 1e-7;
    let mut s2 = Spectrum::default();
    s2.identity.id = "421".into();
    s2.binary_data_array_ptrs.push(bda(b1));
    let mut s3 = Spectrum::default();
    s3.identity.id = "421".into();
    s3.binary_data_array_ptrs.push(bda(b2));
    a.spectra[1] = Arc::new(s2);
    b.spectra[1] = Arc::new(s3);

    assert!(!sl_different(&sl_diff(
        &a,
        &b,
        &DiffConfig::with_precision(1e-6)
    )));
    assert!(sl_different(&sl_diff(
        &a,
        &b,
        &DiffConfig::with_precision(1e-12)
    )));
}

#[test]
fn test_chromatogram_list() {
    let dc = DiffConfig::default();
    let mut ignore = DiffConfig::default();
    ignore.ignore_chromatograms = true;
    let mut a = ChromatogramListSimple::default();
    let mut b = ChromatogramListSimple::default();
    a.chromatograms.push(chromatogram_with_id("420"));
    b.chromatograms.push(chromatogram_with_id("420"));
    assert!(!cl_different(&cl_diff(&a, &b, &dc)));
    assert!(!cl_different(&cl_diff(&a, &b, &ignore)));

    // check: dataProcessingPtr
    a.dp = Some(Arc::new(DataProcessing::new("dp")));
    assert!(cl_different(&cl_diff(&a, &b, &dc)));
    let mut ignore_dp = DiffConfig::default();
    ignore_dp.ignore_data_processing = true;
    assert!(!cl_different(&cl_diff(&a, &b, &ignore_dp)));
    a.dp = None;
    assert!(!cl_different(&cl_diff(&a, &b, &dc)));

    // check: different ChromatogramList::size()
    a.chromatograms.push(chromatogram_with_id("421"));
    let d = cl_diff(&a, &b, &dc);
    assert!(cl_different(&d));
    assert_eq!(d.a_b.chromatograms.len(), 1);
    assert_eq!(d.a_b.chromatograms[0].user_params.len(), 1);
    assert!(!cl_different(&cl_diff(&a, &b, &ignore)));

    // check: same size, different last id
    b.chromatograms.push(chromatogram_with_id("422"));
    let d = cl_diff(&a, &b, &dc);
    assert!(cl_different(&d));
    assert_eq!(d.a_b.chromatograms.len(), 1);
    assert_eq!(d.a_b.chromatograms[0].identity.id, "421");
    assert_eq!(d.b_a.chromatograms.len(), 1);
    assert_eq!(d.b_a.chromatograms[0].identity.id, "422");
    assert!(!cl_different(&cl_diff(&a, &b, &ignore)));

    // check: ids match, binary data slightly different
    let b1: Vec<f64> = (0..10).map(|i| i as f64).collect();
    let mut b2 = b1.clone();
    b2[2] += 1e-7;
    let mut c2 = Chromatogram::default();
    c2.identity.id = "421".into();
    c2.binary_data_array_ptrs.push(bda(b1));
    let mut c3 = Chromatogram::default();
    c3.identity.id = "421".into();
    c3.binary_data_array_ptrs.push(bda(b2));
    a.chromatograms[1] = Arc::new(c2);
    b.chromatograms[1] = Arc::new(c3);

    assert!(!cl_different(&cl_diff(
        &a,
        &b,
        &DiffConfig::with_precision(1e-6)
    )));
    assert!(cl_different(&cl_diff(
        &a,
        &b,
        &DiffConfig::with_precision(1e-12)
    )));
    assert!(!cl_different(&cl_diff(&a, &b, &ignore)));
}

#[test]
fn test_run() {
    let mut a = Run {
        id: "goober".into(),
        start_time_stamp: "20 April 2004 4:20pm".into(),
        ..Default::default()
    };
    let mut b = Run {
        id: "goober".into(),
        start_time_stamp: "20 April 2004 4:20pm".into(),
        ..Default::default()
    };
    assert!(!diff(&a, &b).is_different());

    b.id = "raisinet".into();
    let mut sl = SpectrumListSimple::default();
    sl.spectra.push(spectrum_with_id("spectrum1"));
    a.spectrum_list_ptr = Some(Arc::new(sl));
    let mut cl = ChromatogramListSimple::default();
    cl.chromatograms.push(chromatogram_with_id("chromatogram1"));
    b.chromatogram_list_ptr = Some(Arc::new(cl));

    // same ref id
    a.default_instrument_configuration_ptr = Some(Arc::new(InstrumentConfiguration::new(
        "instrumentConfiguration",
    )));
    b.default_instrument_configuration_ptr = Some(Arc::new(InstrumentConfiguration::new(
        "instrumentConfiguration",
    )));
    b.sample_ptr = Some(Arc::new(Sample::new("sample", "")));
    a.default_source_file_ptr = Some(Arc::new(SourceFile::new("source file", "", "")));

    let d = diff(&a, &b);
    assert!(d.is_different());

    let a_b_sl = d.a_b.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(a_b_sl.size(), 1);
    assert_eq!(a_b_sl.spectrum(0, false).unwrap().user_params.len(), 1);

    let a_b_cl = d.a_b.chromatogram_list_ptr.as_ref().unwrap();
    assert_eq!(a_b_cl.size(), 1);
    assert_eq!(a_b_cl.chromatogram(0, false).unwrap().user_params.len(), 1);

    assert!(d.a_b.default_instrument_configuration_ptr.is_none());
    assert!(d.b_a.default_instrument_configuration_ptr.is_none());
    assert!(d.a_b.sample_ptr.is_none());
    assert!(!d.b_a.sample_ptr.as_ref().unwrap().empty());
    assert!(d.a_b.default_source_file_ptr.is_some());
    assert!(d.b_a.default_source_file_ptr.is_none());
    assert!(d.a_b.start_time_stamp.is_empty());
    assert!(d.b_a.start_time_stamp.is_empty());
}

#[test]
fn test_msdata() {
    let mut a = MSData::new();
    let mut b = MSData::new();
    a.id = "goober".into();
    b.id = "goober".into();
    assert!(!diff(&a, &b).is_different());

    a.accession = "different".into();
    b.set_version("version");
    a.cvs.push(CV::default());
    b.file_description
        .file_content
        .cv_params
        .push(CVParam::new(MS_reflectron_on));
    a.param_group_ptrs.push(Arc::new(ParamGroup::new("pg")));
    b.sample_ptrs.push(Arc::new(Sample::new("sample", "")));
    a.instrument_configuration_ptrs
        .push(Arc::new(InstrumentConfiguration::new(
            "instrumentConfiguration",
        )));
    b.software_ptrs.push(Arc::new(Software::new("software")));
    a.data_processing_ptrs
        .push(Arc::new(DataProcessing::new("dataProcessing")));
    b.run.id = "run".into();
    b.scan_settings_ptrs
        .push(Arc::new(ScanSettings::new("scanSettings")));

    let d = diff(&a, &b);
    assert!(d.is_different());

    assert_eq!(d.a_b.accession, "different");
    assert!(d.b_a.accession.is_empty());
    assert_eq!(d.a_b.id, format!("{} ({})", a.id, a.version()));
    assert_eq!(d.b_a.id, format!("{} ({})", b.id, b.version()));
    assert_eq!(d.a_b.cvs.len(), 1);
    assert!(d.b_a.cvs.is_empty());
    assert!(d.a_b.file_description.empty());
    assert!(!d.b_a.file_description.empty());
    assert!(!d.a_b.param_group_ptrs.is_empty());
    assert!(d.b_a.param_group_ptrs.is_empty());
    assert!(d.a_b.sample_ptrs.is_empty());
    assert!(!d.b_a.sample_ptrs.is_empty());
    assert!(!d.a_b.instrument_configuration_ptrs.is_empty());
    assert!(d.b_a.instrument_configuration_ptrs.is_empty());
    assert!(d.a_b.software_ptrs.is_empty());
    assert!(!d.b_a.software_ptrs.is_empty());
    assert!(!d.a_b.data_processing_ptrs.is_empty());
    assert!(d.b_a.data_processing_ptrs.is_empty());
    assert!(d.a_b.run.empty());
    assert!(!d.b_a.run.empty());
    assert!(d.a_b.scan_settings_ptrs.is_empty());
    assert!(!d.b_a.scan_settings_ptrs.is_empty());
}

fn tiny() -> MSData {
    let mut msd = MSData::new();
    initialize_tiny(&mut msd);
    msd
}

#[test]
fn test_binary_data_only() {
    let tiny = tiny();
    let mut tinier = MSData::new();
    let mut sl = SpectrumListSimple::default();
    let mut cl = ChromatogramListSimple::default();

    let tsl = tiny.run.spectrum_list_ptr.as_ref().unwrap();
    for i in 0..tsl.size() {
        let from = tsl.spectrum(i, true).unwrap();
        let mut to = Spectrum::default();
        for a in &from.binary_data_array_ptrs {
            to.binary_data_array_ptrs.push(bda(a.data.clone()));
        }
        // copy "important" scan metadata
        to.default_array_length = from.default_array_length;
        to.scan_list = from.scan_list.clone();
        to.precursors = from
            .precursors
            .iter()
            .map(|p| Precursor {
                selected_ions: p.selected_ions.clone(),
                ..Default::default()
            })
            .collect();
        sl.spectra.push(Arc::new(to));
    }
    let tcl = tiny.run.chromatogram_list_ptr.as_ref().unwrap();
    for i in 0..tcl.size() {
        let from = tcl.chromatogram(i, true).unwrap();
        let mut to = Chromatogram::default();
        for a in &from.binary_data_array_ptrs {
            to.binary_data_array_ptrs.push(bda(a.data.clone()));
        }
        to.default_array_length = from.default_array_length;
        cl.chromatograms.push(Arc::new(to));
    }
    tinier.run.spectrum_list_ptr = Some(Arc::new(sl));
    tinier.run.chromatogram_list_ptr = Some(Arc::new(cl));

    assert!(diff(&tiny, &tinier).is_different());

    let mut config = DiffConfig::default();
    config.ignore_metadata = true;
    config.ignore_identity = true;
    let d = diff_with(&tiny, &tinier, &config);
    assert!(!d.is_different(), "{d}");
}

#[test]
fn test_max_precision_diff() {
    let config = DiffConfig::with_precision(1e-6);
    let eps = f64::EPSILON;

    let e = BinaryDataArray {
        data: vec![3.0],
        ..Default::default()
    };
    let f = BinaryDataArray {
        data: vec![3.0000001],
        ..Default::default()
    };
    // no diff for a diff of 1e-7
    assert!(!diff_with(&e, &f, &config).is_different());

    let c = Arc::new(BinaryDataArray {
        data: vec![3.0, 2.0],
        ..Default::default()
    });
    let dd = Arc::new(BinaryDataArray {
        data: vec![3.0000001, 2.0001],
        ..Default::default()
    });
    let a = Arc::new(BinaryDataArray {
        data: vec![3.0, 2.0, 1.0],
        ..Default::default()
    });
    let b = Arc::new(BinaryDataArray {
        data: vec![3.0000001, 2.0001, 1.001],
        ..Default::default()
    });

    let d = diff_with(&*a, &*b, &config);
    assert!(d.is_different());
    assert!(diff_with(&*c, &*dd, &config).is_different());
    assert!(!d.a_b.user_params.is_empty());
    assert!(!d.b_a.user_params.is_empty());
    let max: f64 = d
        .a_b
        .user_param("Binary data array difference")
        .value_as()
        .unwrap();
    assert!((max - 0.001).abs() <= eps);

    let spectrum = |arr: &BinaryDataArrayPtr| {
        let mut s = Spectrum::default();
        s.binary_data_array_ptrs.push(arr.clone());
        Arc::new(s)
    };
    let chromatogram = |arr: &BinaryDataArrayPtr| {
        let mut s = Chromatogram::default();
        s.binary_data_array_ptrs.push(arr.clone());
        Arc::new(s)
    };
    let sls_a = SpectrumListSimple {
        spectra: vec![spectrum(&a), spectrum(&c)],
        dp: None,
    };
    let sls_b = SpectrumListSimple {
        spectra: vec![spectrum(&b), spectrum(&c)],
        dp: None,
    };
    let cls_a = ChromatogramListSimple {
        chromatograms: vec![chromatogram(&a), chromatogram(&c)],
        dp: None,
    };
    let cls_b = ChromatogramListSimple {
        chromatograms: vec![chromatogram(&b), chromatogram(&dd)],
        dp: None,
    };

    let run_a = Run {
        spectrum_list_ptr: Some(Arc::new(sls_a.clone())),
        chromatogram_list_ptr: Some(Arc::new(cls_a.clone())),
        ..Default::default()
    };
    let run_b = Run {
        spectrum_list_ptr: Some(Arc::new(sls_b.clone())),
        chromatogram_list_ptr: Some(Arc::new(cls_b.clone())),
        ..Default::default()
    };
    let dr = diff_with(&run_a, &run_b, &config);
    assert!(dr.is_different());
    assert!(!dr.a_b.user_params.is_empty());
    assert!(!dr.b_a.user_params.is_empty());

    let val = |pc: &ParamContainer, name: &str| -> f64 { pc.user_param(name).value_as().unwrap() };
    for side in [&dr.a_b, &dr.b_a] {
        assert!((val(side, "Spectrum binary data array difference") - 0.001).abs() <= eps);
        assert!((val(side, "Chromatogram binary data array difference") - 0.001).abs() <= eps);
        let s0 = side
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .spectrum(0, false)
            .unwrap();
        assert!(!s0.user_params.is_empty());
        assert!((val(&s0, "Binary data array difference") - 0.001).abs() <= eps);
        let c0 = side
            .chromatogram_list_ptr
            .as_ref()
            .unwrap()
            .chromatogram(0, false)
            .unwrap();
        assert!(!c0.user_params.is_empty());
        assert!((val(&c0, "Binary data array difference") - 0.001).abs() <= eps);
    }

    assert!(
        (list_max_precision_diff(&sl_diff(&sls_a, &sls_a, &config).a_b.dp).unwrap()).abs() <= eps
    );
    assert!(
        (list_max_precision_diff(&sl_diff(&sls_a, &sls_b, &config).a_b.dp).unwrap() - 0.001).abs()
            <= eps
    );
    assert!(
        (list_max_precision_diff(&cl_diff(&cls_a, &cls_a, &config).a_b.dp).unwrap()).abs() <= eps
    );
    assert!(
        (list_max_precision_diff(&cl_diff(&cls_a, &cls_b, &config).a_b.dp).unwrap() - 0.001).abs()
            <= eps
    );
}

/// Replaces the spectrum/chromatogram at `index` of an in-memory list (pwiz edits through the pointer).
fn edit_spectrum(msd: &mut MSData, index: usize, edit: impl FnOnce(&mut Spectrum)) {
    let list = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let mut sl = list
        .downcast_ref::<SpectrumListSimple>()
        .expect("SpectrumListSimple")
        .clone();
    edit(Arc::make_mut(&mut sl.spectra[index]));
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
}

fn edit_chromatogram(msd: &mut MSData, index: usize, edit: impl FnOnce(&mut Chromatogram)) {
    let list = msd.run.chromatogram_list_ptr.as_ref().unwrap();
    let mut cl = list
        .downcast_ref::<ChromatogramListSimple>()
        .expect("ChromatogramListSimple")
        .clone();
    edit(Arc::make_mut(&mut cl.chromatograms[index]));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
}

#[test]
fn test_msdiff_update() {
    let mut tiny1 = tiny();
    let mut tiny2 = tiny();
    let d = diff(&tiny1, &tiny2);
    assert!(!d.is_different(), "{d}");
    assert_eq!(d.report().unwrap(), "");

    // metadata differences
    tiny1.id = "ego".into();
    tiny1.run.id = "superego".into();
    // spectral differences
    edit_spectrum(&mut tiny1, 0, |s| s.identity.id = "tiny1".into());
    edit_spectrum(&mut tiny2, 1, |s| s.identity.id = "tiny2".into());
    // chromatogram differences
    edit_chromatogram(&mut tiny1, 0, |c| c.identity.id = "zumas".into());

    let d = diff(&tiny1, &tiny2);
    assert!(d.is_different());
    let report = d.report().unwrap();
    assert!(
        report.starts_with("+\n  msdata:\n    id: ego\n"),
        "{report}"
    );
    assert!(report.contains("id: tiny1"), "{report}");
    assert!(report.contains("id: zumas"), "{report}");

    tiny1.run.spectrum_list_ptr = None;
    let d = diff(&tiny1, &tiny2);
    assert!(d.is_different());
    let report = d.report().unwrap();
    assert!(
        report.contains("in SpectrumList diff: SpectrumList sizes differ (expected 5, got 0)"),
        "{report}"
    );
}

// ---------------------------------------------------------------------------
// Beyond DiffTest.cpp: value rules, config flags, msdiff command line
// ---------------------------------------------------------------------------

fn cv_same(a: &str, b: &str, config: &DiffConfig) -> bool {
    let p = |v: &str| CVParam::with_value(MS_scan_start_time, v);
    !diff_with(&p(a), &p(b), config).is_different()
}

#[test]
fn cv_param_value_rules() {
    let c = DiffConfig::default();
    assert!(cv_same("420", "420", &c));
    assert!(cv_same("007", "7", &c));
    assert!(!cv_same("1a", "1b", &c));
    assert!(!cv_same("1a", "1a ", &c));
    assert!(cv_same("1.0000001", "1.0000002", &c));
    assert!(!cv_same("1.00001", "1.00002", &c));
    // 'E' is float-like but not in "01234567890.e-": compared as strings
    assert!(!cv_same("1.0E5", "100000", &c));
    assert!(cv_same("1.0e5", "100000.0", &c));
    assert!(!cv_same("abc", "abd", &c));
    // precision 1e-3 means 3 significant figures
    let p3 = DiffConfig::with_precision(1e-3);
    assert!(cv_same("1.0001", "1.0004", &p3));
    assert!(!cv_same("1.01", "1.02", &p3));

    // the result carries |a-b| for context
    let d = diff(
        &CVParam::with_value(MS_scan_start_time, "1.5"),
        &CVParam::with_value(MS_scan_start_time, "2.5"),
    );
    assert_eq!(d.a_b.value, "1");
    assert_eq!(d.a_b.cvid, MS_scan_start_time);

    // units are compared
    let a = CVParam::with_units(MS_scan_start_time, "1", UO_minute);
    let b = CVParam::with_units(MS_scan_start_time, "1", UO_second);
    assert!(diff(&a, &b).is_different());
}

#[test]
fn param_group_ids_ignore_versions() {
    let a = ParamGroup::new("pwiz_3.0.1");
    let b = ParamGroup::new("pwiz_3.0.2");
    assert!(diff(&a, &b).is_different());
    let mut config = DiffConfig::default();
    config.ignore_versions = true;
    assert!(!diff_with(&a, &b, &config).is_different());
    // needs exactly two dots
    let c = ParamGroup::new("pwiz_3.1");
    let d = ParamGroup::new("pwiz_3.2");
    assert!(diff_with(&c, &d, &config).is_different());
}

#[test]
fn ignore_metadata_keeps_important_scan_metadata() {
    let mut a = Spectrum::default();
    a.identity.id = "s".into();
    a.identity.index = 0;
    a.set(MS_ms_level, 2, CVID_Unknown);
    let mut b = a.clone();
    b.set(MS_ms_level, 3, CVID_Unknown);
    let mut config = DiffConfig::default();
    config.ignore_metadata = true;
    // spectrum cvParams are metadata
    assert!(!diff_with(&a, &b, &config).is_different());
    assert!(diff(&a, &b).is_different());

    // selected ions are important metadata
    a.precursors.push(Precursor::new(500.0));
    b.precursors.push(Precursor::new(500.1));
    assert!(diff_with(&a, &b, &config).is_different());

    // identity is compared unless ignore_identity
    let mut c = a.clone();
    c.identity.id = "t".into();
    assert!(diff_with(&a, &c, &config).is_different());
    config.ignore_identity = true;
    assert!(!diff_with(&a, &c, &config).is_different());
}

#[test]
fn array_count_and_extra_arrays() {
    let mut a = Spectrum::default();
    a.binary_data_array_ptrs.push(bda(vec![1.0, 2.0]));
    a.binary_data_array_ptrs.push(bda(vec![3.0, 4.0]));
    let mut b = a.clone();
    b.binary_data_array_ptrs.push(bda(vec![5.0, 6.0]));
    let d = diff(&a, &b);
    assert!(d.is_different());
    assert_eq!(d.a_b.user_params[0].name, "Binary data array count: 2");
    let mut config = DiffConfig::default();
    config.ignore_extra_binary_data_arrays = true;
    assert!(!diff_with(&a, &b, &config).is_different());

    // fewer than 2 arrays with ignore_extra_binary_data_arrays is a difference
    let mut one = Spectrum::default();
    one.binary_data_array_ptrs.push(bda(vec![1.0]));
    assert!(diff_with(&one, &one.clone(), &config).is_different());

    // same total count but different double/int split: pwiz throws
    let mut x = Spectrum::default();
    x.binary_data_array_ptrs.push(bda(vec![1.0]));
    x.binary_data_array_ptrs.push(bda(vec![1.0]));
    let mut y = Spectrum::default();
    y.binary_data_array_ptrs.push(bda(vec![1.0]));
    y.integer_data_array_ptrs.push(Arc::new(IntegerDataArray {
        data: vec![1],
        ..Default::default()
    }));
    assert!(Diff::new(&x, &y, &DiffConfig::default()).is_err());
}

#[test]
fn array_length_difference() {
    let a = BinaryDataArray {
        data: vec![1.0, 2.0],
        ..Default::default()
    };
    let b = BinaryDataArray {
        data: vec![1.0],
        ..Default::default()
    };
    let d = diff(&a, &b);
    assert!(d.is_different());
    assert_eq!(d.a_b.user_params[0].name, "Binary data array size: 2");
    assert_eq!(d.b_a.user_params[0].name, "Binary data array size: 1");
}

#[test]
fn array_relative_difference_quirks() {
    // denominator is min(a, b): negative values never exceed precision
    let a = BinaryDataArray {
        data: vec![-1.0],
        ..Default::default()
    };
    let b = BinaryDataArray {
        data: vec![-2.0],
        ..Default::default()
    };
    assert!(!diff(&a, &b).is_different());
    // zero denominator becomes 1 (absolute difference)
    let z = BinaryDataArray {
        data: vec![0.0],
        ..Default::default()
    };
    let w = BinaryDataArray {
        data: vec![1e-7],
        ..Default::default()
    };
    assert!(!diff(&z, &w).is_different());
    // NaN never compares greater
    let n = BinaryDataArray {
        data: vec![f64::NAN],
        ..Default::default()
    };
    assert!(!diff(&n, &z).is_different());
}

#[test]
fn find_result_mismatch() {
    // equal spectra whose id is found at different positions
    let mut a = SpectrumListSimple::default();
    let mut b = SpectrumListSimple::default();
    let mk = |id: &str, index: usize| {
        let mut s = Spectrum::default();
        s.identity.id = id.into();
        s.identity.index = index;
        Arc::new(s)
    };
    a.spectra.push(mk("x", 0));
    a.spectra.push(mk("y", 1));
    b.spectra.push(mk("y", 0));
    b.spectra.push(mk("y", 1));
    let d = sl_diff(&a, &b, &DiffConfig::default());
    let found = d
        .a_b
        .spectra
        .iter()
        .any(|s| s.user_param("find() result").value == "1");
    assert!(found);
}

#[test]
fn ignore_spectra_and_chromatograms() {
    let mut t1 = tiny();
    let t2 = tiny();
    edit_spectrum(&mut t1, 0, |s| s.default_array_length += 1);
    edit_chromatogram(&mut t1, 0, |c| c.default_array_length += 1);
    assert!(diff(&t1, &t2).is_different());
    let mut config = DiffConfig::default();
    config.ignore_spectra = true;
    config.ignore_chromatograms = true;
    let d = diff_with(&t1, &t2, &config);
    assert!(!d.is_different(), "{d}");
    assert_eq!(d.report().unwrap(), "");
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn msdiff_command_line() {
    use crate::msdiff::parse_command_line;
    let c = parse_command_line(&args(&["a.mzML", "b.mzML"])).unwrap();
    assert_eq!(c.filenames, args(&["a.mzML", "b.mzML"]));
    assert_eq!(c.diff_config, DiffConfig::default());

    for form in [
        &["-p", "1e-3", "a", "b"][..],
        &["-p1e-3", "a", "b"],
        &["--precision", "1e-3", "a", "b"],
        &["--precision=1e-3", "a", "b"],
        &["--prec", "1e-3", "a", "b"],
        &["a", "-p", "1e-3", "b"],
    ] {
        let c = parse_command_line(&args(form)).unwrap();
        assert_eq!(c.diff_config.precision, 1e-3, "{form:?}");
        assert!(!c.diff_config.ignore_metadata);
    }
    for form in [
        &["-i", "a", "b"][..],
        &["--ignore", "a", "b"],
        &["--ig", "a", "b"],
    ] {
        assert!(
            parse_command_line(&args(form))
                .unwrap()
                .diff_config
                .ignore_metadata
        );
    }

    let usage = parse_command_line(&args(&["a"])).unwrap_err();
    assert!(usage.starts_with("Usage: msdiff [options] filename1 filename2\n"));
    assert!(parse_command_line(&args(&[])).is_err());
    assert!(parse_command_line(&args(&["a", "b", "c"])).is_err());
    assert_eq!(
        parse_command_line(&args(&["--bogus", "a", "b"])).unwrap_err(),
        "unrecognised option '--bogus'"
    );
    assert_eq!(
        parse_command_line(&args(&["-p", "abc", "a", "b"])).unwrap_err(),
        "the argument ('abc') for option '--precision' is invalid"
    );
    assert!(parse_command_line(&args(&["a", "b", "-p"])).is_err());
}

#[test]
fn msdiff_exit_codes_without_readers() {
    use crate::msdiff::{default_readers, main_with};
    let readers = default_readers();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        main_with(&args(&["only-one"]), &readers, &mut out, &mut err),
        1
    );
    assert!(String::from_utf8_lossy(&err).starts_with("Usage: msdiff"));

    let dir = std::env::temp_dir().join(format!("msc-diff-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("x.txt");
    std::fs::write(&f, "not a mass spec file").unwrap();
    let f = f.to_string_lossy().to_string();
    let mut err = Vec::new();
    assert_eq!(main_with(&args(&[&f, &f]), &readers, &mut out, &mut err), 1);
    assert_eq!(
        String::from_utf8_lossy(&err),
        "[MSDataFile::readFile()] Unsupported file format.\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------
// Robustness (no panics) and strict mode
// ---------------------------------------------------------------------------

#[test]
fn diff_ids_non_ascii_does_not_panic() {
    let mut config = DiffConfig::default();
    config.ignore_versions = true;
    let a = ParamGroup::new("é1.0.0");
    let b = ParamGroup::new("éé1.0.1");
    assert!(diff_with(&a, &b, &config).is_different());
    let c = ParamGroup::new("ü_1.2.3");
    let d = ParamGroup::new("ü_1.2.4");
    assert!(!diff_with(&c, &d, &config).is_different());
}

#[test]
fn degenerate_precision_does_not_panic() {
    // pwiz (x86): (int)|log10(p)| is INT_MIN for p <= 0, giving 1 significant figure
    for p in [0.0, -1.0, f64::NAN, 1e300, f64::MIN_POSITIVE, 5e-324] {
        let config = DiffConfig::with_precision(p);
        let _ = cv_same("1.5", "1.6", &config);
        let a = BinaryDataArray {
            data: vec![1.0, 2.0],
            ..Default::default()
        };
        let _ = diff_with(&a, &a.clone(), &config);
    }
    assert!(cv_same("1.5", "1.6", &DiffConfig::with_precision(0.0)));
    assert!(!cv_same("1.5", "2.5", &DiffConfig::with_precision(0.0)));
    // oracle: -p -1 makes every spectrum different (0 > -1 + epsilon)
    let t = tiny();
    assert!(diff_with(&t, &tiny(), &DiffConfig::with_precision(-1.0)).is_different());
    assert!(!diff_with(&t, &tiny(), &DiffConfig::with_precision(0.0)).is_different());
}

#[test]
fn msdiff_non_ascii_arguments() {
    use crate::msdiff::parse_command_line;
    assert!(parse_command_line(&args(&["-é", "a", "b"])).is_err());
    assert!(parse_command_line(&args(&["-pé", "a", "b"])).is_err());
    assert!(parse_command_line(&args(&["-iü", "a", "b"])).is_err());
    let c = parse_command_line(&args(&["--strict", "é.mzML", "b"])).unwrap();
    assert!(c.diff_config.strict);
    assert_eq!(c.filenames[0], "é.mzML");
}

fn arr(v: Vec<f64>) -> BinaryDataArray {
    BinaryDataArray {
        data: v,
        ..Default::default()
    }
}

#[test]
fn strict_arrays() {
    let s = DiffConfig::strict();
    let pwiz = DiffConfig::default();
    let cases: [(f64, f64, bool, bool); 9] = [
        // (a, b, pwiz differs, strict differs)
        (-1.0, -2.0, false, true),
        (f64::NAN, 0.0, false, true),
        (f64::NAN, f64::NAN, false, false),
        (0.0, 1e-9, false, true),
        (0.0, 1e-13, false, false),
        (100.0, 100.00001, false, false),
        (100.0, 100.001, true, true),
        (f64::INFINITY, f64::INFINITY, false, false),
        (1.0, f64::INFINITY, true, true),
    ];
    for (a, b, p, st) in cases {
        let (x, y) = (arr(vec![a]), arr(vec![b]));
        assert_eq!(diff_with(&x, &y, &pwiz).is_different(), p, "pwiz {a} {b}");
        assert_eq!(diff_with(&x, &y, &s).is_different(), st, "strict {a} {b}");
    }
    let i = |v: i64| IntegerDataArray {
        data: vec![v],
        ..Default::default()
    };
    assert!(!diff_with(&i(10_000_000_000), &i(10_000_000_001), &pwiz).is_different());
    assert!(diff_with(&i(10_000_000_000), &i(10_000_000_001), &s).is_different());
    assert!(!diff_with(&i(-5), &i(5), &pwiz).is_different());
    assert!(diff_with(&i(-5), &i(5), &s).is_different());

    // spectrum level carries the measure through
    let mut sa = Spectrum::default();
    sa.binary_data_array_ptrs.push(bda(vec![-1.0]));
    let mut sb = Spectrum::default();
    sb.binary_data_array_ptrs.push(bda(vec![-2.0]));
    let d = diff_with(&sa, &sb, &s);
    assert!(d.is_different());
    assert_eq!(
        d.a_b.user_param("Binary data array difference").value,
        "0.5"
    );
}

#[test]
fn strict_cv_params() {
    let s = DiffConfig::strict();
    assert!(cv_same("1.0E5", "100000", &s));
    assert!(cv_same("007", "7", &s));
    assert!(!cv_same("1.00001", "1.00002", &s));
    assert!(cv_same("1.0000001", "1.0000002", &s));
    assert!(!cv_same("1a", "1b", &s));
    assert!(!cv_same("abc", "abd", &s));
    assert!(!cv_same("3.91191e05", "3.91192e05", &s));
    assert!(cv_same("3.911910e05", "3.9119100001e05", &s));
}

#[test]
fn strict_ordered_vectors() {
    let s = DiffConfig::strict();
    let mut a = Spectrum::default();
    a.set_cv(MS_MSn_spectrum);
    a.set(MS_ms_level, 2, CVID_Unknown);
    let mut reordered = Spectrum::default();
    reordered.set(MS_ms_level, 2, CVID_Unknown);
    reordered.set_cv(MS_MSn_spectrum);
    assert!(!diff(&a, &reordered).is_different());
    assert!(diff_with(&a, &reordered, &s).is_different());

    let mut dup = a.clone();
    dup.cv_params.push(CVParam::new(MS_MSn_spectrum));
    assert!(!diff(&a, &dup).is_different());
    assert!(diff_with(&a, &dup, &s).is_different());

    let mut p1 = Precursor::new(500.0);
    p1.selected_ions.push(SelectedIon::new(600.0));
    let mut p2 = Precursor::new(600.0);
    p2.selected_ions.push(SelectedIon::new(500.0));
    assert!(!diff(&p1, &p2).is_different());
    assert!(diff_with(&p1, &p2, &s).is_different());

    // identical documents are the same in strict mode
    assert!(!diff_with(&tiny(), &tiny(), &s).is_different());
}
