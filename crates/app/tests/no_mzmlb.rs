//! Without cargo feature `mzmlb` (the default build, no HDF5 C library), mzMLb/mz5 input and
//! output stop with an error that names the feature: a failing exit code, no panic, no output file.

#![cfg(not(feature = "mzmlb"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("msc-nomzmlb-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn rawbridge(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

/// stdout and stderr together: msconvert prints per-file errors on stdout, as pwiz does.
fn console(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_names_feature(out: &Output, what: &str) {
    let stderr = console(out);
    assert!(!out.status.success(), "{what}: {stderr}");
    assert!(!stderr.contains("panicked"), "{what}: {stderr}");
    assert!(
        stderr.contains("mzmlb"),
        "{what}: no feature name in {stderr}"
    );
}

#[test]
fn mzmlb_and_mz5_output_name_the_feature() {
    let input =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity/inputs/BSA-FT-HCD.mzML");
    for flag in ["--mzMLb", "--mz5"] {
        let s = Scratch::new(&flag[2..]);
        let out = rawbridge(
            &s.0,
            &["convert", input.to_str().unwrap(), "-o", "out", flag],
        );
        assert_names_feature(&out, flag);
        assert!(
            console(&out).contains("--features mzmlb"),
            "{flag}: {}",
            console(&out)
        );
        let written: Vec<_> = std::fs::read_dir(s.0.join("out"))
            .map(|d| d.map(|e| e.unwrap().file_name()).collect())
            .unwrap_or_default();
        assert!(written.is_empty(), "{flag}: wrote {written:?}");
    }
}

#[test]
fn hdf5_input_names_the_feature() {
    let s = Scratch::new("input");
    // An HDF5 signature and an mzMLb-like root link name: identified, not opened.
    let mut bytes = vec![0x89, b'H', b'D', b'F', b'\r', b'\n', 0x1a, b'\n'];
    bytes.resize(512, 0);
    bytes.extend_from_slice(b"mzML");
    bytes.resize(4096, 0);
    std::fs::write(s.0.join("x.mzMLb"), &bytes).unwrap();
    let out = rawbridge(&s.0, &["convert", "x.mzMLb", "-o", "out"]);
    assert_names_feature(&out, "convert x.mzMLb");
    assert!(
        console(&out).contains("--features mzmlb"),
        "{}",
        console(&out)
    );
    let out = rawbridge(&s.0, &["info", "x.mzMLb"]);
    assert_names_feature(&out, "info x.mzMLb");
}
