//! Write/read round trips compared with msc-diff in strict mode (parity tier A).

use crate::mzpeak::{read_mzpeak, write_mzpeak};
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_msdata::io::{Format, NoProgress, WriteConfig};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::Precision;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn config(precision: Precision) -> WriteConfig {
    let mut c = WriteConfig {
        format: Format::MzPeak,
        ..Default::default()
    };
    c.binary_encoder.precision = precision;
    c
}

/// msconvert's default precision: 64-bit m/z and time, 32-bit intensity.
fn msconvert_default() -> WriteConfig {
    let mut c = config(Precision::Bits64);
    c.binary_encoder.precision_overrides.insert(
        rawbridge_msdata::numcodec::accession::INTENSITY_ARRAY.into(),
        Precision::Bits32,
    );
    c
}

fn round_trip(msd: &MSData, config: &WriteConfig, dir: &Path, name: &str) -> MSData {
    let path = dir.join(name);
    let mut f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    write_mzpeak(msd, &mut f, config, &mut NoProgress).unwrap();
    drop(f);
    read_mzpeak(&path).unwrap()
}

fn assert_same(a: &MSData, b: &MSData, what: &str) {
    let d = diff_msdata(a, b, &DiffConfig::strict()).unwrap();
    assert!(!d.is_different(), "{what}: round trip differs:\n{d}");
}

fn mini_parity_inputs() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/tests/data/mini-parity/inputs");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mzML"))
        .collect();
    v.sort();
    v
}

#[test]
fn tiny_round_trips_at_tier_a() {
    let dir = tempfile::tempdir().unwrap();
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let back = round_trip(&msd, &config(Precision::Bits64), dir.path(), "tiny.mzpeak");
    assert_same(&msd, &back, "tiny");
}

#[test]
fn mini_parity_inputs_round_trip_at_tier_a() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = mini_parity_inputs();
    assert!(inputs.len() >= 5);
    for input in inputs {
        let msd = crate::mzml::read::read_mzml(&input).unwrap();
        let name = input.file_name().unwrap().to_string_lossy().to_string();
        for (tag, cfg) in [
            ("64", config(Precision::Bits64)),
            ("default", msconvert_default()),
        ] {
            let back = round_trip(&msd, &cfg, dir.path(), &format!("{name}.{tag}.mzpeak"));
            assert_same(&msd, &back, &format!("{name} ({tag})"));
        }
    }
}

/// The writer's own entry in the software list is not mzML software: it is left out on reading, also
/// under its first key.
#[test]
fn the_writers_software_entry_is_not_read_back() {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let writer = [("rawbridge_mzpeak".to_string(), "0.1.0".to_string())];
    let written = crate::mzpeak::meta::build(&msd, &writer).to_string();
    let key = "opt_rawbridge_writer";
    let ids =
        |m: &MSData| -> Vec<String> { m.software_ptrs.iter().map(|x| x.id.clone()).collect() };
    assert_eq!(written.matches(key).count(), 1);
    for text in [
        written.clone(),
        written.replace(key, "opt_msconvert_rs_writer"),
    ] {
        let header = crate::mzpeak::meta::parse(&serde_json::from_str(&text).unwrap());
        assert_eq!(ids(&header.msd), ids(&msd));
    }
}

#[test]
fn archive_is_conformant_shape() {
    let dir = tempfile::tempdir().unwrap();
    let input = &mini_parity_inputs()[0];
    let msd = crate::mzml::read::read_mzml(input).unwrap();
    let path = dir.path().join("a.mzpeak");
    let mut f = std::fs::File::create(&path).unwrap();
    write_mzpeak(&msd, &mut f, &msconvert_default(), &mut NoProgress).unwrap();
    drop(f);
    let members = crate::mzpeak::zip::list_members(&path).unwrap();
    assert_eq!(members.last().unwrap().name, "mzpeak_index.json");
    let file = std::sync::Arc::new(std::fs::File::open(&path).unwrap());
    let index: serde_json::Value = serde_json::from_slice(
        &crate::mzpeak::zip::FileSlice::new(
            file.clone(),
            members.last().unwrap().start,
            members.last().unwrap().len,
        )
        .read_all()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(index["metadata"]["version"], crate::mzpeak::SPEC_VERSION);
    // every member except the index is listed, with a matching SHA-512
    use sha2::Digest;
    for m in &members[..members.len() - 1] {
        let entry = index["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == m.name.as_str())
            .unwrap_or_else(|| panic!("{} not in index", m.name));
        let bytes = crate::mzpeak::zip::FileSlice::new(file.clone(), m.start, m.len)
            .read_all()
            .unwrap();
        let hex: String = sha2::Sha512::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(entry["checksum"], hex.as_str(), "{}", m.name);
    }
}

#[test]
fn reader_identifies_archives_only() {
    use rawbridge_msdata::io::Reader;
    let dir = tempfile::tempdir().unwrap();
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let path = dir.path().join("t.mzpeak");
    let mut f = std::fs::File::create(&path).unwrap();
    write_mzpeak(&msd, &mut f, &config(Precision::Bits64), &mut NoProgress).unwrap();
    drop(f);
    let head = rawbridge_msdata::io::read_head(path.to_str().unwrap(), 512).unwrap();
    assert_eq!(
        crate::mzpeak::ReaderMzPeak.identify(path.to_str().unwrap(), &head),
        Some("mzPeak")
    );
    let other = dir.path().join("x.zip");
    {
        let mut f = std::fs::File::create(&other).unwrap();
        let mut z = crate::mzpeak::zip::ZipOut::new(&mut f);
        z.add_bytes("a.txt", b"x").unwrap();
        z.finish().unwrap();
    }
    let head = rawbridge_msdata::io::read_head(other.to_str().unwrap(), 512).unwrap();
    assert_eq!(
        crate::mzpeak::ReaderMzPeak.identify(other.to_str().unwrap(), &head),
        None
    );
}

fn array(t: CVID, unit: CVID, data: Vec<f64>) -> BinaryDataArrayPtr {
    let mut a = BinaryDataArray {
        data,
        ..Default::default()
    };
    a.params.cv_params.push(CVParam {
        cvid: t,
        value: String::new(),
        units: unit,
    });
    std::sync::Arc::new(a)
}

/// Spectra and chromatograms that do not fit the point columns: unsorted m/z, extra and
/// integer arrays, arrays in an unusual order, ion mobility, empty and array-less spectra,
/// seconds, odd parameter order and units, user param types, several precursors, products.
fn awkward() -> MSData {
    use std::sync::Arc;
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let dp = msd.data_processing_ptrs[0].clone();
    let ic = msd.instrument_configuration_ptrs[0].clone();
    let mut spectra = Vec::new();
    let mk = |i: usize, id: &str| {
        let mut s = Spectrum::default();
        s.identity.index = i;
        s.identity.id = id.to_string();
        s
    };
    // 0: profile with ion mobility, unusual parameter order and units
    let mut s = mk(0, "scan=1");
    s.params
        .cv_params
        .push(CVParam::with_value(MS_total_ion_current, 1234.5));
    s.params.set_cv(MS_profile_spectrum);
    s.params.set_value(MS_ms_level, 1);
    s.params.set_cv(MS_MS1_spectrum);
    s.params
        .user_params
        .push(UserParam::new("note", "1.50", "xsd:double", CVID_Unknown));
    s.params
        .user_params
        .push(UserParam::new("flag", "true", "xsd:boolean", CVID_Unknown));
    s.params
        .user_params
        .push(UserParam::new("untyped", "42", "", CVID_Unknown));
    let mut scan = Scan::default();
    scan.params.set(MS_scan_start_time, 12.5, UO_second);
    scan.params.set(
        MS_inverse_reduced_ion_mobility,
        0.987,
        MS_volt_second_per_square_centimeter,
    );
    scan.instrument_configuration_ptr = Some(ic.clone());
    let mut w = ScanWindow::default();
    w.params.set(MS_scan_window_lower_limit, 100.25, MS_m_z);
    w.params.set(MS_scan_window_upper_limit, 2000.5, MS_m_z);
    scan.scan_windows.push(w);
    s.scan_list.scans.push(scan);
    s.scan_list.params.set_cv(MS_no_combination);
    s.binary_data_array_ptrs = vec![
        array(MS_m_z_array, MS_m_z, vec![300.0, 100.0, 200.0]),
        array(
            MS_intensity_array,
            MS_number_of_detector_counts,
            vec![1.0, 2.0, 3.0],
        ),
        array(
            MS_mean_inverse_reduced_ion_mobility_array,
            MS_volt_second_per_square_centimeter,
            vec![0.9, 1.0, 1.1],
        ),
        array(
            MS_charge_array,
            MS_number_of_detector_counts,
            vec![1.0, 2.0, 3.0],
        ),
    ];
    s.default_array_length = 3;
    spectra.push(s);
    // 1: centroid, unsorted m/z, two precursors (MSX), product
    let mut s = mk(1, "scan=2");
    s.params.set_value(MS_ms_level, 2);
    s.params.set_cv(MS_centroid_spectrum);
    s.params.set_cv(MS_negative_scan);
    s.data_processing_ptr = Some(dp.clone());
    s.binary_data_array_ptrs = vec![
        array(MS_m_z_array, MS_m_z, vec![300.0, 100.0]),
        array(
            MS_intensity_array,
            MS_number_of_detector_counts,
            vec![5.0, 6.0],
        ),
    ];
    s.default_array_length = 2;
    for (k, mz) in [(0, 445.3), (1, 512.7)] {
        let mut p = Precursor::new(mz);
        p.spectrum_id = "scan=1".into();
        p.isolation_window
            .set(MS_isolation_window_target_m_z, mz, MS_m_z);
        p.activation.set_cv(MS_electron_transfer_dissociation);
        p.activation
            .set_cv(MS_supplemental_collision_induced_dissociation);
        p.activation
            .set(MS_collision_energy, 25 + k, UO_electronvolt);
        p.selected_ions.push(SelectedIon::default());
        p.selected_ions[0]
            .params
            .set(MS_charge_state, 2 + k, CVID_Unknown);
        s.precursors.push(p);
    }
    let mut prod = Product::default();
    prod.isolation_window
        .set(MS_isolation_window_target_m_z, 150.5, MS_m_z);
    s.products.push(prod);
    spectra.push(s);
    // 2: empty profile spectrum with an integer array, defaultArrayLength mismatch
    let mut s = mk(2, "scan=3");
    s.params.set_value(MS_ms_level, 1);
    s.binary_data_array_ptrs = vec![
        array(MS_m_z_array, MS_m_z, vec![]),
        array(MS_intensity_array, MS_number_of_detector_counts, vec![]),
    ];
    let mut ia = IntegerDataArray {
        data: vec![7, -8, 9],
        ..Default::default()
    };
    ia.params
        .set(MS_non_standard_data_array, "counts", UO_dimensionless_unit);
    s.integer_data_array_ptrs.push(Arc::new(ia));
    s.default_array_length = 17;
    spectra.push(s);
    // 3: arrays in the wrong order, and no arrays at all for 4
    let mut s = mk(3, "scan=4");
    s.binary_data_array_ptrs = vec![
        array(MS_intensity_array, MS_number_of_detector_counts, vec![1.0]),
        array(MS_m_z_array, MS_m_z, vec![10.0]),
    ];
    s.default_array_length = 1;
    spectra.push(s);
    let mut s = mk(4, "scan=5");
    s.default_array_length = 5;
    spectra.push(s);
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: spectra.into_iter().map(Arc::new).collect(),
        dp: Some(dp.clone()),
    }));
    // chromatograms: seconds, minutes with an extra array, and an SRM transition
    let mut c0 = Chromatogram::default();
    c0.identity.index = 0;
    c0.identity.id = "TIC".into();
    c0.params.set_cv(MS_TIC_chromatogram);
    c0.binary_data_array_ptrs = vec![
        array(MS_time_array, UO_second, vec![0.5, 61.25, 122.0]),
        array(
            MS_intensity_array,
            MS_number_of_detector_counts,
            vec![10.0, 20.0, 30.0],
        ),
    ];
    c0.default_array_length = 3;
    let mut c1 = Chromatogram::default();
    c1.identity.index = 1;
    c1.identity.id = "SRM SIC Q1=500 Q3=300".into();
    c1.params
        .set_cv(MS_selected_reaction_monitoring_chromatogram);
    c1.precursor
        .isolation_window
        .set(MS_isolation_window_target_m_z, 500.0, MS_m_z);
    c1.precursor
        .activation
        .set_cv(MS_collision_induced_dissociation);
    c1.product
        .isolation_window
        .set(MS_isolation_window_target_m_z, 300.0, MS_m_z);
    c1.binary_data_array_ptrs = vec![
        array(MS_time_array, UO_minute, vec![1.0, 2.0]),
        array(
            MS_intensity_array,
            MS_number_of_detector_counts,
            vec![3.0, 4.0],
        ),
        array(MS_signal_to_noise_array, CVID_Unknown, vec![0.5, 0.25]),
    ];
    c1.default_array_length = 2;
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListSimple {
        chromatograms: vec![Arc::new(c0), Arc::new(c1)],
        dp: Some(dp),
    }));
    msd
}

#[test]
fn awkward_document_round_trips_at_tier_a() {
    let dir = tempfile::tempdir().unwrap();
    let msd = awkward();
    for (tag, cfg) in [
        ("64", config(Precision::Bits64)),
        ("default", msconvert_default()),
    ] {
        let back = round_trip(&msd, &cfg, dir.path(), &format!("awkward.{tag}.mzpeak"));
        assert_same(&msd, &back, &format!("awkward ({tag})"));
        // the ion mobility spectrum is stored as point columns although its m/z is not sorted
        let s0 = back
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .spectrum(0, true)
            .unwrap();
        assert_eq!(s0.binary_data_array_ptrs.len(), 4);
    }
}

/// A trace whose data cannot be read keeps its place in the list, in mzML and mzPeak.
#[test]
fn an_unreadable_chromatogram_is_written_without_points() {
    let mut msd = awkward();
    let list = msd.run.chromatogram_list_ptr.clone().unwrap();
    let c = rawbridge_msdata::warning::unreadable_chromatogram(
        list.chromatogram_identity(0).unwrap(),
        MS_pressure_chromatogram,
        &"the trace is cut",
    );
    let id = c.identity.id.clone();
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListSimple {
        chromatograms: vec![Arc::new(c), list.chromatogram(1, true).unwrap()],
        dp: list.data_processing_ptr(),
    }));
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(Precision::Bits64);
    let mzpeak = round_trip(&msd, &cfg, dir.path(), "unreadable.mzpeak");
    let path = dir.path().join("unreadable.mzML");
    let mut out = Vec::new();
    crate::mzml::write::write_mzml(&msd, &mut out, &(&cfg).into(), &mut NoProgress).unwrap();
    std::fs::write(&path, out).unwrap();
    let mzml = crate::mzml::read::read_mzml(&path).unwrap();
    for back in [mzpeak, mzml] {
        let list = back.run.chromatogram_list_ptr.unwrap();
        assert_eq!(list.size(), 2);
        let c = list.chromatogram(0, true).unwrap();
        assert_eq!(
            (c.identity.id.as_str(), c.default_array_length),
            (id.as_str(), 0)
        );
        assert!(c.params.has_cv_param(MS_pressure_chromatogram));
        assert_eq!(c.params.user_params[0].value, "the trace is cut");
        assert_eq!(list.chromatogram(1, true).unwrap().default_array_length, 2);
    }
}

#[test]
fn worker_threads_give_identical_archives() {
    let input = &mini_parity_inputs()[0];
    let msd = crate::mzml::read::read_mzml(input).unwrap();
    let write = |threads: usize| {
        let mut c = msconvert_default();
        c.worker_threads = threads;
        let mut out = Vec::new();
        write_mzpeak(&msd, &mut out, &c, &mut NoProgress).unwrap();
        out
    };
    assert_eq!(write(1), write(4));
}
