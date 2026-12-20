//! Public vendor acquisitions from the ProteoWizard test data, fetched at a pinned revision and
//! checked by SHA-256 (`python3 scripts/fetch_public_fixtures.py`, into `corpus/public`). Run
//! with `BAF_PUBLIC_CORPUS=corpus/public cargo test -p rawbridge-bruker --test baf_public_fixtures -- --ignored`.
//! Expected values are what pwiz msconvert 3.0.18138 (through Bruker's BAF2SQL) wrote in the
//! fixture's own mzML, `CsI_Pos_0_G1_000003.mzML`, from the same archive.
#![cfg(feature = "baf")]

use std::path::PathBuf;

use rawbridge_bruker::baf::BrukerBafReader;

fn corpus() -> PathBuf {
    let dir = std::env::var_os("BAF_PUBLIC_CORPUS")
        .expect("set BAF_PUBLIC_CORPUS (python3 scripts/fetch_public_fixtures.py)");
    let dir = PathBuf::from(dir);
    if dir.is_absolute() {
        dir
    } else {
        // cargo runs tests from the crate directory; the corpus is relative to the workspace.
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir)
    }
}

/// apex-Qe FT-ICR (`CsI_Pos_0_G1_000003.d`): the string table's operator slot has offset 0;
/// the acquisition software, its version, the method and the sample name come after it.
/// msconvert-rs draft openreadout-1.
#[test]
#[ignore = "needs BAF_PUBLIC_CORPUS"]
fn apex_string_table_keeps_slots_after_an_empty_one() {
    let ds = BrukerBafReader
        .open(&corpus().join("CsI_Pos_0_G1_000003.d"))
        .unwrap();
    let info = ds.info().unwrap();
    let instrument = info.spectra[0].instrument.as_ref().unwrap();
    assert_eq!(instrument.model.as_deref(), Some("apex-Qe"));
    assert_eq!(instrument.software.as_deref(), Some("Apex Control"));
    // The mzML's <software id="apexControl" version="...">.
    assert_eq!(
        instrument.software_version.as_deref(),
        Some("ApexControl 3.0.0.alpha.35 (development version, April 18, 2008)")
    );
    let v = ds.vendor_metadata().unwrap();
    let strings = &v["strings"];
    assert_eq!(strings["instrument"], "apex-Qe");
    assert_eq!(strings["acquisition_software"], "Apex Control");
    assert_eq!(strings["method"], "Imaging_lipids_positive SmSpot");
    assert_eq!(strings["sample_name"], "Imaging_Test_2");
    assert_eq!(info.spectra[0].extra["sample_name"], "Imaging_Test_2");
}

/// apex-Qe FT-ICR (`CsI_Pos_0_G1_000003.d`), spectrum 1: no `Mode_ScanBegin`/`Mode_ScanEnd`
/// (the segment has no variable lists); the scan window is the spectrum's `MW_low`/`MW_high`.
/// The mzML has scan window 347.0-2000.0: BAF2SQL reports `MW_low` 346.5081143496826 rounded
/// up; the raw values are returned here. msconvert-rs draft openreadout-2.
#[test]
#[ignore = "needs BAF_PUBLIC_CORPUS"]
fn apex_scan_window_from_mw_low_high() {
    let mut ds = BrukerBafReader
        .open(&corpus().join("CsI_Pos_0_G1_000003.d"))
        .unwrap();
    let s = ds.read_spectrum(0, 0).unwrap();
    assert_eq!(s.scan_window_mz, Some([346.508_114_349_682_6, 2000.0]));
    let [lo, hi] = s.scan_window_mz.unwrap();
    assert_eq!((lo.ceil(), hi), (347.0, 2000.0));
}
