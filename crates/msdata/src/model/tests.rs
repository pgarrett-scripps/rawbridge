// Ported from ProteoWizard pwiz/data/msdata/MSDataTest.cpp, ReferencesTest.cpp, SpectrumListBaseTest.cpp,
// ChromatogramListBaseTest.cpp, SpectrumListWrapperTest.cpp, SpectrumInfoTest.cpp,
// pwiz/analysis/chromatogram_processing/ChromatogramListWrapperTest.cpp and
// pwiz/data/common/ParamTypesTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.

use crate::model::*;
use std::sync::Arc;

fn pg(id: &str) -> ParamGroupPtr {
    Arc::new(ParamGroup::new(id))
}

fn pg_with_user(id: &str, user: &str) -> ParamGroupPtr {
    let mut g = ParamGroup::new(id);
    g.user_params.push(UserParam::named(user));
    Arc::new(g)
}

// ===========================================================================
// MSDataTest.cpp
// ===========================================================================

#[test]
fn msdata_test_spectrum_list_simple() {
    let mut simple = SpectrumListSimple::default();
    assert!(simple.empty());
    simple.dp = Some(Arc::new(DataProcessing::new("dp")));
    assert!(!simple.empty());

    let mut spectrum0 = Spectrum::default();
    spectrum0.identity.index = 0;
    spectrum0.identity.id = "sample=1 period=1 cycle=123 experiment=2".into();
    let mut bd_mz = BinaryDataArray::default();
    bd_mz.data.extend((0..10).map(|i| i as f64));
    bd_mz.cv_params.push(MS_m_z_array.into());
    let mut bd_intensity = BinaryDataArray::default();
    bd_intensity.data.extend((0..10).map(|i| (10 - i) as f64));
    bd_intensity.cv_params.push(MS_intensity_array.into());
    let bd_mz = Arc::new(bd_mz);
    spectrum0.binary_data_array_ptrs.push(bd_mz.clone());
    spectrum0
        .binary_data_array_ptrs
        .push(Arc::new(bd_intensity));
    spectrum0.default_array_length = 10;

    let mut spectrum1 = Spectrum::default();
    spectrum1.identity.index = 1;
    spectrum1.identity.id = "sample=1 period=1 cycle=345 experiment=2".into();
    spectrum1.cv_params.push(MS_MSn_spectrum.into());
    spectrum1
        .cv_params
        .push(CVParam::with_value(MS_ionization_type, 420));

    simple.spectra.push(Arc::new(spectrum0));
    simple.spectra.push(Arc::new(spectrum1));
    let (s0_index, s0_id) = (0usize, simple.spectra[0].identity.id.clone());
    let s1_id = simple.spectra[1].identity.id.clone();

    let mut data = MSData::new();
    data.run.spectrum_list_ptr = Some(Arc::new(simple));
    let spectrum_list = data.run.spectrum_list_ptr.as_ref().unwrap();

    assert_eq!(spectrum_list.size(), 2);
    assert_eq!(
        spectrum_list.find("sample=1 period=1 cycle=123 experiment=2"),
        0
    );
    assert_eq!(
        spectrum_list.find("sample=1 period=1 cycle=345 experiment=2"),
        1
    );
    assert_eq!(spectrum_list.find_abbreviated("1.1.123.2", '.'), 0);
    assert_eq!(spectrum_list.find_abbreviated("1.1.345.2", '.'), 1);
    assert_eq!(
        spectrum_list.find_name_value("cycle", "123").unwrap(),
        vec![0]
    );
    assert_eq!(
        spectrum_list.find_name_value("cycle", "345").unwrap(),
        vec![1]
    );

    let identity0 = spectrum_list.spectrum_identity(0).unwrap();
    assert_eq!(identity0.index, s0_index);
    assert_eq!(identity0.id, s0_id);
    assert_eq!(spectrum_list.spectrum_identity(1).unwrap().id, s1_id);

    let mut spectrum = spectrum_list.spectrum(0, false).unwrap();
    assert_eq!(spectrum.identity.index, 0);
    assert_eq!(spectrum.identity.id, s0_id);
    // no extra copying of binary data arrays
    assert_eq!(spectrum.binary_data_array_ptrs.len(), 2);
    assert!(Arc::ptr_eq(&spectrum.binary_data_array_ptrs[0], &bd_mz));
    assert!(spectrum.binary_data_array_ptrs[0].has_cv_param(MS_m_z_array));
    assert!(spectrum.binary_data_array_ptrs[1].has_cv_param(MS_intensity_array));

    let mut mzi_pairs = Vec::new();
    spectrum.get_mz_intensity_pairs(&mut mzi_pairs).unwrap();
    assert_eq!(mzi_pairs.len(), 10);
    assert_eq!(spectrum.default_array_length, 10);
    let mut buffer = vec![MZIntensityPair::default(); spectrum.default_array_length];
    spectrum
        .get_mz_intensity_pairs_into(&mut buffer, spectrum.default_array_length)
        .unwrap();
    for i in 0..10 {
        assert_eq!(mzi_pairs[i].mz, i as f64);
        assert_eq!(mzi_pairs[i].intensity, (10 - i) as f64);
        assert_eq!(buffer[i], mzi_pairs[i]);
    }

    // setMZIntensityPairs (copy-on-write: the list's spectrum is not changed)
    let s = Arc::make_mut(&mut spectrum);
    s.binary_data_array_ptrs.clear();
    let pairs2: Vec<_> = (0..10)
        .map(|i| MZIntensityPair::new((2 * i) as f64, (3 * i) as f64))
        .collect();
    s.set_mz_intensity_pairs(&pairs2, MS_number_of_detector_counts);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(s.binary_data_array_ptrs[0].has_cv_param(MS_m_z_array));
    assert!(s.binary_data_array_ptrs[1].has_cv_param(MS_intensity_array));
    assert_eq!(
        s.binary_data_array_ptrs[1]
            .cv_param(MS_intensity_array)
            .units,
        MS_number_of_detector_counts
    );
    for i in 0..10 {
        assert_eq!(s.binary_data_array_ptrs[0].data[i], (2 * i) as f64);
        assert_eq!(s.binary_data_array_ptrs[1].data[i], (3 * i) as f64);
    }
    assert_eq!(
        spectrum_list
            .spectrum(0, false)
            .unwrap()
            .binary_data_array_ptrs
            .len(),
        2
    );

    let spectrum = spectrum_list.spectrum(1, false).unwrap();
    assert_eq!(spectrum.identity.index, 1);
    assert_eq!(spectrum.identity.id, s1_id);

    assert_eq!(spectrum_list.data_processing_ptr().unwrap().id, "dp");
}

#[test]
fn msdata_test_chromatograms() {
    let mut cls = ChromatogramListSimple::default();
    for i in 0..3 {
        let pairs: Vec<_> = (0..10)
            .map(|j| TimeIntensityPair::new(j as f64, (10 * i + j) as f64))
            .collect();
        let mut c = Chromatogram::default();
        c.set_time_intensity_pairs(&pairs, UO_second, MS_number_of_detector_counts);
        cls.chromatograms.push(Arc::new(c));
    }
    cls.dp = Some(Arc::new(DataProcessing::new("dp")));
    let cl: &dyn ChromatogramList = &cls;
    assert_eq!(cl.size(), 3);
    for i in 0..3 {
        let mut result = Vec::new();
        cl.chromatogram(i, false)
            .unwrap()
            .get_time_intensity_pairs(&mut result)
            .unwrap();
        assert_eq!(result.len(), 10);
        for (j, p) in result.iter().enumerate() {
            assert_eq!(p.time, j as f64);
            assert_eq!(p.intensity, (10 * i + j) as f64);
        }
    }
    assert_eq!(cl.data_processing_ptr().unwrap().id, "dp");
}

#[test]
fn msdata_test_id_parsing() {
    let id = "hair=blue favorite=420 age=36.175 upsideDown=1";
    let parsed = id::parse(id).unwrap();
    assert_eq!(parsed.len(), 4);
    assert_eq!(id::value(id, "hair").unwrap(), "blue");
    assert_eq!(id::value_as::<i32>(id, "favorite").unwrap(), 420);
    assert!((id::value_as::<f64>(id, "age").unwrap() - 36.175).abs() < 1e-6);
    assert!(id::value_as::<bool>(id, "upsideDown").unwrap());
    assert_eq!(id::abbreviate(id, '.').unwrap(), "blue.420.36.175.1");
    assert_eq!(id::abbreviate(id, ',').unwrap(), "blue,420,36.175,1");

    let id = "controllerType=0 controllerNumber=1 scan=123";
    let to_scan = |f, id| id::translate_native_id_to_scan_number(f, id).unwrap();
    assert_eq!(to_scan(MS_Thermo_nativeID_format, id), "123");
    assert_eq!(to_scan(MS_no_nativeID_format, id), "");
    assert_eq!(to_scan(MS_scan_number_only_nativeID_format, id), "123");
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_Thermo_nativeID_format, "123"),
        id
    );
    assert_eq!(id::abbreviate(id, '.').unwrap(), "0.1.123");
    assert_eq!(id::abbreviate(id, ',').unwrap(), "0,1,123");
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_multiple_peak_list_nativeID_format, "123"),
        "index=123"
    );

    let id = "spectrum=123";
    assert_eq!(to_scan(MS_spectrum_identifier_nativeID_format, id), "123");
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_spectrum_identifier_nativeID_format, "123"),
        id
    );
    assert_eq!(to_scan(MS_Thermo_nativeID_format, id), "");

    let id = "scan=123";
    assert_eq!(to_scan(MS_scan_number_only_nativeID_format, id), "123");
    assert_eq!(to_scan(CVID_Unknown, id), "123");
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_scan_number_only_nativeID_format, "123"),
        id
    );
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_Bruker_Agilent_YEP_nativeID_format, "123"),
        id
    );
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_Bruker_BAF_nativeID_format, "123"),
        id
    );
    assert_eq!(to_scan(MS_Thermo_nativeID_format, id), "");
    assert_eq!(to_scan(MS_spectrum_identifier_nativeID_format, id), "");
    assert_eq!(to_scan(MS_multiple_peak_list_nativeID_format, id), "");
    assert_eq!(id::abbreviate(id, '.').unwrap(), "123");
    assert_eq!(id::abbreviate(id, ',').unwrap(), "123");

    let id = "sample=1 period=2 cycle=123 experiment=3";
    assert_eq!(to_scan(MS_WIFF_nativeID_format, id), "");
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_WIFF_nativeID_format, "123"),
        ""
    );
    assert_eq!(id::abbreviate(id, '.').unwrap(), "1.2.123.3");
    assert_eq!(id::abbreviate(id, ',').unwrap(), "1,2,123,3");

    // extra format mappings and error cases
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_Bruker_TSF_nativeID_format, "7"),
        "frame=7"
    );
    assert_eq!(
        id::translate_scan_number_to_native_id(MS_Agilent_MassHunter_nativeID_format, "7"),
        "scanId=7"
    );
    assert_eq!(to_scan(MS_Bruker_TSF_nativeID_format, "frame=7"), "7");
    assert_eq!(to_scan(CVID_Unknown, "index=4"), "4");
    assert!(id::parse("").is_err());
    assert!(id::parse("a=1  b=2").is_err());
    assert!(id::parse("novalue=").is_err());
    assert!(id::abbreviate("noequals", '.').is_err());
}

#[test]
fn msdata_test_all_data_processing() {
    let mut msd = MSData::new();
    let real_deal = Arc::new(DataProcessing::new("dp"));
    let poser = Arc::new(DataProcessing::new("dp"));
    msd.data_processing_ptrs.push(real_deal.clone());
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![],
        dp: Some(poser),
    }));
    let all = msd.all_data_processing_ptrs();
    assert_eq!(all.len(), 1);
    assert!(Arc::ptr_eq(&real_deal, &all[0]));
}

#[test]
fn default_native_id_format() {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    assert_eq!(
        id::get_default_native_id_format(&msd),
        MS_Bruker_Agilent_YEP_nativeID_format
    );
    msd.run.default_source_file_ptr = None;
    assert_eq!(
        id::get_default_native_id_format(&msd),
        MS_Bruker_Agilent_YEP_nativeID_format
    );
    let mut empty = MSData::new();
    assert_eq!(id::get_default_native_id_format(&empty), CVID_Unknown);
    empty.set_version("1.0.0");
    assert_eq!(
        id::get_default_native_id_format(&empty),
        MS_scan_number_only_nativeID_format
    );
}

// ===========================================================================
// ParamTypesTest.cpp
// ===========================================================================

fn write_cv_param(param: &CVParam) -> String {
    let info = cv_term_info(param.cvid);
    let mut s = format!(
        "<cvParam cvLabel=\"{}\" accession=\"{}\" name=\"{}\" value=\"{}\"",
        &info.id[..2],
        info.id,
        info.name,
        param.value
    );
    if param.units != CVID_Unknown {
        let u = cv_term_info(param.units);
        s.push_str(&format!(
            " unitAccession=\"{}\" unitName=\"{}\"",
            u.id, u.name
        ));
    }
    s.push_str("/>\n");
    s
}

#[test]
fn param_types_test() {
    let params = [
        CVParam::with_value(MS_lowest_observed_m_z, 420),
        CVParam::with_value(MS_highest_observed_m_z, 2000.012345),
        CVParam::with_value(MS_m_z, "goober"),
        CVParam::with_units(MS_scan_start_time, 5.890500, UO_minute),
        CVParam::with_units(MS_collision_energy, 35.00, UO_electronvolt),
        CVParam::with_value(MS_deisotoping, true),
        CVParam::with_value(MS_peak_picking, false),
    ];
    assert_eq!(params[0].value_as::<i32>().unwrap(), 420);
    assert_eq!(params[1].value_as::<f64>().unwrap(), 2000.012345);
    assert_eq!(params[2].value, "goober");
    assert_eq!(params[3].value_as::<f64>().unwrap(), 5.890500);
    assert_eq!(params[4].value_as::<f64>().unwrap(), 35.00);
    assert_eq!(params[0], CVParam::with_value(MS_lowest_observed_m_z, 420));
    assert_ne!(params[1], CVParam::with_value(MS_lowest_observed_m_z, 420));
    assert_eq!(CVParam::new(MS_m_z), MS_m_z);
    assert!(params[5].value_as::<bool>().unwrap());
    assert!(!params[6].value_as::<bool>().unwrap());
    // boost::lexical_cast<string>(double) keeps 17 significant digits
    assert_eq!(params[1].value, "2000.0123450000001");
    assert_eq!(params[3].value, "5.8905000000000003");

    let scan_time = CVParam::with_units(MS_scan_start_time, "5.890500", UO_minute);
    assert_eq!(
        write_cv_param(&scan_time),
        "<cvParam cvLabel=\"MS\" accession=\"MS:1000016\" name=\"scan start time\" value=\"5.890500\" unitAccession=\"UO:0000031\" unitName=\"minute\"/>\n"
    );
    assert!((scan_time.time_in_seconds().unwrap() - 5.8905 * 60.0).abs() < 1e-10);
    assert_eq!(
        write_cv_param(&CVParam::with_units(
            MS_collision_energy,
            "35.00",
            UO_electronvolt
        )),
        "<cvParam cvLabel=\"MS\" accession=\"MS:1000045\" name=\"collision energy\" value=\"35.00\" unitAccession=\"UO:0000266\" unitName=\"electronvolt\"/>\n"
    );
    assert_eq!(
        format!("{}", params[3]),
        "scan start time: 5.8905000000000003 minute(s)"
    );
}

#[test]
fn param_types_test_is() {
    let params = [
        CVParam::new(MS_plasma_desorption),
        CVParam::with_value(MS_lowest_observed_m_z, 420),
        CVParam::new(MS_collision_induced_dissociation),
    ];
    let it = params
        .iter()
        .find(|p| cv_param_is(MS_lowest_observed_m_z)(p))
        .unwrap();
    assert_eq!(it.value, "420");
}

#[test]
fn param_types_test_is_child_of() {
    let params = [
        CVParam::with_value(MS_lowest_observed_m_z, 420),
        CVParam::new(MS_plasma_desorption),
        CVParam::new(MS_collision_induced_dissociation),
        CVParam::new(UO_electronvolt),
        CVParam::with_value(MS_highest_observed_m_z, 2400.0),
    ];
    let diss = params
        .iter()
        .find(|p| cv_param_is_child_of(MS_dissociation_method)(p))
        .unwrap();
    let unit = params
        .iter()
        .find(|p| cv_param_is_child_of(UO_unit)(p))
        .unwrap();
    assert_eq!(diss.cvid, MS_plasma_desorption);
    assert_eq!(unit.cvid, UO_electronvolt);
}

#[test]
fn param_types_test_param_container() {
    let mut pc = ParamContainer::default();
    pc.cv_params.push(MS_reflectron_on.into());
    pc.cv_params.push(MS_MSn_spectrum.into());
    pc.cv_params.push(MS_reflectron_off.into());
    pc.cv_params
        .push(CVParam::with_value(MS_ionization_type, 420));
    pc.user_params
        .push(UserParam::new("name1", "1", "type1", UO_second));
    pc.user_params
        .push(UserParam::new("name2", "2", "type2", UO_minute));
    let mut g = ParamGroup::default();
    g.cv_params.push(CVParam::with_value(UO_dalton, 666));
    pc.param_group_ptrs.push(Arc::new(g));

    assert!(pc.has_cv_param(MS_reflectron_off));
    assert!(!pc.has_cv_param(MS_spectrum_type));
    assert!(pc.has_cv_param(UO_dalton));
    assert!(!pc.has_cv_param(UO_mass_unit));
    assert!(pc.has_cv_param_child(MS_spectrum_type));
    assert!(pc.has_cv_param_child(UO_mass_unit));

    assert_eq!(pc.cv_param(MS_selected_ion_m_z), CVID_Unknown);
    assert_eq!(pc.cv_param(MS_reflectron_off), MS_reflectron_off);
    assert_eq!(pc.cv_param(UO_mass_unit), CVID_Unknown);
    assert_eq!(pc.cv_param(UO_dalton).cvid, UO_dalton);
    assert_eq!(pc.cv_param_child(MS_spectrum_type), MS_MSn_spectrum);
    assert_eq!(pc.cv_param_child(UO_mass_unit).cvid, UO_dalton);

    assert_eq!(pc.cv_param(MS_selected_ion_m_z).value, "");
    assert_eq!(pc.cv_param(MS_ionization_type).value, "420");
    assert_eq!(pc.cv_param(UO_dalton).value, "666");

    assert!(pc.user_param("name").empty());
    let u = pc.user_param("name1");
    assert_eq!(u.name, "name1");
    assert_eq!(u.value_as::<i32>().unwrap(), 1);
    assert_eq!(u.type_, "type1");
    assert_eq!(u.units, UO_second);
    let u = pc.user_param("name2");
    assert_eq!(u.value_as::<f64>().unwrap(), 2.0);
    assert_eq!(u.type_, "type2");
    assert_eq!(u.units, UO_minute);
    assert_eq!(pc.user_param("goober").value_as::<i32>().unwrap(), 0);

    pc.set_value(MS_ms_level, 2);
    assert_eq!(pc.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    pc.set_value(MS_ms_level, 3);
    assert_eq!(pc.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 3);
    pc.set_value(MS_deisotoping, true);
    assert!(pc.cv_param(MS_deisotoping).value_as::<bool>().unwrap());
    pc.set_value(MS_deisotoping, false);
    assert!(!pc.cv_param(MS_deisotoping).value_as::<bool>().unwrap());

    assert!(!pc.cv_param_value_or_default(MS_deisotoping, true).unwrap());
    assert!(
        !pc.cv_param_value_or_default(MS_peak_picking, false)
            .unwrap()
    );
    assert_eq!(pc.cv_param_value_or_default(MS_ms_level, 0i32).unwrap(), 3);

    pc.set_value(MS_electric_field_strength, 123.4);
    assert_eq!(
        pc.cv_param_child_value_or_default(MS_ion_optics_attribute, 0.0f64)
            .unwrap(),
        123.4
    );
    assert_eq!(
        pc.cv_param_child_value_or_default(MS_precursor_activation_attribute, 0i32)
            .unwrap(),
        0
    );

    pc.set_cv(MS_CID);
    pc.set_cv(MS_ETD);
    // pwiz mutates the group through its shared pointer; here through the container's copy
    Arc::make_mut(&mut pc.param_group_ptrs[0]).set_cv(MS_PQD);
    let dissociation_methods = pc.cv_param_children(MS_dissociation_method);
    assert_eq!(dissociation_methods.len(), 3);
    assert_eq!(dissociation_methods[0], MS_CID);
    assert_eq!(dissociation_methods[1], MS_ETD);
    assert_eq!(dissociation_methods[2], MS_PQD);
}

#[test]
fn param_container_equality_is_pwiz_diff() {
    let mut a = ParamContainer::default();
    a.set_value(MS_ms_level, 2);
    a.set(MS_scan_start_time, 1.0000001, UO_second);
    let mut b = ParamContainer::default();
    b.set(MS_scan_start_time, 1.0000002, UO_second);
    b.set_value(MS_ms_level, "2");
    assert_eq!(a, b); // order-insensitive, 1e-6 precision
    b.set_value(MS_ms_level, 3);
    assert_ne!(a, b);
}

#[test]
fn set_uses_pwiz_to_string() {
    let mut pc = ParamContainer::default();
    pc.set(MS_scan_start_time, 5.890500, UO_minute);
    assert_eq!(pc.cv_param(MS_scan_start_time).value, "5.8905");
    pc.set_value(MS_total_ion_current, 1.66755e+007);
    assert_eq!(pc.cv_param(MS_total_ion_current).value, "1.66755e07");
    pc.set(MS_collision_energy, 35.00, UO_electronvolt);
    assert_eq!(pc.cv_param(MS_collision_energy).value, "35.0");
    pc.set_value(MS_base_peak_intensity, 120053);
    assert_eq!(pc.cv_param(MS_base_peak_intensity).value, "120053");
    let p = CVParam::with_value(MS_m_z, "1.5e3");
    assert_eq!(p.value_fixed_notation().unwrap(), "1500.0");
}

// ===========================================================================
// ReferencesTest.cpp
// ===========================================================================

#[test]
fn references_param_container() {
    let mut pc = ParamContainer::default();
    pc.param_group_ptrs.push(pg("pg1"));
    pc.param_group_ptrs.push(pg("pg2"));
    let mut msd = MSData::new();
    let mut g2 = ParamGroup::new("pg2");
    g2.cv_params.push(MS_reflectron_on.into());
    let mut g1 = ParamGroup::new("pg1");
    g1.cv_params.push(MS_reflectron_off.into());
    msd.param_group_ptrs.push(Arc::new(g2));
    msd.param_group_ptrs.push(Arc::new(g1));
    assert!(pc.param_group_ptrs[0].cv_params.is_empty());
    pc.resolve_with_msdata(&msd).unwrap();
    assert_eq!(
        pc.param_group_ptrs[0].cv_params,
        vec![CVParam::new(MS_reflectron_off)]
    );
    assert_eq!(
        pc.param_group_ptrs[1].cv_params,
        vec![CVParam::new(MS_reflectron_on)]
    );
}

#[test]
fn references_file_description() {
    let mut fd = FileDescription::default();
    fd.file_content.param_group_ptrs.push(pg("pg1"));
    for id in ["pg2", "pg3"] {
        let mut sf = SourceFile::default();
        sf.param_group_ptrs.push(pg(id));
        fd.source_file_ptrs.push(Arc::new(sf));
    }
    for id in ["pg4", "pg5"] {
        let mut c = Contact::default();
        c.param_group_ptrs.push(pg(id));
        fd.contacts.push(c);
    }
    let mut msd = MSData::new();
    for i in (1..=5).rev() {
        msd.param_group_ptrs
            .push(pg_with_user(&format!("pg{i}"), &format!("user{i}")));
    }
    fd.resolve_with_msdata(&msd).unwrap();
    assert_eq!(
        fd.file_content.param_group_ptrs[0].user_params[0].name,
        "user1"
    );
    assert_eq!(
        fd.source_file_ptrs[0].param_group_ptrs[0].user_params[0].name,
        "user2"
    );
    assert_eq!(
        fd.source_file_ptrs[1].param_group_ptrs[0].user_params[0].name,
        "user3"
    );
    assert_eq!(
        fd.contacts[0].param_group_ptrs[0].user_params[0].name,
        "user4"
    );
    assert_eq!(
        fd.contacts[1].param_group_ptrs[0].user_params[0].name,
        "user5"
    );
}

#[test]
fn references_component_list() {
    let mut cl = ComponentList::default();
    cl.push(Component::new(ComponentType::Source, 1));
    cl.push(Component::new(ComponentType::Analyzer, 2));
    cl.push(Component::new(ComponentType::Detector, 3));
    cl.source_mut(0).unwrap().param_group_ptrs.push(pg("pg"));
    cl.analyzer_mut(0).unwrap().param_group_ptrs.push(pg("pg"));
    cl.detector_mut(0).unwrap().param_group_ptrs.push(pg("pg"));
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    cl.resolve_with_msdata(&msd).unwrap();
    assert!(
        !cl.source(0).unwrap().param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !cl.analyzer(0).unwrap().param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !cl.detector(0).unwrap().param_group_ptrs[0]
            .user_params
            .is_empty()
    );
}

#[test]
fn references_instrument_configuration() {
    let mut ic = InstrumentConfiguration::default();
    ic.param_group_ptrs.push(pg("pg"));
    ic.component_list
        .push(Component::new(ComponentType::Source, 1));
    ic.component_list
        .source_mut(0)
        .unwrap()
        .param_group_ptrs
        .push(pg("pg"));
    ic.software_ptr = Some(Arc::new(Software::new("msdata")));
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    msd.software_ptrs.push(Arc::new(Software::new("booger")));
    let mut sw = Software::new("msdata");
    sw.version = "4.20".into();
    msd.software_ptrs.push(Arc::new(sw));
    assert!(ic.software_ptr.as_ref().unwrap().version.is_empty());
    ic.resolve_with_msdata(&msd).unwrap();
    assert!(!ic.param_group_ptrs[0].user_params.is_empty());
    assert!(
        !ic.component_list.source(0).unwrap().param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert_eq!(ic.software_ptr.as_ref().unwrap().version, "4.20");
}

#[test]
fn references_data_processing() {
    let mut dp = DataProcessing::default();
    let mut pm = ProcessingMethod::default();
    pm.param_group_ptrs.push(pg("pg"));
    pm.software_ptr = Some(Arc::new(Software::new("msdata")));
    dp.processing_methods.push(pm);
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    msd.software_ptrs.push(Arc::new(Software::new("booger")));
    let mut sw = Software::new("msdata");
    sw.version = "4.20".into();
    msd.software_ptrs.push(Arc::new(sw));
    dp.resolve_with_msdata(&msd).unwrap();
    let pm = dp.processing_methods.last().unwrap();
    assert!(!pm.param_group_ptrs[0].user_params.is_empty());
    assert_eq!(pm.software_ptr.as_ref().unwrap().version, "4.20");
}

#[test]
fn references_scan_settings() {
    let mut ss = ScanSettings::default();
    let mut t = Target::default();
    t.param_group_ptrs.push(pg("pg"));
    ss.targets.push(t);
    ss.source_file_ptrs
        .push(Arc::new(SourceFile::new("sf2", "", "")));
    ss.source_file_ptrs
        .push(Arc::new(SourceFile::new("sf1", "", "")));
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new("sf1", "goo1.raw", "")));
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new("sf2", "goo2.raw", "")));
    ss.resolve_with_msdata(&msd).unwrap();
    assert!(!ss.targets[0].param_group_ptrs[0].user_params.is_empty());
    assert_eq!(ss.source_file_ptrs[0].name, "goo2.raw");
    assert_eq!(ss.source_file_ptrs[1].name, "goo1.raw");
}

#[test]
fn references_precursor_product_scan() {
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    let mut ic = InstrumentConfiguration::new("instrumentConfiguration");
    ic.user_params.push(UserParam::named("user"));
    msd.instrument_configuration_ptrs.push(Arc::new(ic));

    let mut precursor = Precursor::default();
    precursor.param_group_ptrs.push(pg("pg"));
    precursor.selected_ions.push(SelectedIon::default());
    precursor.selected_ions[0].param_group_ptrs.push(pg("pg"));
    precursor.activation.param_group_ptrs.push(pg("pg"));
    precursor.isolation_window.param_group_ptrs.push(pg("pg"));
    precursor.resolve_with_msdata(&msd).unwrap();
    assert!(!precursor.param_group_ptrs[0].user_params.is_empty());
    assert!(
        !precursor.selected_ions[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !precursor.activation.param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !precursor.isolation_window.param_group_ptrs[0]
            .user_params
            .is_empty()
    );

    let mut product = Product::default();
    product.isolation_window.param_group_ptrs.push(pg("pg"));
    product.resolve_with_msdata(&msd).unwrap();
    assert!(
        !product.isolation_window.param_group_ptrs[0]
            .user_params
            .is_empty()
    );

    let mut scan = Scan::default();
    scan.param_group_ptrs.push(pg("pg"));
    scan.instrument_configuration_ptr = Some(Arc::new(InstrumentConfiguration::new(
        "instrumentConfiguration",
    )));
    let mut w = ScanWindow::default();
    w.param_group_ptrs.push(pg("pg"));
    scan.scan_windows.push(w);
    assert!(
        scan.instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .user_params
            .is_empty()
    );
    scan.resolve_with_msdata(&msd).unwrap();
    assert!(!scan.param_group_ptrs[0].user_params.is_empty());
    assert!(
        !scan
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .user_params
            .is_empty()
    );
    assert!(
        !scan.scan_windows[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );

    let mut scan_list = ScanList::default();
    scan_list.param_group_ptrs.push(pg("pg"));
    let mut s = Scan::default();
    s.param_group_ptrs.push(pg("pg"));
    scan_list.scans.push(s);
    scan_list.resolve_with_msdata(&msd).unwrap();
    assert!(!scan_list.param_group_ptrs[0].user_params.is_empty());
    assert!(
        !scan_list.scans[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
}

fn msd_with_dp_and_sf() -> MSData {
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    let mut dp = DataProcessing::new("dp");
    dp.processing_methods.push(ProcessingMethod {
        software_ptr: Some(Arc::new(Software::new("software"))),
        ..Default::default()
    });
    msd.data_processing_ptrs.push(Arc::new(dp));
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new("sf", "goo.raw", "")));
    msd
}

#[test]
fn references_binary_data_array_spectrum_chromatogram() {
    let mut msd = msd_with_dp_and_sf();
    let mut msdata_dp = DataProcessing::new("msdata");
    msdata_dp.processing_methods.push(ProcessingMethod {
        software_ptr: Some(Arc::new(Software::new("software"))),
        ..Default::default()
    });
    msd.data_processing_ptrs.push(Arc::new(msdata_dp));

    let mut bda = BinaryDataArray::default();
    bda.param_group_ptrs.push(pg("pg"));
    bda.data_processing_ptr = Some(Arc::new(DataProcessing::new("msdata")));
    bda.resolve_with_msdata(&msd).unwrap();
    assert!(!bda.param_group_ptrs[0].user_params.is_empty());
    assert_eq!(
        bda.data_processing_ptr
            .as_ref()
            .unwrap()
            .processing_methods
            .len(),
        1
    );

    let mut spectrum = Spectrum::default();
    spectrum.param_group_ptrs.push(pg("pg"));
    spectrum.data_processing_ptr = Some(Arc::new(DataProcessing::new("dp")));
    spectrum.source_file_ptr = Some(Arc::new(SourceFile::new("sf", "", "")));
    spectrum.scan_list.param_group_ptrs.push(pg("pg"));
    let mut p = Precursor::default();
    p.param_group_ptrs.push(pg("pg"));
    spectrum.precursors.push(p);
    let mut prod = Product::default();
    prod.isolation_window.param_group_ptrs.push(pg("pg"));
    spectrum.products.push(prod);
    let mut a = BinaryDataArray::default();
    a.param_group_ptrs.push(pg("pg"));
    spectrum.binary_data_array_ptrs.push(Arc::new(a));
    spectrum.resolve_with_msdata(&msd).unwrap();
    assert!(!spectrum.param_group_ptrs[0].user_params.is_empty());
    assert_eq!(
        spectrum
            .data_processing_ptr
            .as_ref()
            .unwrap()
            .processing_methods
            .len(),
        1
    );
    assert_eq!(spectrum.source_file_ptr.as_ref().unwrap().name, "goo.raw");
    assert!(
        !spectrum.scan_list.param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !spectrum.precursors[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !spectrum.products[0].isolation_window.param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !spectrum.binary_data_array_ptrs[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );

    let mut chromatogram = Chromatogram::default();
    chromatogram.param_group_ptrs.push(pg("pg"));
    chromatogram.data_processing_ptr = Some(Arc::new(DataProcessing::new("dp")));
    let mut a = BinaryDataArray::default();
    a.param_group_ptrs.push(pg("pg"));
    chromatogram.binary_data_array_ptrs.push(Arc::new(a));
    chromatogram.resolve_with_msdata(&msd).unwrap();
    assert!(!chromatogram.param_group_ptrs[0].user_params.is_empty());
    assert!(
        chromatogram
            .data_processing_ptr
            .as_ref()
            .unwrap()
            .processing_methods[0]
            .software_ptr
            .is_some()
    );
    assert!(
        !chromatogram.binary_data_array_ptrs[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
}

#[test]
fn references_run() {
    let mut run = Run::default();
    run.param_group_ptrs.push(pg("pg"));
    run.default_instrument_configuration_ptr = Some(Arc::new(InstrumentConfiguration::new(
        "instrumentConfiguration",
    )));
    run.sample_ptr = Some(Arc::new(Sample::new("sample", "")));
    run.default_source_file_ptr = Some(Arc::new(SourceFile::new("sf2", "", "")));
    let mut msd = MSData::new();
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    let mut ic = InstrumentConfiguration::new("instrumentConfiguration");
    ic.user_params.push(UserParam::named("user"));
    msd.instrument_configuration_ptrs.push(Arc::new(ic));
    msd.sample_ptrs
        .push(Arc::new(Sample::new("sample", "sample name")));
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new("sf1", "goo1.raw", "")));
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new("sf2", "goo2.raw", "")));
    run.resolve_with_msdata(&msd).unwrap();
    assert!(!run.param_group_ptrs[0].user_params.is_empty());
    assert!(
        !run.default_instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .user_params
            .is_empty()
    );
    assert_eq!(run.sample_ptr.as_ref().unwrap().name, "sample name");
    assert_eq!(
        run.default_source_file_ptr.as_ref().unwrap().name,
        "goo2.raw"
    );
}

#[test]
fn references_msdata() {
    let mut msd = MSData::new();
    msd.file_description
        .file_content
        .param_group_ptrs
        .push(pg("pg"));
    msd.param_group_ptrs.push(pg_with_user("pg", "user"));
    let mut g1 = ParamGroup::new("pg1");
    g1.param_group_ptrs.push(pg("pg"));
    msd.param_group_ptrs.push(Arc::new(g1));
    let mut g2 = ParamGroup::new("pg2");
    g2.param_group_ptrs.push(pg("pg"));
    msd.param_group_ptrs.push(Arc::new(g2));
    let mut sample = Sample::new("sample", "");
    sample.param_group_ptrs.push(pg("pg"));
    msd.sample_ptrs.push(Arc::new(sample));
    let mut ic = InstrumentConfiguration::new("instrumentConfiguration");
    ic.param_group_ptrs.push(pg("pg"));
    msd.instrument_configuration_ptrs.push(Arc::new(ic));
    let mut dp = DataProcessing::new("dp");
    let mut pm = ProcessingMethod::default();
    pm.param_group_ptrs.push(pg("pg"));
    dp.processing_methods.push(pm);
    msd.data_processing_ptrs.push(Arc::new(dp));
    msd.run.param_group_ptrs.push(pg("pg"));

    // spectra in a SpectrumListSimple are resolved too
    let mut s = Spectrum::default();
    s.scan_list.scans.push(Scan::default());
    msd.run.default_instrument_configuration_ptr = Some(Arc::new(InstrumentConfiguration::new(
        "instrumentConfiguration",
    )));
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s)],
        dp: None,
    }));

    resolve_msdata(&mut msd).unwrap();
    assert!(
        !msd.param_group_ptrs[1].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !msd.param_group_ptrs[2].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !msd.sample_ptrs[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !msd.instrument_configuration_ptrs[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(
        !msd.data_processing_ptrs[0].processing_methods[0].param_group_ptrs[0]
            .user_params
            .is_empty()
    );
    assert!(!msd.run.param_group_ptrs[0].user_params.is_empty());
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let s0 = sl.spectrum(0, false).unwrap();
    // scan without an instrument configuration gets the run default, resolved
    let ic = s0.scan_list.scans[0]
        .instrument_configuration_ptr
        .as_ref()
        .unwrap();
    assert!(!ic.param_group_ptrs.is_empty());
    assert!(!ic.param_group_ptrs[0].user_params.is_empty());
    // pwiz does not resolve fileDescription in resolve(MSData)
    assert!(
        msd.file_description.file_content.param_group_ptrs[0]
            .user_params
            .is_empty()
    );
}

#[test]
fn references_unresolvable_is_error() {
    let msd = MSData::new();
    let mut ic = InstrumentConfiguration {
        software_ptr: Some(Arc::new(Software::new("nope"))),
        ..Default::default()
    };
    let err = ic.resolve_with_msdata(&msd).unwrap_err();
    assert!(
        err.what()
            .starts_with("[References::resolve()] Failed to resolve reference.")
    );
    assert!(err.what().contains("reference id: nope"));
}

// ===========================================================================
// SpectrumListBaseTest.cpp / ChromatogramListBaseTest.cpp
// ===========================================================================

struct MyBase {
    base: SpectrumListBase,
}

impl SpectrumList for MyBase {
    fn size(&self) -> usize {
        0
    }
    fn spectrum_identity(&self, _index: usize) -> Result<&SpectrumIdentity> {
        Err(Error::runtime("heh"))
    }
    fn spectrum(&self, _index: usize, _get_binary_data: bool) -> Result<SpectrumPtr> {
        Ok(Arc::new(Spectrum::default()))
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}

#[test]
fn spectrum_list_base_test() {
    let mut b = MyBase {
        base: SpectrumListBase::default(),
    };
    let dp = Arc::new(DataProcessing::new("dp"));
    b.base.set_data_processing_ptr(Some(dp.clone()));
    assert!(Arc::ptr_eq(&b.data_processing_ptr().unwrap(), &dp));
}

struct MyChromBase {
    base: ChromatogramListBase,
}

impl ChromatogramList for MyChromBase {
    fn size(&self) -> usize {
        0
    }
    fn chromatogram_identity(&self, _index: usize) -> Result<&ChromatogramIdentity> {
        Err(Error::runtime("heh"))
    }
    fn chromatogram(&self, _index: usize, _get_binary_data: bool) -> Result<ChromatogramPtr> {
        Ok(Arc::new(Chromatogram::default()))
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}

#[test]
fn chromatogram_list_base_test() {
    let mut b = MyChromBase {
        base: ChromatogramListBase::default(),
    };
    let dp = Arc::new(DataProcessing::new("dp"));
    b.base.set_data_processing_ptr(Some(dp.clone()));
    assert!(Arc::ptr_eq(&b.data_processing_ptr().unwrap(), &dp));
    assert_eq!(
        ChromatogramListBase::polarity_string_for_filter(MS_negative_scan),
        "- "
    );
    assert_eq!(
        ChromatogramListBase::polarity_string_for_filter(MS_positive_scan),
        ""
    );
}

// ===========================================================================
// SpectrumListWrapperTest.cpp
// ===========================================================================

struct MyWrapper {
    base: SpectrumListWrapper,
}

impl SpectrumList for MyWrapper {
    fn size(&self) -> usize {
        self.base.inner.size()
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.base.inner.spectrum(index, get_binary_data)
    }
    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

struct FilterWrapper {
    base: SpectrumListWrapper,
}

impl SpectrumList for FilterWrapper {
    fn size(&self) -> usize {
        self.base.inner.size() / 2
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index * 2)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.base.inner.spectrum(index * 2, get_binary_data)
    }
    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn simple_scans(n: usize) -> SpectrumListPtr {
    let mut simple = SpectrumListSimple::default();
    for i in 0..n {
        let mut s = Spectrum::default();
        s.identity.index = i;
        s.identity.id = format!("scan={i}");
        simple.spectra.push(Arc::new(s));
    }
    Arc::new(simple)
}

#[test]
fn spectrum_list_wrapper_test() {
    let simple = simple_scans(10);
    let wrapper = MyWrapper {
        base: SpectrumListWrapper::new(simple.clone()),
    };
    assert_eq!(wrapper.base.inner.size(), 10);
    assert_eq!(wrapper.size(), 10);
    for i in 0..10 {
        let id = format!("scan={i}");
        assert_eq!(wrapper.find(&id), i);
        assert_eq!(
            wrapper.find_name_value("scan", &i.to_string()).unwrap(),
            vec![i]
        );
        assert_eq!(wrapper.spectrum_identity(i).unwrap().id, id);
        assert_eq!(wrapper.spectrum(i, false).unwrap().identity.id, id);
    }

    let filter = FilterWrapper {
        base: SpectrumListWrapper::new(simple),
    };
    assert_eq!(filter.size(), 5);
    for i in 0..filter.size() {
        let id = format!("scan={}", i * 2);
        assert_eq!(filter.find(&id), i);
        assert_eq!(
            filter
                .find_name_value("scan", &(i * 2).to_string())
                .unwrap(),
            vec![i]
        );
        assert_eq!(filter.spectrum_identity(i).unwrap().id, id);
        assert_eq!(filter.spectrum(i, false).unwrap().identity.id, id);
    }
}

/// pwiz ChromatogramListWrapperTest.cpp `MyWrapper`.
struct MyChromatogramWrapper {
    base: ChromatogramListWrapper,
}

impl ChromatogramList for MyChromatogramWrapper {
    fn size(&self) -> usize {
        self.base.inner.size()
    }
    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.base.inner.chromatogram_identity(index)
    }
    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.base.inner.chromatogram(index, get_binary_data)
    }
    fn wrapper(&self) -> Option<&ChromatogramListWrapper> {
        Some(&self.base)
    }
}

#[test]
fn chromatogram_list_wrapper_test() {
    let mut simple = ChromatogramListSimple::default();
    for i in 0..10 {
        let mut c = Chromatogram::default();
        c.identity.index = i;
        c.identity.id = format!("S{i}");
        simple.chromatograms.push(Arc::new(c));
    }
    let wrapper = MyChromatogramWrapper {
        base: ChromatogramListWrapper::new(Arc::new(simple)),
    };
    // pwiz verifySize: the wrapper sees the inner list
    assert_eq!(wrapper.base.inner.size(), 10);
    assert_eq!(wrapper.size(), 10);
    for i in 0..10 {
        let id = format!("S{i}");
        assert_eq!(wrapper.find(&id), i);
        assert_eq!(wrapper.chromatogram_identity(i).unwrap().id, id);
        assert_eq!(wrapper.chromatogram(i, false).unwrap().identity.id, id);
    }
}

#[test]
fn wrapper_semantics() {
    let mut simple = SpectrumListSimple::default();
    simple.spectra.push(Arc::new(Spectrum::default()));
    let inner: SpectrumListPtr = Arc::new(simple);
    // no inner dp: wrapper creates pwiz_Spectrum_Processing
    let w1: SpectrumListPtr = Arc::new(MyWrapper {
        base: SpectrumListWrapper::new(inner.clone()),
    });
    assert_eq!(
        w1.data_processing_ptr().unwrap().id,
        "pwiz_Spectrum_Processing"
    );
    // nested: innermost finds the simple list; downcast works through dyn
    let mut base2 = SpectrumListWrapper::new(w1.clone());
    base2.dp_mut().processing_methods.push(ProcessingMethod {
        order: 1,
        ..Default::default()
    });
    let w2 = MyWrapper { base: base2 };
    assert!(Arc::ptr_eq(&w2.base.innermost(), &inner));
    assert!(
        w2.base
            .innermost()
            .downcast_ref::<SpectrumListSimple>()
            .is_some()
    );
    assert_eq!(
        w2.data_processing_ptr().unwrap().processing_methods.len(),
        1
    );
    assert!(
        w1.data_processing_ptr()
            .unwrap()
            .processing_methods
            .is_empty()
    );
    // wrappers return full metadata even for InstantMetadata
    let s = w2
        .spectrum_with_detail(0, DetailLevel::InstantMetadata)
        .unwrap();
    assert!(Arc::ptr_eq(&s, &inner.spectrum(0, false).unwrap()));
    // base lists return an empty spectrum for InstantMetadata
    assert!(
        inner
            .spectrum_with_detail(0, DetailLevel::FastMetadata)
            .unwrap()
            .empty()
    );
}

#[test]
fn min_level_accepted() {
    let mut simple = SpectrumListSimple::default();
    let mut s = Spectrum::default();
    s.set_value(MS_ms_level, 1);
    simple.spectra.push(Arc::new(s));
    let level = simple
        .min_level_accepted(&|s: &Spectrum| Some(s.has_cv_param(MS_ms_level)))
        .unwrap();
    assert_eq!(level, DetailLevel::FullMetadata);
    assert!(simple.min_level_accepted(&|_| Some(false)).is_err());
    assert!(simple.min_level_accepted(&|_| None).is_err());
}

#[test]
fn check_native_id_find_result() {
    let list = simple_scans(5);
    let base = SpectrumListBase::default();
    // scan= ids looked up as index=: index=2 -> scan=3
    assert_eq!(base.check_native_id_find_result(&*list, 5, "index=2"), 3);
    assert_eq!(base.check_native_id_find_result(&*list, 1, "whatever"), 1);
    assert_eq!(base.check_native_id_find_result(&*list, 5, ""), 5);
    assert_eq!(
        base.check_native_id_find_result(&*list, 5, "controllerType=0 scan=1"),
        5
    );
}

// ===========================================================================
// SpectrumInfoTest.cpp
// ===========================================================================

#[test]
fn spectrum_info_test() {
    let mut tiny = MSData::new();
    examples::initialize_tiny(&mut tiny);
    let sl = tiny.run.spectrum_list_ptr.clone().unwrap();
    let eps = 1e-6;

    let mut info = SpectrumInfo::default();
    info.update(&sl.spectrum(0, false).unwrap(), false).unwrap();
    assert_eq!(info.index, 0);
    assert_eq!(info.id, "scan=19");
    assert_eq!(info.scan_number, 19);
    assert_eq!(info.mass_analyzer_type, MS_QIT);
    assert_eq!(info.ms_level, 1);
    assert!((info.retention_time - 353.43).abs() < eps);
    assert!((info.mz_low - 400.39).abs() < eps);
    assert!((info.mz_high - 1795.56).abs() < eps);
    assert!(info.precursors.is_empty());

    info.update(&sl.spectrum(0, false).unwrap(), true).unwrap();
    assert_eq!(info.data.len(), 15);
    info.update(&sl.spectrum(0, false).unwrap(), false).unwrap();
    assert_eq!(info.data.len(), 0);
    assert_eq!(info.data.capacity(), 0);

    info.update(&sl.spectrum(1, false).unwrap(), true).unwrap();
    assert_eq!(info.index, 1);
    assert_eq!(info.id, "scan=20");
    assert_eq!(info.scan_number, 20);
    assert_eq!(info.mass_analyzer_type, MS_QIT);
    assert_eq!(info.ms_level, 2);
    assert!((info.retention_time - 359.43).abs() < eps);
    assert!((info.mz_low - 320.39).abs() < eps);
    assert!((info.mz_high - 1003.56).abs() < eps);
    assert_eq!(info.precursors.len(), 1);
    assert_eq!(info.precursors[0].index, 0);
    assert!((info.precursors[0].mz - 445.34).abs() < eps);
    assert!((info.precursors[0].intensity - 120053.0).abs() < eps);
    assert_eq!(info.precursors[0].charge, 2.0);
    assert_eq!(info.data.len(), 10);
    assert_eq!(info.mass_analyzer_type_abbreviation(), "IonTrap");
    assert!((info.mz_from_filter_string().unwrap() - 445.35).abs() < eps);
    info.clear_binary_data();
    assert_eq!(info.data.len(), 0);
    assert_eq!(info.data.capacity(), 0);
}

// ===========================================================================
// Model behaviour beyond the pwiz unit tests
// ===========================================================================

#[test]
fn tiny_example_values() {
    let mut tiny = MSData::new();
    examples::initialize_tiny(&mut tiny);
    assert_eq!(tiny.version(), "1.1.0");
    assert_eq!(tiny.cvs.len(), 2);
    assert_eq!(tiny.cvs[0].version, "4.1.232");
    let sl = tiny.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(sl.size(), 5);
    let s19 = sl.spectrum(0, true).unwrap();
    assert_eq!(s19.cv_param(MS_total_ion_current).value, "1.66755e07");
    assert_eq!(s19.cv_param(MS_base_peak_intensity).value, "120053");
    assert_eq!(
        s19.scan_list.scans[0].cv_param(MS_scan_start_time).value,
        "5.8905"
    );
    assert!(s19.has_cv_param(MS_MS1_spectrum)); // through the param group
    assert_eq!(s19.cv_param_child(MS_scan_polarity).cvid, MS_positive_scan);
    let s22 = sl.spectrum(3, true).unwrap();
    assert!(s22.scan_list.scans[0].scan_windows[0].empty());
    assert_eq!(sl.find_abbreviated("1.1.23.1", '.'), 4);
    assert_eq!(sl.find_spot_id("A1,42x42,4242x4242"), vec![4]);
    let s21 = sl.spectrum(2, true).unwrap();
    assert_eq!(s21.binary_data_array_ptrs.len(), 2);
    assert!(!s21.has_binary_data());
    let cl = tiny.run.chromatogram_list_ptr.as_ref().unwrap();
    assert_eq!(cl.find("sic"), 1);
    assert_eq!(cl.find("nope"), 2);
    assert_eq!(tiny.all_data_processing_ptrs().len(), 2);
    assert!(!tiny.empty());
    assert!(MSData::new().empty());
    // as in pwiz, resolving tiny fails: its chromatogram arrays reference
    // pwiz_processing, which is only reachable through allDataProcessingPtrs()
    assert!(resolve_msdata(&mut tiny).is_err());
    tiny.data_processing_ptrs = tiny.all_data_processing_ptrs();
    resolve_msdata(&mut tiny).unwrap();
    assert_eq!(tiny.run.spectrum_list_ptr.as_ref().unwrap().size(), 5);
}

#[test]
fn component_define_and_lookup() {
    let c = Component::from_cvid(MS_orbitrap, 2).unwrap();
    assert_eq!(c.type_, ComponentType::Analyzer);
    assert_eq!(c.cv_params, vec![CVParam::new(MS_orbitrap)]);
    assert!(Component::from_cvid(MS_ms_level, 1).is_err());
    let mut cl = ComponentList::default();
    cl.push(Component::from_cvid(MS_electrospray_ionization, 1).unwrap());
    let err = cl.analyzer(0).unwrap_err();
    assert_eq!(
        err.what(),
        "[ComponentList::analyzer] Analyzer 0 is out of range; only found 0 analyzers"
    );
}

#[test]
fn swap_and_set_arrays() {
    let mut s = Spectrum::default();
    let mut mz = vec![1.0, 2.0];
    let mut inten = vec![3.0, 4.0];
    s.swap_mz_intensity_arrays(
        &mut mz,
        &mut inten,
        MS_number_of_detector_counts,
        UO_nanometer,
    )
    .unwrap();
    assert!(mz.is_empty() && inten.is_empty());
    assert!(s.get_array_by_cvid(MS_wavelength_array, false).is_some());
    assert_eq!(s.get_mz_array().unwrap().data, vec![1.0, 2.0]);
    assert_eq!(s.default_array_length, 2);
    assert!(
        s.set_mz_intensity_arrays(&[1.0], &[], MS_number_of_detector_counts)
            .is_err()
    );
    assert!(s.get_array_by_cvid(MS_binary_data_array, true).is_some());

    let mut c = Chromatogram::default();
    c.set_time_intensity_arrays(
        &[1.0, 2.0],
        &[5.0, 6.0],
        UO_minute,
        MS_number_of_detector_counts,
    )
    .unwrap();
    assert_eq!(
        c.get_time_array().unwrap().cv_param(MS_time_array).units,
        UO_minute
    );
    c.set_time_intensity_pairs(&[], UO_second, MS_number_of_detector_counts); // pwiz: no-op for empty input
    assert_eq!(c.default_array_length, 2);
}

#[test]
fn lists_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    assert_send_sync::<dyn SpectrumList>();
    assert_send_sync::<dyn ChromatogramList>();
    assert_send_sync::<MSData>();
    assert_send_sync::<Spectrum>();
    let list = simple_scans(100);
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let l = list.clone();
            std::thread::spawn(move || {
                (0..100)
                    .filter(|i| i % 4 == t)
                    .all(|i| l.spectrum(i, true).unwrap().identity.index == i)
            })
        })
        .collect();
    assert!(handles.into_iter().all(|h| h.join().unwrap()));
}

#[test]
fn referents_and_mut_helpers() {
    let mut tiny = MSData::new();
    examples::initialize_tiny(&mut tiny);
    let r = tiny.referents();
    assert_eq!(r.instrument_configuration_ptrs.len(), 1);
    assert_eq!(r.default_source_file_ptr.as_ref().unwrap().id, "tiny1.yep");

    // a lazily parsed spectrum with placeholder references resolves against the snapshot
    let mut s = Spectrum::default();
    s.scan_list.scans.push(Scan::default());
    s.source_file_ptr = Some(Arc::new(SourceFile::new("tiny.wiff", "", "")));
    s.resolve(&r).unwrap();
    assert_eq!(
        s.scan_list.scans[0]
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .id,
        "LCQ Deca"
    );
    assert_eq!(s.source_file_ptr.as_ref().unwrap().name, "tiny.wiff");
    assert!(tiny.reference_inconsistencies(&s).is_empty());
    tiny.debug_assert_references_consistent(&s);

    // msconvert-style edit after the fact: the list changes, the held Arc does not
    tiny.instrument_configuration_mut("LCQ Deca")
        .unwrap()
        .set_value(MS_instrument_serial_number, "999");
    tiny.data_processing_mut("CompassXtract processing")
        .unwrap()
        .processing_methods
        .clear();
    tiny.software_mut("pwiz").unwrap().version = "3.0.26121".into();
    tiny.source_file_mut("tiny.wiff").unwrap().name = "renamed.wiff".into();
    assert!(tiny.software_mut("nope").is_none());
    let problems = tiny.reference_inconsistencies(&s);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert_eq!(
        tiny.instrument_configuration_ptrs[0]
            .cv_param(MS_instrument_serial_number)
            .value,
        "999"
    );
    assert_eq!(
        s.scan_list.scans[0]
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .cv_param(MS_instrument_serial_number)
            .value,
        "23433"
    );
}

#[test]
fn unknown_cvid_is_safe() {
    let p = CVParam::default();
    assert_eq!(p.name(), "CVID_Unknown");
    let mut pc = ParamContainer::default();
    pc.cv_params.push(CVParam::default());
    assert_eq!(pc.cv_param_child(MS_spectrum_type).cvid, CVID_Unknown);
    assert_eq!(CVID::from_raw(-5), None);
}
