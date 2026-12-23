// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzML_Test.cpp (testWriteRead) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! Write then read round trips (reader + writer), compared with the pwiz Diff port.
//! - pwiz `Serializer_mzML_Test::testWriteRead`: tiny with every encoder config.
//! - Every pwiz corpus mzML: read, write, read again; the two reads must not differ.

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_formats::mzml::read::read_mzml;
use rawbridge_formats::mzml::write::{SerializerConfig, write_mzml};
use rawbridge_msdata::io::NoProgress;
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{Compression, Numpress, Precision};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("msc-mzml-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn write_read(msd: &MSData, config: &SerializerConfig, name: &str) -> MSData {
    let path = scratch(name);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    write_mzml(msd, &mut out, config, &mut NoProgress).unwrap();
    drop(out);
    let msd2 = read_mzml(&path).unwrap();
    std::fs::remove_file(&path).ok();
    msd2
}

fn assert_no_diff(a: &MSData, b: &MSData, config: &DiffConfig, what: &str) {
    let d = diff_msdata(a, b, config).unwrap();
    assert!(!d.is_different(), "{what}: round trip differs:\n{:#?}", d);
}

/// pwiz Serializer_mzML_Test `testWriteRead`.
#[test]
fn tiny_write_read() {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let mut n = 0;
    let mut case = |msd: &MSData, config: &SerializerConfig, diff: &DiffConfig| {
        n += 1;
        let msd2 = write_read(msd, config, &format!("tiny{n}.mzML"));
        assert_no_diff(msd, &msd2, diff, &format!("case {n}"));
    };
    for zlib in [false, true] {
        let mut diff = DiffConfig::default();
        let mut config = SerializerConfig::default();
        if zlib {
            config.binary_encoder.compression = Compression::Zlib;
        }
        assert_eq!(config.binary_encoder.precision, Precision::Bits64);
        case(&msd, &config, &diff);
        config.binary_encoder.precision = Precision::Bits32;
        case(&msd, &config, &diff);
        config.indexed = false;
        case(&msd, &config, &diff);
        // lossy compression, increase allowable mismatch
        diff.precision = 0.01;
        config.binary_encoder.numpress = Numpress::Linear;
        case(&msd, &config, &diff);
        config.binary_encoder.numpress = Numpress::Pic;
        case(&msd, &config, &diff);
        config.binary_encoder.numpress = Numpress::None;
        config
            .binary_encoder
            .numpress_overrides
            .insert("MS:1000515".into(), Numpress::Slof);
        case(&msd, &config, &diff);
        if zlib {
            // provoke numpress temporary disable
            config.binary_encoder.numpress_linear_error_tolerance = 0.000000001;
            config.binary_encoder.numpress_slof_error_tolerance = 0.000000001;
            case(&msd, &config, &diff);
        }
    }
}

fn corpus_files() -> Vec<PathBuf> {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>, in_data: bool) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let in_data = in_data || name.ends_with("_Test.data") || name == "pwiz-corpus";
            if p.is_dir() {
                collect(&p, out, in_data);
            } else if in_data && name.ends_with(".mzML") {
                out.push(p);
            }
        }
    }
    let roots: Vec<PathBuf> = match std::env::var_os("MSC_MZML_CORPUS") {
        Some(v) => std::env::split_paths(&v).collect(),
        None => {
            let cache = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".cache/msconvert-rs");
            vec![
                cache.join("pwiz/pwiz/data/vendor_readers"),
                cache.join("fixtures"),
            ]
        }
    };
    let mut out = Vec::new();
    for r in roots {
        collect(&r, &mut out, false);
    }
    out
}

/// Corpus: read, write (default config: 64-bit, no compression), read; no Diff.
#[test]
fn corpus_read_write_read() {
    let files = corpus_files();
    if files.is_empty() {
        assert!(
            std::env::var_os("MSC_MZML_CORPUS_OPTIONAL").is_some(),
            "no corpus found; extract it or set MSC_MZML_CORPUS_OPTIONAL=1"
        );
        require_fixtures::skip(
            "no mzML corpus under ~/.cache/msconvert-rs/{pwiz/pwiz/data/vendor_readers,fixtures} or MSC_MZML_CORPUS (MSC_MZML_CORPUS_OPTIONAL is set)",
        );
        return;
    }
    let mut failures = Vec::new();
    for f in &files {
        let result = std::panic::catch_unwind(|| {
            let a = read_mzml(f).map_err(|e| format!("read: {e}"))?;
            let path = scratch("corpus.mzML");
            {
                let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
                write_mzml(&a, &mut out, &SerializerConfig::default(), &mut NoProgress)
                    .map_err(|e| format!("write: {e}"))?;
            }
            let b = read_mzml(&path).map_err(|e| format!("reread: {e}"))?;
            let d = diff_msdata(&a, &b, &DiffConfig::default()).map_err(|e| e.to_string())?;
            if d.is_different() {
                return Err(format!("{:#?}", d).chars().take(3000).collect::<String>());
            }
            Ok::<_, String>(())
        });
        match result {
            Ok(Ok(())) => eprintln!("ok   {}", f.display()),
            Ok(Err(e)) => {
                eprintln!("FAIL {}: {e}", f.display());
                failures.push(f.display().to_string());
            }
            Err(_) => {
                eprintln!("FAIL {}: panic", f.display());
                failures.push(f.display().to_string());
            }
        }
    }
    eprintln!(
        "roundtrip corpus: {} ok, {} failed",
        files.len() - failures.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// SpectrumListCacheTest.cpp testFileReads (pwiz at ed8dc8a, Apache-2.0), the reader half: a
/// metadata-only read has no binary data, and reading the same spectrum with binary data
/// afterwards gives what a fresh reader gives. The cache half (metadata-only mode) has no
/// counterpart here.
#[test]
fn delayed_binary_read() {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let config = SerializerConfig::default();
    let open = |name| {
        write_read(&msd, &config, name)
            .run
            .spectrum_list_ptr
            .unwrap()
    };
    let (fresh, cached) = (open("delayed-a"), open("delayed-b"));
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
