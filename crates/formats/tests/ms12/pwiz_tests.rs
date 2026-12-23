// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MSn_Test.cpp, Serializer_MSn_Test.cpp
// and MSnReaderTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.
// The test* files in data/ are the test strings of SpectrumList_MSn_Test.cpp; the 10-spec.* files
// are pwiz's example_data/10-spec.* at ed8dc8a, unchanged.

use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_formats::ms12::{MSnType, SerializerMSn, SpectrumListMSn};
use rawbridge_msdata::io::NoProgress;
use rawbridge_msdata::model::*;
use std::io::Cursor;
use std::sync::Arc;

const TEST_MS1: &str = include_str!("data/testMS1.ms1");
const TEST_MS2: &str = include_str!("data/testMS2.ms2");
const TEST_MS2_V3: &str = include_str!("data/testMS2_v3.ms2");
const TEST_BMS1: &str = include_str!("data/testBMS1.b64");
const TEST_BMS2: &str = include_str!("data/testBMS2.b64");
const TEST_CMS1_V3: &str = include_str!("data/testCMS1_v3.b64");
const TEST_CMS2: &str = include_str!("data/testCMS2.b64");
const TEST_CMS2_V3: &str = include_str!("data/testCMS2_v3.b64");

/// The test's base64 decoding: `textToBinarySize(n) + 1` bytes, zero-padded.
fn binary(b64: &str) -> Vec<u8> {
    let mut v = rawbridge_msdata::numcodec::base64::decode(b64.as_bytes()).expect("base64");
    let size = b64.len() * 3 / 4 + 1;
    if v.len() < size {
        v.resize(size, 0);
    }
    v
}

fn list(bytes: Vec<u8>, t: MSnType) -> SpectrumListMSn {
    SpectrumListMSn::create(Box::new(Cursor::new(bytes)), t).expect("index")
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn values_of(si: &SelectedIon, cvid: CVID) -> Vec<String> {
    si.cv_params
        .iter()
        .filter(|p| p.cvid == cvid)
        .map(|p| p.value.clone())
        .collect()
}

/// `test(sl, msLevel)`
fn check(sl: &SpectrumListMSn, ms_level: i32) {
    assert_eq!(sl.size(), 2);
    assert_eq!(sl.find("scan=116"), 0);
    assert_eq!(sl.find("scan=118"), 1);

    assert_eq!(sl.spectrum_identity(0).unwrap().index, 0);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=116");
    assert_ne!(sl.spectrum_identity(0).unwrap().source_file_position, -1);

    let s = sl.spectrum(0, false).unwrap();
    assert_eq!(s.id(), "scan=116");
    assert_eq!(s.index(), 0);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), ms_level);
    assert!(close(
        s.cv_param(MS_total_ion_current).value_as::<f64>().unwrap(),
        385.4,
        5e-1
    ));
    assert!(close(
        s.cv_param(MS_base_peak_intensity)
            .value_as::<f64>()
            .unwrap(),
        65.0,
        5e-1
    ));

    if ms_level == 1 {
        assert!(s.precursors.is_empty());
    } else {
        assert_eq!(s.precursors.len(), 1);
        let p = &s.precursors[0];
        assert_eq!(p.selected_ions.len(), 1);
        let target: f64 = p
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()
            .unwrap();
        assert!(close(target, 536.39, 5e-2));
        assert!(
            p.selected_ions[0]
                .cv_param(MS_charge_state)
                .value
                .is_empty()
        );
        assert_eq!(
            values_of(&p.selected_ions[0], MS_possible_charge_state),
            ["2", "3"]
        );
    }

    assert_eq!(s.default_array_length, 106);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(s.binary_data_array_ptrs[0].has_cv_param(MS_m_z_array));
    assert!(s.binary_data_array_ptrs[1].has_cv_param(MS_intensity_array));
    assert!(
        s.binary_data_array_ptrs[0].data.is_empty() && s.binary_data_array_ptrs[1].data.is_empty()
    );

    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 106);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(
        !s.binary_data_array_ptrs[0].data.is_empty()
            && !s.binary_data_array_ptrs[1].data.is_empty()
    );
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 106);

    assert_eq!(sl.spectrum_identity(1).unwrap().index, 1);
    assert_eq!(sl.spectrum_identity(1).unwrap().id, "scan=118");
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.id(), "scan=118");
    assert_eq!(s.index(), 1);
    assert_ne!(s.identity.source_file_position, -1);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), ms_level);
    assert_eq!(s.scan_list.scans.len(), 1);
    let rt = s.scan_list.scans[0]
        .cv_param(MS_scan_start_time)
        .time_in_seconds()
        .unwrap();
    assert!(close(rt, 0.4573 * 60.0, 5e-4));

    if ms_level == 1 {
        assert!(s.precursors.is_empty());
    } else {
        assert_eq!(s.precursors.len(), 1);
        let p = &s.precursors[0];
        assert_eq!(p.selected_ions.len(), 1);
        let target: f64 = p
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()
            .unwrap();
        assert!(close(target, 464.98, 1e-5));
        assert!(
            p.selected_ions[0]
                .cv_param(MS_charge_state)
                .value
                .is_empty()
        );
        assert_eq!(
            values_of(&p.selected_ions[0], MS_possible_charge_state),
            ["2", "3"]
        );
    }
    assert_eq!(s.default_array_length, 85);
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), s.default_array_length);
}

/// `test_v3(sl, msLevel)`
fn check_v3(sl: &SpectrumListMSn, ms_level: i32) {
    assert_eq!(sl.size(), 2);
    assert_eq!(sl.find("scan=36"), 0);
    assert_eq!(sl.find("scan=508"), 1);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=36");
    assert_ne!(sl.spectrum_identity(0).unwrap().source_file_position, -1);

    let s = sl.spectrum(0, false).unwrap();
    assert_eq!(s.id(), "scan=36");
    assert_eq!(s.index(), 0);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), ms_level);
    assert!(close(
        s.cv_param(MS_total_ion_current).value_as::<f64>().unwrap(),
        296.2,
        5e-1
    ));
    assert!(close(
        s.cv_param(MS_base_peak_intensity)
            .value_as::<f64>()
            .unwrap(),
        109.3,
        5e-1
    ));

    if ms_level == 1 {
        assert!(s.precursors.is_empty());
    } else {
        assert_eq!(s.precursors.len(), 1);
        let p = &s.precursors[0];
        assert_eq!(p.selected_ions.len(), 1);
        let target: f64 = p
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()
            .unwrap();
        assert!(close(target, 612.19, 5e-2));
        let si = &p.selected_ions[0];
        let mz: f64 = si.cv_param(MS_selected_ion_m_z).value_as().unwrap();
        assert!(close(mz, 611.1855, 5e-2));
        assert!(si.cv_param(MS_possible_charge_state).value.is_empty());
        assert_eq!(values_of(si, MS_charge_state), ["1"]);
        let mass: f64 = si.user_param("accurate mass").value_as().unwrap();
        assert!(close(mass, 611.1855, 5e-4));
    }

    assert_eq!(s.default_array_length, 25);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(
        s.binary_data_array_ptrs[0].data.is_empty() && s.binary_data_array_ptrs[1].data.is_empty()
    );
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 25);
    assert!(
        !s.binary_data_array_ptrs[0].data.is_empty()
            && !s.binary_data_array_ptrs[1].data.is_empty()
    );

    assert_eq!(sl.spectrum_identity(1).unwrap().id, "scan=508");
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.id(), "scan=508");
    assert_eq!(s.index(), 1);
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), ms_level);
    assert_eq!(s.scan_list.scans.len(), 1);
    let rt = s.scan_list.scans[0]
        .cv_param(MS_scan_start_time)
        .time_in_seconds()
        .unwrap()
        / 60.0;
    assert!(close(rt, 6.2752, 5e-4));

    if ms_level == 1 {
        assert!(s.precursors.is_empty());
    } else {
        assert_eq!(s.precursors.len(), 1);
        let p = &s.precursors[0];
        assert_eq!(p.selected_ions.len(), 2);
        let target: f64 = p
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()
            .unwrap();
        assert!(close(target, 441.23, 5e-2));
        let mz: f64 = p.selected_ions[0]
            .cv_param(MS_selected_ion_m_z)
            .value_as()
            .unwrap();
        assert!(close(mz, 440.2471843, 1e-4));
        assert!(
            p.selected_ions[0]
                .cv_param(MS_possible_charge_state)
                .value
                .is_empty()
        );
        let charges: Vec<String> = p
            .selected_ions
            .iter()
            .flat_map(|si| values_of(si, MS_charge_state))
            .collect();
        assert_eq!(charges, ["3", "2"]);
        let masses: Vec<f64> = p
            .selected_ions
            .iter()
            .map(|si| si.user_param("accurate mass").value_as().unwrap())
            .collect();
        assert!(close(masses[0], 1318.7270, 5e-4));
        assert!(close(masses[1], 880.4527, 5e-4));
    }
    assert_eq!(s.default_array_length, 28);
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), s.default_array_length);
}

#[test]
fn spectrum_list_ms1_text() {
    check(&list(TEST_MS1.as_bytes().to_vec(), MSnType::Ms1), 1);
}

#[test]
fn spectrum_list_bms1() {
    let sl = list(binary(TEST_BMS1), MSnType::Bms1);
    assert_eq!(sl.version(), 3);
    check(&sl, 1);
}

#[test]
fn spectrum_list_cms1_v3() {
    check_v3(&list(binary(TEST_CMS1_V3), MSnType::Cms1), 1);
}

#[test]
fn spectrum_list_ms2_text() {
    check(&list(TEST_MS2.as_bytes().to_vec(), MSnType::Ms2), 2);
}

#[test]
fn spectrum_list_bms2() {
    check(&list(binary(TEST_BMS2), MSnType::Bms2), 2);
}

#[test]
fn spectrum_list_cms2_v2() {
    let sl = list(binary(TEST_CMS2), MSnType::Cms2);
    assert_eq!(sl.version(), 2);
    check(&sl, 2);
}

#[test]
fn spectrum_list_ms2_text_v3() {
    check_v3(&list(TEST_MS2_V3.as_bytes().to_vec(), MSnType::Ms2), 2);
}

#[test]
fn spectrum_list_cms2_v3() {
    check_v3(&list(binary(TEST_CMS2_V3), MSnType::Cms2), 2);
}

#[test]
fn text_with_crlf_reads_like_lf() {
    let crlf = TEST_MS2.replace('\n', "\r\n");
    check(&list(crlf.into_bytes(), MSnType::Ms2), 2);
}

#[test]
fn unknown_type_and_bad_version_fail() {
    let e =
        SpectrumListMSn::create(Box::new(Cursor::new(Vec::new())), MSnType::Unknown).unwrap_err();
    assert!(
        e.to_string()
            .contains("Cannot create index for unknown MSn file type")
    );
    let mut v4 = binary(TEST_CMS2_V3);
    v4[4] = 4;
    let e = SpectrumListMSn::create(Box::new(Cursor::new(v4)), MSnType::Cms2).unwrap_err();
    assert!(
        e.to_string()
            .contains("The version of this file is 4 but the latest version handled is 3")
    );
    let e = SpectrumListMSn::create(
        Box::new(Cursor::new(b"H\tx\nS\tfoo\n".to_vec())),
        MSnType::Ms2,
    )
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("Did not find scan number at offset 4: S\tfoo")
    );
}

// ---------------------------------------------------------------------------
// Serializer_MSn_Test.cpp
// ---------------------------------------------------------------------------

fn tiny(ms_level: i32) -> MSData {
    let mut msd = MSData::new();
    let fc = &mut msd.file_description.file_content.params;
    fc.set_cv(MS_MSn_spectrum);
    fc.set_cv(MS_centroid_spectrum);
    let mut sf = SourceFile::default();
    sf.set_cv(MS_scan_number_only_nativeID_format);
    sf.set_cv(MS_MS2_format);
    msd.file_description.source_file_ptrs.push(Arc::new(sf));

    let mut s = Spectrum::default();
    s.identity.id = "scan=1".into();
    s.identity.index = 0;
    s.set_cv(MS_MSn_spectrum);
    s.set_value(MS_ms_level, ms_level);
    s.set_cv(MS_centroid_spectrum);
    s.set_value(MS_lowest_observed_m_z, 0);
    s.set_value(MS_highest_observed_m_z, 18);
    s.set_value(MS_base_peak_m_z, 0);
    s.set_value(MS_base_peak_intensity, 20);
    s.set_value(MS_total_ion_current, 110);
    if ms_level == 2 {
        let mut p = Precursor::default();
        let mut si = SelectedIon::default();
        si.set(MS_selected_ion_m_z, 445.34, MS_m_z);
        si.set_value(MS_possible_charge_state, 2);
        p.selected_ions.push(si);
        p.isolation_window
            .set(MS_isolation_window_target_m_z, 445.34, MS_m_z);
        s.precursors.push(p);
    }
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, 4, UO_second);
    s.scan_list.scans.push(scan);
    let mz: Vec<f64> = (0..10).map(|i| (i * 2) as f64).collect();
    let intensity: Vec<f64> = (0..10).map(|i| ((10 - i) * 2) as f64).collect();
    s.set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
        .unwrap();

    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s)],
        dp: None,
    }));
    msd
}

fn write(t: MSnType, msd: &MSData) -> Vec<u8> {
    let mut out = Vec::new();
    SerializerMSn::new(t)
        .with_creation_date("Wed Dec 16 07:42:59 2026\n")
        .write(&mut out, msd, &mut NoProgress)
        .unwrap();
    out
}

fn write_read(t: MSnType, msd: &MSData, ignore_data_processing: bool) {
    let bytes = write(t, msd);
    let mut msd2 = MSData::new();
    SerializerMSn::new(t)
        .read(Box::new(Cursor::new(bytes)), &mut msd2)
        .unwrap();
    let config = DiffConfig {
        ignore_metadata: true,
        ignore_data_processing,
        ..Default::default()
    };
    let diff = diff_msdata(msd, &msd2, &config).unwrap();
    assert!(!diff.is_different(), "{t:?}: {}", diff.report().unwrap());
}

#[test]
fn serializer_write_read() {
    let ms1 = tiny(1);
    let ms2 = tiny(2);
    write_read(MSnType::Ms1, &ms1, false);
    write_read(MSnType::Bms1, &ms1, true);
    write_read(MSnType::Cms1, &ms1, true);
    write_read(MSnType::Ms2, &ms2, false);
    write_read(MSnType::Bms2, &ms2, true);
    write_read(MSnType::Cms2, &ms2, true);
}

// ---------------------------------------------------------------------------
// Exact output of the writers (pwiz formatting, derived from Serializer_MSn.cpp)
// ---------------------------------------------------------------------------

#[test]
fn ms2_text_is_exact() {
    let text = String::from_utf8(write(MSnType::Ms2, &tiny(2))).unwrap();
    let mut expected = String::from(
        "H\tCreationDate Wed Dec 16 07:42:59 2026\n\
         H\tExtractor\tProteoWizard\n\
         H\tExtractor version\tunknown\n\
         H\tSource file\t\n\
         S\t1\t1\t445.34\n\
         I\tNativeID\tscan=1\n\
         I\tRTime\t0.06666667\n\
         I\tBPI\t20\n\
         I\tBPM\t0\n\
         I\tTIC\t110\n\
         Z\t2\t889.6727\n",
    );
    for i in 0..10 {
        expected += &format!("{} {}\n", i * 2, (10 - i) * 2);
    }
    assert_eq!(text, expected);
    // the MS1 writer drops the MS2 spectrum, the MS2 writer the MS1 spectrum
    let ms1_of_ms2 = String::from_utf8(write(MSnType::Ms1, &tiny(2))).unwrap();
    assert_eq!(ms1_of_ms2.lines().count(), 4);
    let ms2_of_ms1 = String::from_utf8(write(MSnType::Ms2, &tiny(1))).unwrap();
    assert_eq!(ms2_of_ms1.lines().count(), 4);
}

#[test]
fn ms2_requires_selected_ion_and_level_2() {
    let mut msd = tiny(2);
    let sl = msd.run.spectrum_list_ptr.take().unwrap();
    let mut s = (*sl.spectrum(0, true).unwrap()).clone();
    s.precursors[0].selected_ions.clear();
    let mut ms3 = (*sl.spectrum(0, true).unwrap()).clone();
    ms3.set_value(MS_ms_level, 3);
    ms3.identity.index = 1;
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s), Arc::new(ms3)],
        dp: None,
    }));
    let text = String::from_utf8(write(MSnType::Ms2, &msd)).unwrap();
    assert_eq!(text.lines().count(), 4);
}

#[test]
fn ez_lines_with_accurate_mass() {
    // read pwiz's v3 MS2 (EZ lines) and write it back: EZ and Z lines from the accurate masses
    let sl = Arc::new(list(TEST_MS2_V3.as_bytes().to_vec(), MSnType::Ms2));
    let mut msd = MSData::new();
    msd.run.spectrum_list_ptr = Some(sl);
    let text = String::from_utf8(write(MSnType::Ms2, &msd)).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[4], "S\t36\t36\t612.19");
    let s508 = lines
        .iter()
        .position(|l| l.starts_with("S\t508\t508\t441.23"))
        .unwrap();
    assert_eq!(lines[s508 + 1], "I\tNativeID\tscan=508");
    assert_eq!(lines[s508 + 2], "I\tRTime\t6.2752");
    assert_eq!(lines[s508 + 6], "I\tEZ\t3\t1318.727\t0\t");
    assert_eq!(lines[s508 + 7], "I\tEZ\t2\t880.4527\t0\t");
    assert_eq!(lines[s508 + 8], "Z\t3\t1318.727");
    assert_eq!(lines[s508 + 9], "Z\t2\t880.4527");
}

#[test]
fn cms2_binary_layout() {
    let bytes = write(MSnType::Cms2, &tiny(2));
    let i32_at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let f32_at = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let f64_at = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
    assert_eq!(i32_at(0), 4); // MSn_Type_CMS2
    assert_eq!(i32_at(4), 3); // version
    assert_eq!(
        &bytes[8..8 + 38],
        b"CreationDate Wed Dec 16 07:42:59 2026\n"
    );
    assert_eq!(
        &bytes[8 + 128..8 + 128 + 24],
        b"Extractor\tProteoWizard\n\0"
    );
    let o = 8 + 2048;
    assert_eq!(i32_at(o), 1);
    assert_eq!(i32_at(o + 4), 1);
    assert_eq!(f64_at(o + 8), 445.34);
    assert_eq!(f32_at(o + 16), 4.0f32 / 60.0);
    assert_eq!(f32_at(o + 20), 20.0); // BPI
    assert_eq!(f64_at(o + 24), 0.0); // BPM
    assert_eq!(f64_at(o + 32), 0.0); // conversion A
    assert_eq!(f64_at(o + 40), 0.0); // conversion B
    assert_eq!(f64_at(o + 48), 110.0); // TIC
    assert_eq!(f32_at(o + 56), 0.0); // IIT
    assert_eq!(i32_at(o + 60), 1); // charge states
    assert_eq!(i32_at(o + 64), 0); // EZ states
    assert_eq!(i32_at(o + 68), 10); // peaks
    assert_eq!(i32_at(o + 72), 2);
    assert_eq!(f64_at(o + 76), 445.34 * 2.0 - 1.00727646688);
    let mz_len = i32_at(o + 84) as usize;
    let int_len = i32_at(o + 88) as usize;
    assert_eq!(bytes.len(), o + 92 + mz_len + int_len);
}

// ---------------------------------------------------------------------------
// MSnReaderTest.cpp
// ---------------------------------------------------------------------------

/// pwiz `checkSpectrumInfo`.
fn check_10_spec(s: &Spectrum, expected: &(usize, i32, f64, usize, f64, f64), ms_level: i32) {
    let &(index, scan, precursor_mz, peaks, first_mz, first_intensity) = expected;
    let mut info = SpectrumInfo::default();
    info.update(s, true).unwrap();
    assert_eq!(info.index, index);
    assert_eq!(info.scan_number, scan);
    assert_eq!(info.ms_level, ms_level);
    assert_eq!(info.data.len(), peaks);
    assert!(close(info.data[0].mz, first_mz, 5e-1));
    assert!(close(info.data[0].intensity, first_intensity, 5e-1));
    if ms_level > 1 {
        assert!(close(info.precursors[0].mz, precursor_mz, 5e-2));
        let si = &s.precursors[0].selected_ions[0];
        // possible charge states are given, so there is no MS_charge_state
        assert!(si.cv_param(MS_charge_state).value.is_empty());
        assert_eq!(values_of(si, MS_possible_charge_state), ["2", "3"]);
    }
}

#[test]
fn msn_reader_opens_every_variant() {
    use rawbridge_msdata::io::{Reader, ReaderConfig, read_head};
    let expected = [
        (4, 122, 576.82, 139, 176.381, 0.9),
        (6, 125, 785.72, 76, 333.224, 0.8),
        (2, 120, 508.95, 82, 261.342, 0.7),
    ];
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ms12/data");
    for (name, ms_level) in [
        ("10-spec.ms1", 1),
        ("10-spec.bms1", 1),
        ("10-spec.cms1", 1),
        ("10-spec.ms2", 2),
        ("10-spec.bms2", 2),
        ("10-spec.bms2.gz", 2),
        ("10-spec.cms2", 2),
    ] {
        let path = data.join(name);
        let path = path.to_str().unwrap();
        let head = read_head(path, 512).unwrap();
        let reader = rawbridge_formats::ms12::ReaderMS1;
        assert!(reader.identify(path, &head).is_some(), "{name}");
        let msd = reader
            .read(path, &head, 0, &ReaderConfig::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
        assert_eq!(sl.size(), 10, "{name}");
        for e in &expected {
            check_10_spec(&sl.spectrum(e.0, true).unwrap(), e, ms_level);
            // pwiz only reports a scan it cannot find; every one is in the file
            assert_eq!(sl.find(&format!("scan={}", e.1)), e.0, "{name}");
        }
    }
}
