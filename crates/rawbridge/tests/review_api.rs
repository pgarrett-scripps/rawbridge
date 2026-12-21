//! API behaviour the read report and errors promise: SCIEX samples and MRM exclusions are
//! reported, Thermo errors keep their typed cause.
//!
//! SCIEX tests use the pwiz fixture `Enolase_repeats_AQv1.4.2.wiff` (ten samples) under
//! `~/.cache/msconvert-rs` and are skipped with a message when it is missing. Thermo tests use
//! synthetic files.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::PathBuf;

/// The home directory (`HOME`, or `USERPROFILE` on Windows); `None` when neither is set.
#[allow(dead_code)]
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

#[allow(dead_code)]
fn fixture(vendor: &str, name: &str) -> Option<PathBuf> {
    let Some(home) = home() else {
        require_fixtures::skip(format!("fixture {vendor}/{name}: no HOME or USERPROFILE"));
        return None;
    };
    let found = [
        home.join(format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/Reader_{vendor}_Test.data/{name}"
        )),
        home.join(format!(
            ".cache/msconvert-rs/fixtures/Reader_{vendor}_Test.data/{name}"
        )),
    ]
    .into_iter()
    .find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(format!(
            "fixture {vendor}/{name} is not under ~/.cache/msconvert-rs"
        ));
    }
    found
}

#[allow(dead_code)]
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rawbridge-review-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn sciex_sample_setting_parses() {
    let s: rawbridge::Settings = serde_json::from_str(r#"{"sciex": {"sample": 3}}"#).unwrap();
    assert_eq!(s.sciex.sample, 3);
    assert_eq!(rawbridge::Settings::default().sciex.sample, 0);
}

#[cfg(feature = "sciex")]
mod sciex {
    use super::fixture;
    use rawbridge::Settings;

    const ENOLASE: &str = "Enolase_repeats_AQv1.4.2.wiff";

    fn srm_settings(sample: usize) -> Settings {
        let mut s = Settings::default();
        s.sciex.srm_as_spectra = true;
        s.sciex.sample = sample;
        s
    }

    /// Opening one sample of a multi-sample WIFF reports the others as not read.
    #[test]
    fn sciex_other_samples_are_reported() {
        let Some(path) = fixture("ABI", ENOLASE) else {
            return;
        };
        let run = rawbridge::open_with(&path, &srm_settings(0)).unwrap();
        let report = run.read_report();
        let (key, n) = report
            .excluded
            .iter()
            .find(|(k, _)| k.contains("sample"))
            .unwrap_or_else(|| panic!("no sample exclusion in {:?}", report.excluded));
        assert_eq!(*n, 9, "{key}");
        assert!(
            report.notes.iter().any(|n| n.contains("samples")),
            "{:?}",
            report.notes
        );
    }

    /// `sciex.sample` selects the sample.
    #[test]
    fn sciex_sample_selects_the_run() {
        let Some(path) = fixture("ABI", ENOLASE) else {
            return;
        };
        let first = rawbridge::open_with(&path, &srm_settings(0)).unwrap();
        let fourth = rawbridge::open_with(&path, &srm_settings(3)).unwrap();
        assert!(!fourth.is_empty());
        let id = fourth.get(0).unwrap().native_id;
        assert!(id.starts_with("sample=4 "), "{id}");
        assert!(first.get(0).unwrap().native_id.starts_with("sample=1 "));
        assert!(rawbridge::open_with(&path, &srm_settings(10)).is_err());
    }

    /// By default MRM scans are chromatograms; the report says so instead of showing nothing.
    #[test]
    fn sciex_mrm_chromatograms_are_reported_as_excluded() {
        let Some(path) = fixture("ABI", ENOLASE) else {
            return;
        };
        let run = rawbridge::open(&path).unwrap();
        assert!(run.is_empty());
        let report = run.read_report();
        let (key, n) = report
            .excluded
            .iter()
            .find(|(k, _)| k.contains("SRM"))
            .unwrap_or_else(|| panic!("no SRM exclusion in {:?}", report.excluded));
        assert!(*n > 0, "{key}");
        assert!(key.contains("srm_as_spectra"), "{key}");
        // With srm_as_spectra the transitions are spectra and nothing SRM is excluded.
        let run = rawbridge::open_with(&path, &srm_settings(0)).unwrap();
        assert!(!run.read_report().excluded.keys().any(|k| k.contains("SRM")));
    }
}

#[cfg(feature = "thermo")]
mod thermo {
    use super::scratch;
    use rawbridge::{Error, ErrorKind};

    /// The Thermo file header up to and including the version field.
    fn header(version: u32) -> Vec<u8> {
        let mut b = vec![0x01, 0xA1];
        b.extend("Finnigan\0".encode_utf16().flat_map(u16::to_le_bytes));
        b.resize(36, 0);
        b.extend(version.to_le_bytes());
        b
    }

    fn open_err(name: &str, bytes: &[u8]) -> Error {
        let p = scratch(name);
        std::fs::write(&p, bytes).unwrap();
        rawbridge::open(&p).expect_err("a broken Thermo file must not open")
    }

    #[test]
    fn thermo_unsupported_version_keeps_kind_and_source() {
        let mut bytes = header(999);
        bytes.resize(4096, 0);
        let e = open_err("v999.raw", &bytes);
        assert_eq!(e.kind(), ErrorKind::Unsupported, "{e}");
        let source = std::error::Error::source(&e).expect("a source");
        let thermo = source
            .downcast_ref::<rawbridge_thermo::Error>()
            .unwrap_or_else(|| panic!("source is not a rawbridge_thermo::Error: {source}"));
        assert!(
            matches!(
                thermo.root_cause(),
                rawbridge_thermo::Error::UnsupportedVersion(999)
            ),
            "{thermo:?}"
        );
    }

    #[test]
    fn thermo_truncated_file_is_corrupt() {
        let e = open_err("truncated.raw", &header(66));
        assert_eq!(e.kind(), ErrorKind::Corrupt, "{e}");
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn error_kind_of_other_errors() {
        let e = rawbridge::open(scratch("does-not-exist.raw")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Io);
    }
}
