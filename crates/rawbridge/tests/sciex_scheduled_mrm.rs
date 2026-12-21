// Scheduled MRM (sMRM) against ProteoWizard msconvert 3.0.26121 on the same file:
// MTBLS6084 `SL_ST_Blank2.wiff` (QTRAP 6500+, Analyst 1.7.2, 165 scheduled transitions with a
// 120 s detection window, one sample; MetaboLights, CC0). The input and the oracle output
// (default conversion) live under ~/Data/public/rawbridge/sciex/MTBLS6084/ and are not in the
// repository; the test is skipped when either is missing.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list};
use rawbridge::adapters::sciex::ReaderABI;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Data/public/rawbridge/sciex/MTBLS6084"))
}

fn inputs() -> Option<(PathBuf, PathBuf)> {
    let Some(d) = dir() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return None;
    };
    let wiff = d.join("SL_ST_Blank2.wiff");
    let oracle = d.join("oracle/default/SL_ST_Blank2.mzML");
    let scan = d.join("SL_ST_Blank2.wiff.scan");
    if wiff.is_file() && scan.is_file() && oracle.is_file() {
        Some((wiff, oracle))
    } else {
        require_fixtures::skip(format!(
            "missing one of {}, {}, {}",
            wiff.display(),
            scan.display(),
            oracle.display()
        ));
        None
    }
}

#[test]
fn scheduled_mrm_chromatograms_match_the_oracle() {
    let Some((wiff, oracle)) = inputs() else {
        return;
    };
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("a scheduled MRM .wiff is read");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    assert_eq!(ours.run.id, theirs.run.id);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.instrument_configuration_ptrs[0].params.cv_params,
        theirs.instrument_configuration_ptrs[0].params.cv_params
    );
    let a = ours.run.chromatogram_list_ptr.as_ref().unwrap();
    let b = theirs.run.chromatogram_list_ptr.as_ref().unwrap();
    // TIC, BPC and 165 SRM chromatograms
    assert_eq!(b.size(), 167);
    let config = DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    };
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &config).unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{} chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.len(),
        ab.chromatograms.first().map(|c| c.id().to_string()),
        ba.chromatograms.first().map(|c| c.id().to_string()),
    );
    assert_eq!(ours.run.spectrum_list_ptr.as_ref().unwrap().size(), 0);
}

#[test]
fn scheduled_mrm_srm_as_spectra_fails_closed() {
    let Some((wiff, _)) = inputs() else {
        return;
    };
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    assert!(
        ReaderABI
            .read(wiff.to_str().unwrap(), &[], 0, &cfg)
            .is_err()
    );
}
