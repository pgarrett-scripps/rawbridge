// SWATH (data-independent TOF) acquisition: T24_WT_1_cj.wiff (ZenoTOF 7600, SCIEX OS 3.0, one
// TOF MS experiment and 65 TOF product-ion windows per cycle). The expected values are those
// of ProteoWizard msconvert 3.0.26121 on the same file (oracle slices `index 0-299` and
// `index 32000-32299`, compared at parity tier A; see docs/differences/reader-sciex.md). The
// file is not in the repository: the test is skipped when it is missing.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::adapters::sciex::ReaderABI;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

/// The home directory (`HOME`, or `USERPROFILE` on Windows); `None` when neither is set.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn swath_file() -> Option<PathBuf> {
    let Some(home) = home() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return None;
    };
    let p = home.join(".cache/msconvert-rs/large/inputs/sciex/T24_WT_1_cj.wiff");
    let scan = p.with_file_name("T24_WT_1_cj.wiff.scan");
    if p.is_file() && scan.is_file() {
        Some(p)
    } else {
        require_fixtures::skip(format!("{} (with .scan) is missing", p.display()));
        None
    }
}

fn cv_value(p: &ParamContainer, cv: CVID) -> Option<f64> {
    p.cv_params
        .iter()
        .find(|c| c.cvid == cv)
        .and_then(|c| c.value.parse().ok())
}

#[test]
fn swath_spectra_match_the_oracle() {
    let Some(wiff) = swath_file() else {
        return;
    };
    let msd = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("a SWATH .wiff is read");
    assert_eq!(msd.run.id, "T24_WT_1_cj");
    assert_eq!(msd.run.start_time_stamp, "2025-07-29T20:06:55Z");
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    // index records holding data
    assert_eq!(sl.size(), 64943);

    // The first listed spectrum: a product-ion window with a single count.
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.id(), "sample=1 period=1 cycle=1 experiment=51");
    assert_eq!(cv_value(&s.params, MS_ms_level), Some(2.0));
    assert!(s.params.has_cv_param(MS_profile_spectrum));
    assert_eq!(s.default_array_length, 1);
    let p = &s.precursors[0];
    assert_eq!(
        cv_value(&p.isolation_window.params, MS_isolation_window_target_m_z),
        Some(657.0)
    );
    assert_eq!(
        cv_value(&p.isolation_window.params, MS_isolation_window_lower_offset),
        Some(3.5)
    );
    assert_eq!(
        cv_value(&p.activation.params, MS_collision_energy),
        Some(31.0)
    );
    let w = &s.scan_list.scans[0].scan_windows[0];
    assert_eq!(cv_value(&w.params, MS_scan_window_lower_limit), Some(140.0));

    // The first TOF MS survey scan.
    let s = sl.spectrum(92, true).unwrap();
    assert_eq!(s.id(), "sample=1 period=1 cycle=141 experiment=1");
    assert_eq!(cv_value(&s.params, MS_ms_level), Some(1.0));
    assert_eq!(s.default_array_length, 4635);
    assert!(s.precursors.is_empty());

    // A product-ion window of the same cycle.
    let s = sl.spectrum(93, true).unwrap();
    assert_eq!(s.default_array_length, 637);

    let cl = msd.run.chromatogram_list_ptr.as_ref().unwrap();
    assert_eq!(cl.size(), 2);
    assert_eq!(
        cl.chromatogram(0, false).unwrap().default_array_length,
        92598
    );
}

#[test]
fn swath_vendor_centroiding_fails_closed() {
    let Some(wiff) = swath_file() else {
        return;
    };
    let msd = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let abi = sl
        .as_any()
        .downcast_ref::<rawbridge::adapters::sciex::SpectrumListABI>();
    if let Some(abi) = abi {
        assert!(
            abi.spectrum_centroided(0, DetailLevel::FullData, &|_| true)
                .is_err()
        );
    }
}
