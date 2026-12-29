//! mzMLb and mz5 in every build. Reading is hdf5-pure. Without cargo feature `hdf5-c-write`
//! (no HDF5 C library) mzMLb is written by hdf5-pure in the HDF5 1.10 format with one note on
//! stderr, and `--mz5` stops with an error that names the feature: a failing exit code, no
//! panic, no output file. With it, both are written by libhdf5 (pwiz-readable), no note.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("msc-hdf5default-{}-{tag}", std::process::id()));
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

fn input() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity/inputs/BSA-FT-HCD.mzML")
}

fn assert_ok(out: &Output, what: &str) {
    assert!(out.status.success(), "{what}: {}", console(out));
    assert!(
        !console(out).contains("panicked"),
        "{what}: {}",
        console(out)
    );
}

#[cfg(not(feature = "hdf5-c-write"))]
#[test]
fn mz5_output_names_the_feature() {
    let s = Scratch::new("mz5");
    let out = rawbridge(
        &s.0,
        &["convert", input().to_str().unwrap(), "-o", "out", "--mz5"],
    );
    let text = console(&out);
    assert!(!out.status.success(), "--mz5: {text}");
    assert!(!text.contains("panicked"), "--mz5: {text}");
    assert!(text.contains("--features hdf5-c-write"), "--mz5: {text}");
    let written: Vec<_> = std::fs::read_dir(s.0.join("out"))
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(written.is_empty(), "--mz5: wrote {written:?}");
}

/// mzMLb out, then back in: `info` and a conversion to mzML read it.
#[test]
fn mzmlb_output_and_input_work() {
    let s = Scratch::new("mzmlb");
    let out = rawbridge(
        &s.0,
        &["convert", input().to_str().unwrap(), "-o", "out", "--mzMLb"],
    );
    assert_ok(&out, "--mzMLb");
    let path = s.0.join("out/BSA-FT-HCD.mzMLb");
    let note = "mzMLb written in HDF5 1.10 format; pwiz 3.0 (HDF5 1.8) cannot read it; \
                build with --features hdf5-c-write for pwiz-readable output";
    let stderr = String::from_utf8_lossy(&out.stderr);
    let superblock = std::fs::read(&path).unwrap()[8];
    if cfg!(feature = "hdf5-c-write") {
        assert!(!stderr.contains(note), "{stderr}");
        assert!(superblock <= 2, "HDF5 1.8 format (superblock {superblock})");
    } else {
        assert_eq!(stderr.matches(note).count(), 1, "{stderr}");
        assert_eq!(superblock, 3, "hdf5-pure's HDF5 1.10 format");
    }
    let out = rawbridge(&s.0, &["info", "out/BSA-FT-HCD.mzMLb"]);
    assert_ok(&out, "info");
    assert!(console(&out).contains("mzMLb"), "{}", console(&out));
    let out = rawbridge(
        &s.0,
        &["convert", "out/BSA-FT-HCD.mzMLb", "-o", "back", "--mgf"],
    );
    assert_ok(&out, "mzMLb to MGF");
    let mgf = std::fs::read_to_string(s.0.join("back/BSA-FT-HCD.mgf")).unwrap();
    assert!(mgf.contains("BEGIN IONS"), "{mgf}");
}

/// `--mzMLb -o -` writes plain mzML, as pwiz does: only the recorded command line and the
/// checksum over it differ from `--mzML -o -` (checked against pwiz 3.0.26121).
#[test]
fn mzmlb_to_stdout_is_mzml() {
    let s = Scratch::new("stdout");
    let run = |format: &str| {
        let out = rawbridge(
            &s.0,
            &["convert", input().to_str().unwrap(), format, "-o", "-"],
        );
        assert_ok(&out, format);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("</indexedmzML>"), "{text}");
        text.replace(format, "FORMAT")
            .lines()
            .filter(|l| !l.contains("<fileChecksum>") && !l.contains("<indexListOffset>"))
            .filter(|l| !l.contains("<offset "))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(run("--mzMLb"), run("--mzML"));
}

/// mz5 input (written by libhdf5: rawbridge_formats::hdf5fmt's committed `tiny.mz5`).
#[test]
fn mz5_input_works() {
    let s = Scratch::new("mz5in");
    let tiny = Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/hdf5fmt/data/tiny.mz5");
    std::fs::copy(&tiny, s.0.join("tiny.mz5")).unwrap();
    let out = rawbridge(&s.0, &["convert", "tiny.mz5", "-o", "out"]);
    assert_ok(&out, "mz5 to mzML");
    let written: Vec<PathBuf> = std::fs::read_dir(s.0.join("out"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let mzml = written
        .iter()
        .find(|p| p.extension().is_some_and(|x| x == "mzML"))
        .unwrap_or_else(|| panic!("no mzML in {written:?}"));
    let mzml = std::fs::read_to_string(mzml).unwrap();
    assert!(mzml.contains("<spectrum "), "{mzml}");
    let out = rawbridge(&s.0, &["info", "tiny.mz5"]);
    assert_ok(&out, "info");
}

/// An HDF5 signature with nothing behind it: an error, not a panic.
#[test]
fn broken_hdf5_input_is_an_error() {
    let s = Scratch::new("broken");
    let mut bytes = vec![0x89, b'H', b'D', b'F', b'\r', b'\n', 0x1a, b'\n'];
    bytes.resize(512, 0);
    bytes.extend_from_slice(b"mzML");
    bytes.resize(4096, 0);
    std::fs::write(s.0.join("x.mzMLb"), &bytes).unwrap();
    for args in [
        &["convert", "x.mzMLb", "-o", "out"][..],
        &["info", "x.mzMLb"],
    ] {
        let out = rawbridge(&s.0, args);
        assert!(!out.status.success(), "{args:?}: {}", console(&out));
        assert!(
            !console(&out).contains("panicked"),
            "{args:?}: {}",
            console(&out)
        );
    }
}
