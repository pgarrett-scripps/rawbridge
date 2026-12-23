// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzXML_Test.cpp and
// SpectrumList_mzXML_Test.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! pwiz's mzXML serializer and spectrum list tests.

use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_formats::mzxml::{
    SerializerConfig, Source, SpectrumListMzXML, serializer_read, write_mzxml,
};
use rawbridge_msdata::io::NoProgress;
use rawbridge_msdata::model::examples::initialize_tiny;
use rawbridge_msdata::model::*;
use std::sync::Arc;

fn write(msd: &MSData, config: &SerializerConfig) -> Vec<u8> {
    let mut out = Vec::new();
    write_mzxml(msd, &mut out, config, &mut NoProgress).unwrap();
    out
}

/// Serializer_mzXML_Test::testWriteRead(msd, config)
fn test_write_read(msd: &MSData, config: &SerializerConfig) {
    let bytes = write(msd, config);
    let msd2 =
        serializer_read(Arc::new(Source::from_bytes(bytes.clone())), config.indexed).unwrap();
    let diff_config = DiffConfig {
        ignore_metadata: true,
        ignore_chromatograms: true,
        ..Default::default()
    };
    let diff = diff_msdata(msd, &msd2, &diff_config).unwrap();
    assert!(
        !diff.is_different(),
        "{}\n{}",
        diff.report().unwrap(),
        String::from_utf8_lossy(&bytes)
    );
}

#[test]
fn serializer_write_read() {
    let mut msd = MSData::new();
    initialize_tiny(&mut msd);

    // remove the last spectrum since it is not written to mzXML (other source file)
    let mut list = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .downcast_ref::<SpectrumListSimple>()
        .unwrap()
        .clone();
    list.spectra.pop();
    msd.run.spectrum_list_ptr = Some(Arc::new(list));

    let mut config = SerializerConfig::default();
    assert_eq!(
        config.binary_encoder.precision,
        rawbridge_msdata::numcodec::Precision::Bits64
    );
    test_write_read(&msd, &config);

    config.binary_encoder.precision = rawbridge_msdata::numcodec::Precision::Bits32;
    test_write_read(&msd, &config);

    config.indexed = false;
    test_write_read(&msd, &config);
}

/// SpectrumList_mzXML_Test::test(indexed)
fn spectrum_list_test(indexed: bool) {
    let mut tiny = MSData::new();
    initialize_tiny(&mut tiny);
    let config = SerializerConfig {
        indexed,
        ..Default::default()
    };
    let bytes = write(&tiny, &config);
    let src = Arc::new(Source::from_bytes(bytes));

    // dummy would normally be read in from file
    let mut dummy = MSData::new();
    let mut sf = SourceFile::new("tiny1.yep", "", "");
    sf.set_cv(MS_Bruker_Agilent_YEP_format);
    sf.set_cv(MS_Bruker_Agilent_YEP_nativeID_format);
    dummy.file_description.source_file_ptrs.push(Arc::new(sf));
    let mut pwiz = Software::new("pwiz");
    pwiz.set_cv(MS_ProteoWizard_software);
    let pwiz = Arc::new(pwiz);
    dummy.software_ptrs.push(pwiz.clone());
    let mut ic = InstrumentConfiguration::new("1");
    ic.set_cv(MS_LCQ_Deca);
    ic.user_params
        .push(UserParam::new("doobie", "420", "", CVID_Unknown));
    dummy.instrument_configuration_ptrs.push(Arc::new(ic));
    let mut dp = DataProcessing::new("DP1");
    let mut pm = ProcessingMethod::default();
    pm.set_cv(MS_Conversion_to_mzML);
    pm.software_ptr = Some(pwiz);
    dp.processing_methods.push(pm);
    dummy.data_processing_ptrs.push(Arc::new(dp));

    // an unindexed input is fine: the index is optional, so it is created
    let sl = SpectrumListMzXML::create(src, &dummy, indexed).unwrap();

    // check easy functions
    assert_eq!(sl.size(), 4);
    assert_eq!(sl.find("scan=19"), 0);
    assert_eq!(sl.find_name_value("scan", "19").unwrap(), vec![0]);
    assert_eq!(sl.find("scan=20"), 1);
    assert_eq!(sl.find_name_value("scan", "20").unwrap(), vec![1]);
    assert_eq!(sl.find("scan=21"), 2);
    assert_eq!(sl.find_name_value("scan", "21").unwrap(), vec![2]);

    // check scan 19
    assert_eq!(sl.spectrum_identity(0).unwrap().index, 0);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=19");
    assert_ne!(sl.spectrum_identity(0).unwrap().source_file_position, -1);

    let s = sl.spectrum(0, false).unwrap();
    assert_eq!(s.identity.id, "scan=19");
    assert_eq!(s.identity.index, 0);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 1);
    assert!(s.has_cv_param(MS_positive_scan));
    assert_eq!(s.scan_list.scans.len(), 1);
    assert!(s.scan_list.scans[0].has_cv_param(MS_scan_start_time));
    assert_eq!(s.cv_param(MS_base_peak_intensity).value, "120053");
    assert_eq!(s.default_array_length, 15);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(s.binary_data_array_ptrs[0].has_cv_param(MS_m_z_array));
    assert!(s.binary_data_array_ptrs[1].has_cv_param(MS_intensity_array));
    assert!(
        s.binary_data_array_ptrs[0].data.is_empty() && s.binary_data_array_ptrs[1].data.is_empty()
    );

    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 15);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 15);
    for (i, p) in pairs.iter().enumerate() {
        assert!(p.mz == i as f64 && p.intensity == (15 - i) as f64);
    }

    let ic = s.scan_list.scans[0]
        .instrument_configuration_ptr
        .as_ref()
        .expect("instrument configuration");
    assert!(!ic.cv_params.is_empty()); // references resolved
    assert!(ic.user_params.len() == 1 && ic.user_params[0].name == "doobie");

    // check scan 20
    assert_eq!(sl.spectrum_identity(1).unwrap().index, 1);
    assert_eq!(sl.spectrum_identity(1).unwrap().id, "scan=20");
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.identity.id, "scan=20");
    assert_eq!(s.identity.index, 1);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    assert_eq!(s.scan_list.scans.len(), 1);
    assert_eq!(s.precursors.len(), 1);
    let p = &s.precursors[0];
    assert_eq!(p.selected_ions.len(), 1);
    assert!(p.selected_ions[0].has_cv_param(MS_selected_ion_m_z));
    assert!(p.selected_ions[0].has_cv_param(MS_peak_intensity));
    assert!(p.selected_ions[0].has_cv_param(MS_charge_state));
    assert!(p.activation.has_cv_param(MS_CID));
    assert!(p.activation.has_cv_param(MS_collision_energy));
    assert_eq!(p.spectrum_id, "scan=19"); // Serializer_mzXML::read() sets
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 10);
    for (i, p) in pairs.iter().enumerate() {
        assert!(p.mz == 2.0 * i as f64 && p.intensity == ((10 - i) * 2) as f64);
    }

    // check scan 21 (for userParam <-> nameValue)
    assert_eq!(sl.spectrum_identity(2).unwrap().index, 2);
    assert_eq!(sl.spectrum_identity(2).unwrap().id, "scan=21");
    let s = sl.spectrum(2, false).unwrap();
    assert_eq!(s.identity.id, "scan=21");
    let u = s.user_param("example");
    assert!(!u.empty());
    assert_eq!(u.name, "example");
    assert_eq!(u.value, "spectrum with no data");
    assert_eq!(u.type_, "xsd:string");

    // check scan 22 (for ETD precursor activation)
    assert_eq!(sl.spectrum_identity(3).unwrap().index, 3);
    assert_eq!(sl.spectrum_identity(3).unwrap().id, "scan=22");
    let s = sl.spectrum(3, false).unwrap();
    assert_eq!(s.identity.id, "scan=22");
    assert_eq!(s.precursors.len(), 1);
    let p = &s.precursors[0];
    assert_eq!(p.selected_ions.len(), 1);
    assert!(p.selected_ions[0].has_cv_param(MS_selected_ion_m_z));
    assert!(p.selected_ions[0].has_cv_param(MS_peak_intensity));
    assert!(p.selected_ions[0].has_cv_param(MS_charge_state));
    assert!(p.activation.has_cv_param(MS_ETD));
    assert!(p.activation.has_cv_param(MS_CID));
    assert!(p.activation.has_cv_param(MS_collision_energy));
}

#[test]
fn spectrum_list_indexed() {
    spectrum_list_test(true);
}

#[test]
fn spectrum_list_unindexed() {
    spectrum_list_test(false);
}

/// SpectrumListCacheTest.cpp testFileReads (pwiz at ed8dc8a, Apache-2.0), the reader half: a
/// metadata-only read has no binary data, and reading the same spectrum with binary data
/// afterwards gives what a fresh reader gives. The cache half (metadata-only mode) has no
/// counterpart here.
#[test]
fn delayed_binary_read() {
    let mut msd = MSData::new();
    initialize_tiny(&mut msd);
    let bytes = write(&msd, &SerializerConfig::default());
    let open = || {
        serializer_read(Arc::new(Source::from_bytes(bytes.clone())), true)
            .unwrap()
            .run
            .spectrum_list_ptr
            .unwrap()
    };
    let (fresh, cached) = (open(), open());
    let index = 3;
    let metadata = cached.spectrum(index, false).unwrap();
    let text = |s: &Spectrum| format!("{s:?}");
    assert_eq!(
        text(&fresh.spectrum(index, false).unwrap()),
        text(&metadata)
    );
    assert!(!metadata.has_binary_data());
    let s = fresh.spectrum(index, true).unwrap();
    let c = cached.spectrum(index, true).unwrap();
    assert!(s.has_binary_data() && c.has_binary_data());
    assert_eq!(text(&s), text(&c));
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    for (a, b) in s
        .binary_data_array_ptrs
        .iter()
        .zip(&c.binary_data_array_ptrs)
    {
        assert!(!a.data.is_empty());
        assert_eq!(a.data, b.data);
    }
}
