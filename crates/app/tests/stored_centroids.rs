//! `peakPicking vendor` on vendor files: the centroids the file stores are written under the
//! vendor's processing method name; without stored centroids the open picker runs, with a warning
//! and under its own name. `peakPicking true` always runs the open picker. The peaks themselves
//! are compared with pwiz by the parity cells `peakPicking-vendor*` (parity/fixtures.toml) and by
//! the reader tests in crates/rawbridge/tests.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::{Path, PathBuf};
use std::process::Command;

const OPEN: &str = "local maximum peak picker";
const NO_CENTROIDS: &str =
    "no stored vendor centroids available to this filter; using local maximum peak picker";
const MIXED: &str = "some spectra have no stored vendor centroids";

fn fixture(vendor: &str, name: &str) -> Option<PathBuf> {
    let cache =
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache/msconvert-rs");
    let dir = format!("Reader_{vendor}_Test.data");
    let found = [
        cache
            .join("pwiz/pwiz/data/vendor_readers")
            .join(vendor)
            .join(&dir),
        cache.join("fixtures").join(&dir),
    ]
    .into_iter()
    .map(|d| d.join(name))
    .find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(format!("{vendor} {name}"));
    }
    found
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Converts `input` with `filter`; returns the mzML text and stderr.
fn convert(input: &Path, filter: &str) -> (String, String) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = Scratch(std::env::temp_dir().join(format!(
        "rb-stored-centroids-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )));
    let output = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(input)
        .arg("-o")
        .arg(&dir.0)
        .args(["--filter", filter, "--mzML"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{input:?} {filter}: {stderr}");
    let file = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap();
    (std::fs::read_to_string(file.path()).unwrap(), stderr)
}

/// The names in the peak picking processing method.
fn picker_names(mzml: &str) -> Vec<&'static str> {
    let method = mzml
        .split("<processingMethod")
        .find(|m| m.contains("MS:1000035"))
        .expect("peak picking method");
    let method = method.split("</processingMethod>").next().unwrap();
    [
        "Thermo/Xcalibur peak picking",
        "Bruker/Agilent/CompassXtract peak picking",
        "Shimadzu peak picking",
        "Agilent/MassHunter peak picking",
        OPEN,
    ]
    .into_iter()
    .filter(|n| method.contains(&format!("name=\"{n}\"")))
    .collect()
}

fn marks(mzml: &str) -> usize {
    mzml.matches("name=\"peak picker\" value=").count()
}

#[test]
fn stored_centroids_are_named_after_the_vendor() {
    for (vendor, name, method) in [
        ("Thermo", "BSA-FT-HCD.raw", "Thermo/Xcalibur peak picking"),
        ("Thermo", "FT-HCD-MSX.raw", "Thermo/Xcalibur peak picking"),
        (
            "Bruker",
            "timsTOF_autoMSMS_Urine_50s_neg.d",
            "Bruker/Agilent/CompassXtract peak picking",
        ),
        (
            "Shimadzu",
            "10nmol_Negative_MS_ID_ON_055.lcd",
            "Shimadzu peak picking",
        ),
    ] {
        let Some(path) = fixture(vendor, name) else {
            continue;
        };
        let (mzml, stderr) = convert(&path, "peakPicking vendor msLevel=1-");
        assert_eq!(picker_names(&mzml), [method], "{name}");
        assert!(!stderr.contains(NO_CENTROIDS), "{name}: {stderr}");
        assert!(!stderr.contains(MIXED), "{name}: {stderr}");
        assert!(
            !mzml.contains("MS:1000128"),
            "{name}: profile spectrum left"
        );
        assert_eq!(marks(&mzml), 0, "{name}");

        // `true` stays on the open picker (decision of 2026-12-21)
        let (mzml, _) = convert(&path, "peakPicking true 1-");
        assert_eq!(picker_names(&mzml), [OPEN], "{name}");
    }
}

/// LTQ Velos: ion-trap profile scans, which store no centroids.
#[test]
fn ion_trap_profiles_run_the_open_picker_under_its_own_name() {
    let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.raw") else {
        return;
    };
    let (vendor, stderr) = convert(&path, "peakPicking vendor msLevel=1-");
    let (open, _) = convert(&path, "peakPicking true 1-");
    let names = picker_names(&vendor);
    assert!(names.contains(&OPEN), "{names:?}");
    if names.len() == 1 {
        assert_eq!(stderr.matches(NO_CENTROIDS).count(), 1, "{stderr}");
        assert_eq!(marks(&vendor), 0);
        assert_eq!(vendor, open);
    } else {
        assert_eq!(stderr.matches(MIXED).count(), 1, "{stderr}");
        assert!(marks(&vendor) > 0);
        eprintln!("{names:?}: {} open-picked spectra", marks(&vendor));
    }
    assert!(!vendor.contains("MS:1000128"), "profile spectrum left");
}
