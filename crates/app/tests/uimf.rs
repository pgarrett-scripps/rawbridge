//! UIMF through the `rawbridge` binary, which reads it without any extra cargo feature: the
//! warning about drift times normalised with a pressure in mTorr.
//!
//! Data (public; not committed): `$RAWBRIDGE_UIMF_PUBLIC`, else `~/Data/public/rawbridge/uimf`
//! (sources in `crates/rawbridge/tests/uimf_public_data.rs`); a missing file skips its test.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::PathBuf;
use std::process::Command;

/// Convert `name`; the number of drift time warnings on stderr, and the spectra written.
fn convert(name: &str) -> Option<(usize, usize)> {
    let root = std::env::var_os("RAWBRIDGE_UIMF_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/uimf")
        });
    let input = root.join(name);
    if !input.exists() {
        require_fixtures::skip(format!("missing {}", input.display()));
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "rawbridge-uimf-cli-{}-{}",
        std::process::id(),
        name.len()
    ));
    let out = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(&input)
        .arg("-o")
        .arg(&dir)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let written = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    let mzml = std::fs::read_to_string(written.path()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    Some((
        stderr.matches("not physical drift times").count(),
        mzml.matches("<spectrum index=").count(),
    ))
}

/// `PressureBack` is about 378, which is mTorr: one warning for the file.
#[test]
fn a_pressure_in_mtorr_warns_once() {
    if let Some(got) = convert("BSA_10ugml_CID.UIMF") {
        assert_eq!(got, (1, 547));
    }
}

/// Pressures of about 4 Torr: no warning.
#[test]
fn pressures_in_torr_do_not_warn() {
    if let Some(got) = convert("9pep_mix_1uM_4bit_50_12Dec11_encoded.uimf") {
        assert_eq!(got, (0, 360));
    }
    if let Some(got) = convert("QC_Shew_16_01_Run-3_25Jul16_Oak_16-03-14_Excerpt.uimf") {
        assert_eq!(got, (0, 6172));
    }
}
