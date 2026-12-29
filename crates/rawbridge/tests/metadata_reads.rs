//! A read without peaks gives no peaks, also when peak picking is on.
//!
//! Data: an mzML of rawbridge-cli's tests, and pwiz's Waters test data under
//! `~/.cache/msconvert-rs` (a missing file skips its case).

#![cfg(feature = "mzml")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Run, Settings};
use std::path::{Path, PathBuf};

const MZML: &str = "../app/tests/data/mini-parity/inputs/BSA-FT-HCD.mzML";

fn picking() -> Settings {
    let mut settings = Settings::default();
    settings.peak_picking.enabled = true;
    settings
}

/// Headers, `get_metadata` and the MS1 spectra under `decode_ms1 = false` are metadata only:
/// no peaks, and the read report counts them as such.
fn check(path: &Path) {
    let run: Run = rawbridge::open_with(path, &picking()).unwrap();
    let n = run.len();
    assert!(n > 0);
    // the file has profile spectra the picker centroids
    let picked: Vec<_> = run.spectra().map(Result::unwrap).collect();
    assert!(picked.iter().any(|s| s.centroided && !s.is_empty()));

    let run: Run = rawbridge::open_with(path, &picking()).unwrap();
    let headers: Vec<_> = run.headers().map(Result::unwrap).collect();
    assert_eq!(headers.len(), n);
    for s in &headers {
        assert!(s.metadata_only, "{}", s.native_id);
        assert!(s.is_empty() && s.intensity.is_empty(), "{}", s.native_id);
        assert!(s.ion_mobility.is_none() && s.quadrupole_range.is_none());
    }
    assert!(run.get_metadata(0).unwrap().is_empty());
    let report = run.read_report();
    assert_eq!((report.read, report.metadata_only), (0, n));
    assert_eq!((report.centroided, report.denoised_peaks), (0, 0));

    let mut settings = picking();
    settings.decode_ms1 = false;
    let run: Run = rawbridge::open_with(path, &settings).unwrap();
    for s in run.spectra().map(Result::unwrap) {
        assert_eq!(s.metadata_only, s.ms_level == 1, "{}", s.native_id);
        if s.ms_level == 1 {
            assert!(s.is_empty(), "{}", s.native_id);
        }
    }
}

#[test]
fn mzml_metadata_reads_have_no_peaks_with_peak_picking() {
    check(&Path::new(env!("CARGO_MANIFEST_DIR")).join(MZML));
}

#[cfg(feature = "waters")]
#[test]
fn waters_metadata_reads_have_no_peaks_with_peak_picking() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let path = home.join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data/MSe_Short.raw",
    );
    if !path.exists() {
        require_fixtures::skip(path.display().to_string());
        return;
    }
    check(&path);
}
