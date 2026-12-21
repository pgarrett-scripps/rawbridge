// Ported from ProteoWizard pwiz/data/vendor_readers/ABI/Reader_ABI_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each corpus .wiff with a series of
// Reader::Config settings and diffs the result against the reference mzML files beside it; the
// cases below are those for .wiff inputs (the .wiff2 cases are refused, see
// docs/differences/reader-sciex.md). The references were written by an older pwiz (3.0.22236), so
// software and CV versions are ignored. Data come from the pwiz checkout under ~/.cache/msconvert-rs;
// a missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::sciex::{ReaderABI, ReaderABIWiff2};
use rawbridge_msdata::io::{Error, Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/ABI/Reader_ABI_Test.data")
}

fn present(paths: &[&Path]) -> bool {
    let ok = paths.iter().all(|p| p.exists());
    if !ok {
        require_fixtures::skip(format!("missing {paths:?}"));
    }
    ok
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

/// Our run `run` of `wiff` against `reference`: chromatograms, and the first `spectra` spectra
/// (pwiz `indexRange`), or all when `None`.
fn assert_matches(
    wiff: &Path,
    reference: &Path,
    run: usize,
    cfg: &ReaderConfig,
    spectra: Option<usize>,
) {
    if !present(&[wiff, reference]) {
        return;
    }
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], run, cfg)
        .expect("read .wiff");
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read reference");
    assert_eq!(ours.run.id, theirs.run.id);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.instrument_configuration_ptrs[0].params.cv_params,
        theirs.instrument_configuration_ptrs[0].params.cv_params
    );

    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{}: chromatograms differ, first ours={:?} reference={:?}",
        reference.display(),
        ab.chromatograms.first().map(|c| c.id().to_string()),
        ba.chromatograms.first().map(|c| c.id().to_string()),
    );

    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let n = spectra.map_or(a.size(), |n| n.min(a.size()));
    let mut subset = SpectrumListSimple::default();
    for i in 0..n {
        subset.spectra.push(a.spectrum(i, true).unwrap());
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&subset, b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} spectra differ, first ours={:?} reference={:?}",
        reference.display(),
        ab.spectra.len(),
        ab.spectra.first().map(|s| s.id().to_string()),
        ba.spectra.first().map(|s| s.id().to_string()),
    );
}

#[test]
fn enolase_every_sample() {
    let wiff = data().join("Enolase_repeats_AQv1.4.2.wiff");
    if !present(&[&wiff]) {
        return;
    }
    let path = wiff.to_str().unwrap();
    assert_eq!(ReaderABI.run_count(path, &[]).unwrap(), 10);
    let ids = ReaderABI.read_ids(path, &[]).unwrap();
    assert_eq!(ids[0], "20070918_En_01");
    for run in 0..10 {
        let reference = data().join(format!(
            "Enolase_repeats_AQv1.4.2-20070918_en_{:02}.mzML",
            run + 1
        ));
        assert_matches(&wiff, &reference, run, &ReaderConfig::default(), None);
    }
}

/// pwiz: srmAsSpectra, runIndex 3, indexRange 0-100.
#[test]
fn enolase_srm_as_spectra() {
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    assert_matches(
        &data().join("Enolase_repeats_AQv1.4.2.wiff"),
        &data().join("Enolase_repeats_AQv1.4.2-20070918_En_04-srmSpectra.mzML"),
        3,
        &cfg,
        Some(101),
    );
}

#[test]
fn pressure_trace() {
    assert_matches(
        &data().join("PressureTrace1.wiff"),
        &data().join("PressureTrace1-6500SysSuit1269.mzML"),
        0,
        &ReaderConfig::default(),
        None,
    );
}

/// pwiz: globalChromatogramsAreMs1Only, indexRange 0-0 (no spectra in this MRM file).
#[test]
fn pressure_trace_global_chromatograms_are_ms1_only() {
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..Default::default()
    };
    assert_matches(
        &data().join("PressureTrace1.wiff"),
        &data().join("PressureTrace1-6500SysSuit1269-globalChromatogramsAreMs1Only.mzML"),
        0,
        &cfg,
        Some(1),
    );
}

/// The pwiz test's .wiff2 cases (swath.api.wiff2 with peakPicking, 7600ZenoTOFMSMS_EAD_TestData
/// .wiff2) cannot be reproduced: WIFF2 is encrypted and is refused.
#[test]
fn wiff2_cases_fail_closed() {
    for name in ["swath.api.wiff2", "7600ZenoTOFMSMS_EAD_TestData.wiff2"] {
        let p = data().join(name);
        let path = p.to_str().unwrap();
        assert_eq!(ReaderABI.identify(path, &[]), None);
        assert_eq!(ReaderABIWiff2.identify(path, &[]), Some("Sciex WIFF2"));
        let e = ReaderABIWiff2
            .read(path, &[], 0, &ReaderConfig::default())
            .unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
    }
}

/// Vendor centroiding of SRM spectra is unverified and fails closed.
#[test]
fn vendor_centroiding_fails_closed() {
    let wiff = data().join("PressureTrace1.wiff");
    if !present(&[&wiff]) {
        return;
    }
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let msd = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let abi = sl
        .downcast_ref::<rawbridge::adapters::sciex::SpectrumListABI>()
        .unwrap();
    assert!(
        abi.spectrum_centroided(0, DetailLevel::FullData, &|_| true)
            .is_err()
    );
    assert!(
        abi.spectrum_centroided(0, DetailLevel::FullData, &|_| false)
            .is_ok()
    );
}

/// The case-mismatched .wiff.scan (pwiz name `..._AQv1.4.2.wiff.scan`, file
/// `..._aqv1.4.2.wiff.scan`) gets its SHA-1 from the reader.
#[test]
fn case_mismatched_scan_file_is_hashed() {
    let wiff = data().join("Enolase_repeats_AQv1.4.2.wiff");
    if !present(&[&wiff]) {
        return;
    }
    let msd = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let scan = &msd.file_description.source_file_ptrs[1];
    assert_eq!(scan.name, "Enolase_repeats_AQv1.4.2.wiff.scan");
    assert_eq!(
        scan.params.cv_param(MS_SHA_1).value,
        "137217b608b6eb20cd6e0b06027874a2652ca3f3"
    );
}
