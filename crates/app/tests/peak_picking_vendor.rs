//! `peakPicking vendor`, the most common msconvert invocation, is accepted but runs the default
//! open picker: rawbridge has no vendor peak picking. The conversion succeeds, prints one
//! warning naming the picker used, writes the same peaks as that picker, and records that
//! picker (not a vendor) in the processing method.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The default open picker: its `peakPicking` spelling and its processing method name.
const DEFAULT_FILTER: &str = "peakPicking true 1-";
const DEFAULT_NAME: &str = "local maximum peak picker";

fn input() -> PathBuf {
    // One component at a time: on Windows a `/` inside the path stops msconvert's file
    // pattern matching from finding the input.
    [
        "tests",
        "data",
        "mini-parity",
        "inputs",
        "DDA_IsolationWindow.mzML",
    ]
    .iter()
    .fold(PathBuf::from(env!("CARGO_MANIFEST_DIR")), |p, c| p.join(c))
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("rb-pp-vendor-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

fn convert(dir: &Path, filter: &str, format: &str) -> (Output, Vec<u8>) {
    let out = dir.join(format!("out-{}", filter.replace(' ', "_")));
    let output = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(input())
        .arg("-o")
        .arg(&out)
        .args(["--filter", filter, format])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{filter} {format}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let file = std::fs::read_dir(&out)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    (output, std::fs::read(file).unwrap())
}

#[test]
fn vendor_runs_the_default_open_picker_with_one_warning() {
    let s = scratch("mgf");
    let (vendor, vendor_peaks) = convert(&s.0, "peakPicking vendor msLevel=1-", "--mgf");
    let stderr = String::from_utf8_lossy(&vendor.stderr);
    let warning =
        format!("no stored vendor centroids available to this filter; using {DEFAULT_NAME}");
    assert_eq!(stderr.matches(&warning).count(), 1, "stderr: {stderr}");
    assert!(!stderr.contains("vendor centroiding"), "stderr: {stderr}");

    let (_, open_peaks) = convert(&s.0, DEFAULT_FILTER, "--mgf");
    assert!(!open_peaks.is_empty());
    assert_eq!(
        vendor_peaks, open_peaks,
        "vendor and {DEFAULT_FILTER} peaks differ"
    );
}

#[test]
fn vendor_records_the_open_picker_in_the_processing_method() {
    let s = scratch("mzml");
    let (_, mzml) = convert(&s.0, "peakPicking vendor msLevel=1-", "--mzML");
    let mzml = String::from_utf8(mzml).unwrap();
    assert!(mzml.contains(&format!("name=\"{DEFAULT_NAME}\"")), "{mzml}");
    assert!(!mzml.contains("Xcalibur peak picking"));
    assert!(!mzml.contains("MassLynx peak picking"));
}
