//! Oracle MGF round trip: every `--mgf` output cached under `~/.cache/msconvert-rs/oracle/`
//! (msconvert 3.0.26121) is read with [`MgfReader`] and written again with [`MgfWriter`]; the
//! bytes must be identical. Skips when the oracle cache is absent (e.g. CI without the cache).

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use rawbridge_formats::mgf::{MgfReader, MgfWriter};
use rawbridge_msdata::io::{Format, NoProgress, Reader, ReaderConfig, WriteConfig, Writer};
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "mgf") {
            out.push(p);
        }
    }
}

#[test]
fn oracle_mgf_rewrites_byte_identical() {
    let Some(home) = std::env::var_os("HOME") else {
        require_fixtures::skip("HOME is not set (oracle cache ~/.cache/msconvert-rs/oracle)");
        return;
    };
    let root = Path::new(&home).join(".cache/msconvert-rs/oracle");
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    if files.is_empty() {
        require_fixtures::skip(format!("no --mgf oracle output under {}", root.display()));
        return;
    }
    let config = WriteConfig {
        format: Format::Mgf,
        ..Default::default()
    };
    let mut failures = Vec::new();
    for f in &files {
        let path = f.to_str().unwrap();
        let expected = std::fs::read(f).unwrap();
        assert!(MgfReader.identify(path, b"").is_some());
        let msd = MgfReader
            .read(path, b"", 0, &ReaderConfig::default())
            .unwrap();
        let mut out = Vec::new();
        MgfWriter
            .write(&msd, &mut out, &config, &mut NoProgress)
            .unwrap();
        if out != expected {
            let line = out
                .split(|&b| b == b'\n')
                .zip(expected.split(|&b| b == b'\n'))
                .position(|(a, b)| a != b);
            failures.push(format!("{path}: first differing line {line:?}"));
        }
        eprintln!("{} bytes ok-or-not: {}", expected.len(), path);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
