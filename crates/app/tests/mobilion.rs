//! Mobilion `.mbi` through the `rawbridge` binary, which reads it without any extra cargo feature.
//!
//! Data (public; not committed): `$RAWBRIDGE_MOBILION_PUBLIC`, else
//! `~/Data/public/rawbridge/mobilion` (sources in `crates/rawbridge/tests/mobilion_public_data.rs`);
//! a missing file skips its test.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::PathBuf;
use std::process::Command;

/// The mzML `rawbridge convert` writes for `name`.
fn convert(name: &str, args: &[&str]) -> Option<String> {
    let root = std::env::var_os("RAWBRIDGE_MOBILION_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/mobilion")
        });
    let input = root.join(name);
    if !input.exists() {
        require_fixtures::skip(format!("missing {}", input.display()));
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "rawbridge-mobilion-cli-{}-{}",
        std::process::id(),
        args.len()
    ));
    let out = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(&input)
        .args(args)
        .arg("-o")
        .arg(&dir)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let written = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    let mzml = std::fs::read_to_string(written.path()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    Some(mzml)
}

#[test]
fn converts_drift_scans_and_combined_frames() {
    let spectra = |mzml: &str| mzml.matches("<spectrum index=").count();
    if let Some(mzml) = convert("ccs.mbi", &[]) {
        assert_eq!(spectra(&mzml), 11773);
        assert!(mzml.contains("id=\"frame=1 scan=94\""));
    }
    if let Some(mzml) = convert("ccs.mbi", &["--combineIonMobilitySpectra"]) {
        assert_eq!(spectra(&mzml), 15);
        assert_eq!(mzml.matches("name=\"raw ion mobility array\"").count(), 15);
    }
}
