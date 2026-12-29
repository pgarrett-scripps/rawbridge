// Ported from ProteoWizard pwiz/data/msdata/Serializer_mz5_Test.cpp (testWriteRead,
// testThreadSafety), SpectrumList_mz5_Test.cpp and ChromatogramList_mz5_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! Write/read round trips of the tiny example document, compared with the pwiz Diff port.

use crate::hdf5fmt::{mz5, mzmlb, verify};
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_msdata::io::{Format, NoProgress, WriteConfig};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{Compression, Numpress, Precision, Prediction};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("msc-hdf5fmt-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn tiny() -> MSData {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    msd
}

#[cfg(feature = "hdf5-c-write")]
fn mz5_write_read(msd: &MSData, config: &WriteConfig, name: &str) -> MSData {
    let path = scratch(name);
    let p = path.to_str().unwrap();
    mz5::write_mz5(msd, p, config, &mut NoProgress).unwrap();
    guard(&path);
    let msd2 = mz5::read_mz5(&path).unwrap();
    std::fs::remove_file(&path).ok();
    msd2
}

/// Every mzMLb writer of this build: hdf5-pure always, libhdf5 with `hdf5-c-write`.
fn mzmlb_backends() -> Vec<mzmlb::Backend> {
    vec![
        mzmlb::Backend::Pure,
        #[cfg(feature = "hdf5-c-write")]
        mzmlb::Backend::C,
    ]
}

fn write_mzmlb_with(msd: &MSData, path: &Path, config: &WriteConfig, b: mzmlb::Backend) {
    mzmlb::write_mzmlb_with_backend(
        msd,
        path.to_str().unwrap(),
        config,
        &mut NoProgress,
        &mut |m| eprintln!("{m}"),
        b,
    )
    .unwrap();
}

/// Writes with every backend (each through the guard); the readings must agree.
fn mzmlb_write_read(msd: &MSData, config: &WriteConfig, name: &str) -> MSData {
    let mut back: Vec<MSData> = Vec::new();
    for b in mzmlb_backends() {
        let path = scratch(&format!("{b:?}-{name}"));
        write_mzmlb_with(msd, &path, config, b);
        guard(&path);
        back.push(mzmlb::read_mzmlb(&path, false).unwrap());
        std::fs::remove_file(&path).ok();
    }
    for other in &back[1..] {
        assert_same(
            &back[0],
            other,
            &DiffConfig::strict(),
            "hdf5-pure vs libhdf5 writer",
        );
    }
    back.swap_remove(0)
}

/// The round-trip guard on a written file: hdf5-pure reads every dataset, attribute and
/// variable-length member (a dangling heap reference fails), and with the C library the
/// independent libhdf5 reading is value-equal.
fn guard(path: &Path) -> verify::Dump {
    let p = path.to_str().unwrap();
    let pure = verify::read_pure(p).unwrap_or_else(|e| panic!("{p}: hdf5-pure: {e}"));
    #[cfg(feature = "hdf5-c-write")]
    {
        let c = verify::read_libhdf5(p).unwrap_or_else(|e| panic!("{p}: libhdf5: {e}"));
        if let Some(d) = verify::compare(&pure, &c) {
            panic!("{p}: hdf5-pure and libhdf5 read differently: {d}");
        }
    }
    pure
}

fn assert_same(a: &MSData, b: &MSData, config: &DiffConfig, what: &str) {
    let d = diff_msdata(a, b, config).unwrap();
    assert!(!d.is_different(), "{what}: round trip differs:\n{d}");
}

#[cfg(feature = "hdf5-c-write")]
fn set_precision(c: &mut WriteConfig, p: Precision) {
    c.binary_encoder.precision = p;
    for acc in ["MS:1000514", "MS:1000515", "MS:1000595"] {
        c.binary_encoder.precision_overrides.insert(acc.into(), p);
    }
}

/// pwiz Serializer_mz5_Test `testWriteRead`.
#[cfg(feature = "hdf5-c-write")]
fn mz5_test_write_read(tag: &str) {
    let msd = tiny();
    let mut config = WriteConfig {
        format: Format::Mz5,
        ..Default::default()
    };
    set_precision(&mut config, Precision::Bits64);
    config.binary_encoder.compression = Compression::Zlib;
    let back = mz5_write_read(&msd, &config, &format!("{tag}-64.mz5"));
    assert_same(&msd, &back, &DiffConfig::default(), "64-bit zlib");
    set_precision(&mut config, Precision::Bits32);
    let back = mz5_write_read(&msd, &config, &format!("{tag}-32.mz5"));
    assert_same(&msd, &back, &DiffConfig::default(), "32-bit zlib");
    config.continue_on_error = true;
    let back = mz5_write_read(&msd, &config, &format!("{tag}-coe.mz5"));
    assert_same(&msd, &back, &DiffConfig::default(), "continueOnError");
    // pwiz: "TODO: test without compression"
    config.binary_encoder.compression = Compression::None;
    let back = mz5_write_read(&msd, &config, &format!("{tag}-none.mz5"));
    assert_same(&msd, &back, &DiffConfig::default(), "no compression");
}

#[cfg(feature = "hdf5-c-write")]
#[test]
fn mz5_write_read_tiny() {
    mz5_test_write_read("single");
}

/// pwiz Serializer_mz5_Test `testThreadSafety` (2, 4 and 8 threads).
#[cfg(feature = "hdf5-c-write")]
#[test]
fn mz5_thread_safety() {
    for n in [2, 4, 8] {
        let handles: Vec<_> = (0..n)
            .map(|i| std::thread::spawn(move || mz5_test_write_read(&format!("t{n}-{i}"))))
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }
}

/// `tests/data/tiny.mz5`: the tiny example written by this crate's mz5 writer (libhdf5,
/// default configuration), so the default build (no C library) tests mz5 reading too.
/// Regenerate with `cargo test -p rawbridge-formats --features hdf5-c-write --
/// --ignored regenerate_tiny_mz5`.
fn tiny_mz5() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/hdf5fmt/data/tiny.mz5")
}

#[cfg(feature = "hdf5-c-write")]
#[test]
#[ignore = "writes tests/data/tiny.mz5"]
fn regenerate_tiny_mz5() {
    let p = tiny_mz5();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    mz5::write_mz5(
        &tiny(),
        p.to_str().unwrap(),
        &WriteConfig::default(),
        &mut NoProgress,
    )
    .unwrap();
}

/// The committed mz5 file reads back as the document it was written from.
#[test]
fn mz5_reads_committed_tiny() {
    let back = mz5::read_mz5(&tiny_mz5()).unwrap();
    assert_same(&tiny(), &back, &DiffConfig::default(), "tiny.mz5");
}

/// The mz5 reader reproduces pwiz's duplicated contacts.
#[test]
fn mz5_contacts_are_read_twice() {
    let msd = tiny();
    assert!(!msd.file_description.contacts.is_empty());
    let back = mz5::read_mz5(&tiny_mz5()).unwrap();
    assert_eq!(
        back.file_description.contacts.len(),
        2 * msd.file_description.contacts.len()
    );
}

/// The tiny example read back from mz5: the committed file in every build and, with the C
/// library, a file written now with the default configuration, as the pwiz list tests do.
#[cfg_attr(not(feature = "hdf5-c-write"), allow(unused_variables))]
fn tiny_mz5_readings(name: &str) -> Vec<MSData> {
    vec![
        mz5::read_mz5(&tiny_mz5()).unwrap(),
        #[cfg(feature = "hdf5-c-write")]
        mz5_write_read(&tiny(), &WriteConfig::default(), name),
    ]
}

/// pwiz SpectrumList_mz5_Test `test`.
#[test]
fn spectrum_list_mz5() {
    for msd in tiny_mz5_readings("spectrum-list.mz5") {
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let ms_level = |s: &Spectrum| s.params.cv_param(cv::MS_ms_level).value_as::<i32>();
        let pairs = |s: &Spectrum| {
            let mut out = Vec::new();
            s.get_mz_intensity_pairs(&mut out).unwrap();
            out.iter().map(|p| (p.mz, p.intensity)).collect::<Vec<_>>()
        };

        // check easy functions
        assert_eq!(sl.size(), 5);
        for (index, scan) in ["19", "20", "21"].into_iter().enumerate() {
            assert_eq!(sl.find(&format!("scan={scan}")), index);
            assert_eq!(sl.find_name_value("scan", scan).unwrap(), [index]);
        }
        let maldi = "sample=1 period=1 cycle=23 experiment=1";
        assert_eq!(sl.find(maldi), 4);
        for (name, value) in [
            ("sample", "1"),
            ("period", "1"),
            ("cycle", "23"),
            ("experiment", "1"),
        ] {
            assert_eq!(sl.find_name_value(name, value).unwrap(), [4], "{name}");
        }
        assert!(sl.find_spot_id("A1").is_empty());
        assert_eq!(sl.find_spot_id("A1,42x42,4242x4242"), [4]);

        // check scan 19, without and with binary data
        let s = sl.spectrum(0, false).unwrap();
        assert_eq!(s.identity.id, "scan=19");
        assert!(s.identity.spot_id.is_empty());
        assert_eq!(ms_level(&s).unwrap(), 1);
        assert!(s.binary_data_array_ptrs.is_empty());
        let identity = sl.spectrum_identity(0).unwrap();
        assert_eq!(identity.index, 0);
        assert_eq!(identity.id, "scan=19");
        assert!(identity.spot_id.is_empty());
        let s = sl.spectrum(0, true).unwrap();
        let expected: Vec<_> = (0..15).map(|i| (f64::from(i), f64::from(15 - i))).collect();
        assert_eq!(pairs(&s), expected);
        assert_eq!(s.scan_list.scans.len(), 1);
        let groups = &s.params.param_group_ptrs;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "CommonMS1SpectrumParams");
        assert_eq!(groups[0].params.cv_params.len(), 2);

        // check scan 20
        let s = sl.spectrum(1, true).unwrap();
        assert_eq!(s.identity.id, "scan=20");
        assert!(s.identity.spot_id.is_empty());
        assert_eq!(ms_level(&s).unwrap(), 2);
        let identity = sl.spectrum_identity(1).unwrap();
        assert_eq!(identity.index, 1);
        assert_eq!(identity.id, "scan=20");
        assert!(identity.spot_id.is_empty());
        let expected: Vec<_> = (0..10)
            .map(|i| (f64::from(2 * i), f64::from((10 - i) * 2)))
            .collect();
        assert_eq!(pairs(&s), expected);
        assert_eq!(s.scan_list.scans.len(), 1);
        let groups = &s.params.param_group_ptrs;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "CommonMS2SpectrumParams");
        assert_eq!(groups[0].params.cv_params.len(), 2);

        // check scan 22 (MALDI)
        let s = sl.spectrum(4, true).unwrap();
        assert_eq!(s.identity.id, maldi);
        assert_eq!(s.identity.spot_id, "A1,42x42,4242x4242");
        assert_eq!(ms_level(&s).unwrap(), 1);
        let identity = sl.spectrum_identity(4).unwrap();
        assert_eq!(identity.index, 4);
        assert_eq!(identity.id, maldi);
        assert_eq!(identity.spot_id, "A1,42x42,4242x4242");
    }
}

/// pwiz ChromatogramList_mz5_Test `test`.
#[test]
fn chromatogram_list_mz5() {
    for msd in tiny_mz5_readings("chromatogram-list.mz5") {
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), 2);
        for (index, id, n) in [(0, "tic", 15), (1, "sic", 10)] {
            assert_eq!(cl.find(id), index);
            let identity = cl.chromatogram_identity(index).unwrap();
            assert_eq!(identity.index, index);
            assert_eq!(identity.id, id);

            let c = cl.chromatogram(index, false).unwrap();
            assert_eq!(c.identity.id, id);
            assert!(c.binary_data_array_ptrs.is_empty());

            let c = cl.chromatogram(index, true).unwrap();
            assert_eq!(c.identity.id, id);
            let mut pairs = Vec::new();
            c.get_time_intensity_pairs(&mut pairs).unwrap();
            let pairs: Vec<_> = pairs.iter().map(|p| (p.time, p.intensity)).collect();
            let expected: Vec<_> = (0..n).map(|i| (f64::from(i), f64::from(n - i))).collect();
            assert_eq!(pairs, expected, "{id}");
        }
    }
}

/// Serializer_mzML_Test `testWriteRead` cases, through mzMLb.
#[test]
fn mzmlb_write_read_tiny() {
    let msd = tiny();
    let mut n = 0;
    let mut case = |config: &WriteConfig, diff: &DiffConfig| {
        n += 1;
        let back = mzmlb_write_read(&msd, config, &format!("tiny{n}.mzMLb"));
        assert_same(&msd, &back, diff, &format!("case {n}"));
    };
    for zlib in [false, true] {
        let mut diff = DiffConfig::default();
        let mut config = WriteConfig {
            format: Format::MzMLb,
            ..Default::default()
        };
        if zlib {
            config.binary_encoder.compression = Compression::Zlib;
        } else {
            config.mzmlb_compression_level = 0;
        }
        case(&config, &diff);
        config.binary_encoder.precision = Precision::Bits32;
        case(&config, &diff);
        config.mzmlb_chunk_size = 64;
        case(&config, &diff);
        diff.precision = 0.01;
        config.binary_encoder.numpress = Numpress::Linear;
        case(&config, &diff);
        config.binary_encoder.numpress = Numpress::Pic;
        case(&config, &diff);
        config.binary_encoder.numpress = Numpress::None;
        config
            .binary_encoder
            .numpress_overrides
            .insert("MS:1000515".into(), Numpress::Slof);
        case(&config, &diff);
        config.binary_encoder.numpress_overrides.clear();
        // truncation and prediction (mzMLb only)
        diff.precision = 1e-3;
        config
            .binary_encoder
            .truncation_overrides
            .insert("MS:1000514".into(), 7);
        config
            .binary_encoder
            .prediction_overrides
            .insert("MS:1000514".into(), Prediction::Linear);
        config
            .binary_encoder
            .prediction_overrides
            .insert("MS:1000515".into(), Prediction::Delta);
        case(&config, &diff);
    }
}

#[test]
fn readers_identify_by_content() {
    use rawbridge_msdata::io::Reader;
    let msd = tiny();
    let a = scratch("ident.mzMLb");
    let b = tiny_mz5();
    mzmlb::write_mzmlb(
        &msd,
        a.to_str().unwrap(),
        &WriteConfig::default(),
        &mut NoProgress,
    )
    .unwrap();
    let (ha, hb) = (
        rawbridge_msdata::io::read_head(a.to_str().unwrap(), 512).unwrap(),
        rawbridge_msdata::io::read_head(b.to_str().unwrap(), 512).unwrap(),
    );
    let (rb, r5) = (crate::hdf5fmt::ReaderMzMLb, crate::hdf5fmt::ReaderMz5);
    assert_eq!(rb.identify(a.to_str().unwrap(), &ha), Some("mzMLb"));
    assert_eq!(rb.identify(b.to_str().unwrap(), &hb), None);
    assert_eq!(r5.identify(b.to_str().unwrap(), &hb), Some("MZ5"));
    assert_eq!(r5.identify(a.to_str().unwrap(), &ha), None);
    assert_eq!(rb.identify("x", b"<?xml"), None);
}

/// The guard reads the committed mz5 file (written by libhdf5) completely: every vlen
/// member of every compound resolves, and libhdf5 reads the same values.
#[test]
fn guard_reads_mz5_vlen_members() {
    let dump = guard(&tiny_mz5());
    assert!(dump.vlen_count() > 20, "{} vlen members", dump.vlen_count());
    let run = &dump.datasets["Run"].values[0];
    assert!(matches!(
        run.member("id"),
        Some(crate::hdf5fmt::pure::Value::VStr(_))
    ));
}

/// The guard catches hdf5-pure's dangling-reference class of bug: a compound with a
/// variable-length member written by hdf5-pure from raw bytes keeps heap ids that name no
/// object, and must not read as an empty string.
#[test]
fn guard_rejects_dangling_heap_references() {
    use hdf5_pure::{CharacterSet, CompoundTypeBuilder, Datatype, StringPadding};
    let vstr = Datatype::VariableLength(hdf5_pure::VariableLengthType::string(
        StringPadding::NullTerminate,
        CharacterSet::Ascii,
    ));
    let t = CompoundTypeBuilder::new()
        .u32_field("index")
        .field("id", vstr)
        .build()
        .unwrap();
    // index 7, then a vlen string of 3 bytes at global heap collection 2048, object 1
    let mut raw = 7u32.to_le_bytes().to_vec();
    raw.extend_from_slice(&3u32.to_le_bytes());
    raw.extend_from_slice(&2048u64.to_le_bytes());
    raw.extend_from_slice(&1u32.to_le_bytes());
    let mut b = hdf5_pure::FileBuilder::new();
    b.create_dataset("Run").with_raw_data(t, raw, 1);
    let path = scratch("dangling.h5");
    b.write(&path).unwrap();
    let e = verify::read_pure(path.to_str().unwrap())
        .unwrap_err()
        .to_string();
    assert!(e.contains("dangling"), "{e}");
    std::fs::remove_file(&path).ok();
}

/// With the C library, mzMLb is written in the HDF5 1.8 format (superblock version 2 or
/// older), which pwiz's HDF5 1.8.7 opens; hdf5-pure writes version 3.
#[test]
fn mzmlb_superblock_versions() {
    let config = WriteConfig {
        format: Format::MzMLb,
        ..Default::default()
    };
    for b in mzmlb_backends() {
        let path = scratch(&format!("sb-{b:?}.mzMLb"));
        write_mzmlb_with(&tiny(), &path, &config, b);
        let sb = std::fs::read(&path).unwrap()[8];
        if b == mzmlb::Backend::Pure {
            assert_eq!(sb, 3, "hdf5-pure: HDF5 1.10 format");
        } else {
            assert!(sb <= 2, "libhdf5: HDF5 1.8 format, superblock {sb}");
        }
        std::fs::remove_file(&path).ok();
    }
    #[cfg(feature = "hdf5-c-write")]
    assert_eq!(
        mzmlb::Backend::default_for_build(),
        mzmlb::Backend::C,
        "the C library writes mzMLb when built in"
    );
}

/// The mzMLb layout pwiz writes: `mzML` (one-byte integers, chunked by the chunk size,
/// fletcher32) with the 10-byte string attribute `version`, and growing array datasets.
#[test]
fn mzmlb_layout() {
    let path = scratch("layout.mzMLb");
    let config = WriteConfig {
        format: Format::MzMLb,
        mzmlb_chunk_size: 64,
        ..Default::default()
    };
    write_mzmlb_with(&tiny(), &path, &config, mzmlb::Backend::Pure);
    let dump = guard(&path);
    let names: Vec<&str> = dump.datasets.keys().map(String::as_str).collect();
    for want in [
        "mzML",
        "mzML_spectrumIndex",
        "mzML_spectrumIndex_idRef",
        "mzML_chromatogramIndex",
        "mzML_chromatogramIndex_idRef",
        "spectrum_MS_1000514_double",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let mzml = &dump.datasets["mzML"];
    assert_eq!(
        mzml.attributes.get("version"),
        Some(&crate::hdf5fmt::pure::Value::Str(b"mzMLb 1.0".to_vec()))
    );
    assert!(mzml.values.len() > 64 * 10, "several chunks of XML");
    let f = hdf5_pure::File::open(&path).unwrap();
    let ds = f.dataset("mzML").unwrap();
    assert_eq!(ds.chunk_shape().unwrap(), Some(vec![64]));
    let filters: Vec<u16> = ds.filters().unwrap().into_iter().map(|f| f.get()).collect();
    assert_eq!(filters, vec![1, 3], "deflate, fletcher32");
    let ds = f.dataset("spectrum_MS_1000514_double").unwrap();
    assert_eq!(ds.chunk_shape().unwrap(), Some(vec![8]));
    let filters: Vec<u16> = ds.filters().unwrap().into_iter().map(|f| f.get()).collect();
    assert_eq!(filters, vec![2, 1, 3], "shuffle, deflate, fletcher32");
    std::fs::remove_file(&path).ok();
}

/// A Blosc-compressed array (filter 32001, as mzdata can write) is read through hdf5-pure's
/// chunk list and decoded with blosc-decode. `tests/data/blosc.mzMLb` holds blosc-decode's
/// c-blosc reference chunk (LZ4 + shuffle, 365 int32 values); see
/// `tests/data/make_blosc_mzmlb.py`.
#[test]
fn mzmlb_reads_blosc_arrays() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/hdf5fmt/data/blosc.mzMLb");
    // the stored chunk, decoded independently of the reader
    let f = hdf5_pure::File::open(&path).unwrap();
    let ds = f.dataset("spectrum_MS_1000515_blosc").unwrap();
    let filters: Vec<u16> = ds.filters().unwrap().into_iter().map(|f| f.get()).collect();
    assert_eq!(filters, vec![crate::hdf5fmt::pure::FILTER_BLOSC]);
    let c = &ds.chunks().unwrap()[0];
    let bytes = std::fs::read(&path).unwrap();
    let stored = &bytes[c.address as usize..(c.address + c.storage_size) as usize];
    let want: Vec<f64> = blosc_decode::decompress(stored)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| i32::from_le_bytes(*b) as f64)
        .collect();
    assert_eq!(want.len(), 365);
    assert_eq!(&want[..4], &[999.0, 998.0, 1000.0, 999.0]);

    let msd = mzmlb::read_mzmlb(&path, false).unwrap();
    let list = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let s = list.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 365);
    let mz = s.get_mz_array().unwrap();
    assert_eq!(mz.data, (0..365).map(f64::from).collect::<Vec<_>>());
    assert_eq!(s.get_intensity_array().unwrap().data, want);
    // the guard's reading goes through the same Blosc path
    let dump = verify::read_pure(path.to_str().unwrap()).unwrap();
    assert_eq!(dump.datasets["spectrum_MS_1000515_blosc"].values.len(), 365);
}

/// Spectra read by several threads at once keep their own arrays: every read of the XML has its
/// own position.
#[test]
fn mzmlb_concurrent_reads_keep_their_arrays() {
    const N: usize = 64;
    let mut msd = tiny();
    let mut list = SpectrumListSimple::default();
    for i in 0..N {
        let mut s = Spectrum::default();
        s.identity.index = i;
        s.identity.id = format!("scan={}", i + 1);
        s.set_mz_intensity_arrays(
            &[100.0 + i as f64, 1000.0 + i as f64],
            &[1.0 + i as f64, 2.0 + i as f64],
            MS_number_of_detector_counts,
        )
        .unwrap();
        list.spectra.push(std::sync::Arc::new(s));
    }
    msd.run.spectrum_list_ptr = Some(std::sync::Arc::new(list));
    let path = scratch("concurrent.mzMLb");
    let config = WriteConfig {
        format: Format::MzMLb,
        ..Default::default()
    };
    write_mzmlb_with(&msd, &path, &config, mzmlb::Backend::Pure);
    let back = mzmlb::read_mzmlb(&path, false).unwrap();
    let list = back.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(list.size(), N);
    std::thread::scope(|scope| {
        for t in 0..8 {
            scope.spawn(move || {
                for k in 0..20 * N {
                    let i = (k * 7 + t * 11) % N;
                    let s = list.spectrum(i, true).unwrap();
                    assert_eq!(s.identity.index, i);
                    let mz = &s.get_mz_array().unwrap().data;
                    assert_eq!(mz, &[100.0 + i as f64, 1000.0 + i as f64], "spectrum {i}");
                    let intensity = &s.get_intensity_array().unwrap().data;
                    assert_eq!(intensity, &[1.0 + i as f64, 2.0 + i as f64], "spectrum {i}");
                }
            });
        }
    });
    std::fs::remove_file(&path).ok();
}

/// Chunks with Blosc and Fletcher32 (read here, not by hdf5-pure): intact ones are read, a
/// changed byte is an error. `tests/data/blosc_fletcher32.mzMLb` stores the m/z chunk without
/// Blosc, so nothing but the checksum can tell.
#[test]
fn blosc_datasets_check_fletcher32() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/hdf5fmt/data/blosc_fletcher32.mzMLb");
    let good = std::fs::read(&path).unwrap();
    let msd = mzmlb::read_mzmlb(&path, false).unwrap();
    let s = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let s = s.spectrum(0, true).unwrap();
    let mz: Vec<f64> = (0..365).map(f64::from).collect();
    assert_eq!(s.get_mz_array().unwrap().data, mz);
    assert_eq!(s.get_intensity_array().unwrap().data[..2], [999.0, 998.0]);

    let f = hdf5_pure::File::open(&path).unwrap();
    for name in ["spectrum_MS_1000514_fletcher", "spectrum_MS_1000515_blosc"] {
        let c = &f.dataset(name).unwrap().chunks().unwrap()[0];
        for at in [
            c.address + c.storage_size / 2,
            c.address + c.storage_size - 1,
        ] {
            let mut bad = good.clone();
            bad[at as usize] ^= 0x10;
            let copy = scratch("fletcher.mzMLb");
            std::fs::write(&copy, &bad).unwrap();
            let msd = mzmlb::read_mzmlb(&copy, false).unwrap();
            let list = msd.run.spectrum_list_ptr.as_ref().unwrap();
            let e = list.spectrum(0, true).expect_err(name).to_string();
            assert!(e.contains("Fletcher32"), "{name}: {e}");
            std::fs::remove_file(&copy).ok();
        }
    }
}
