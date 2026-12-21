// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/Reader_Bruker_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each corpus source with a series of
// Reader::Config settings and diffs the result against the reference mzML beside it. The BAF
// case is CsI_Pos_0_G1_000003.d (default config); the YEP (Sample_1-A,1_01_985.d) and FID
// ("100 fmol BSA") cases fail closed here (docs/differences/reader-bruker-baf.md). Data come
// from the pwiz checkout and the extracted corpus tarball under ~/.cache/msconvert-rs; a
// missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::bruker_baf::ReaderBrukerBaf;
use rawbridge_msdata::io::{Error, Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}
fn pwiz_data() -> PathBuf {
    home().join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Bruker/Reader_Bruker_Test.data")
}
fn tarball_data() -> PathBuf {
    home().join(".cache/msconvert-rs/fixtures/Reader_Bruker_Test.data")
}
/// msconvert 3.0.26121 output for the default cell of fixture pwiz-bruker-baf-csi (parity
/// oracle cache).
fn oracle_default() -> PathBuf {
    home().join(".cache/msconvert-rs/oracle/ba9f29b111ca9e32441b42e16fcef85054696f9c3ffdf8733af540ade35e72fc/cf0f9798581bc516/out/CsI_Pos_0_G1_000003.mzML")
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

fn csi() -> PathBuf {
    tarball_data().join("CsI_Pos_0_G1_000003.d")
}

fn assert_spectra_match(ours: &MSData, reference: &Path) {
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} spectra differ",
        reference.display(),
        ab.spectra.len(),
    );
}

/// pwiz reference CsI_Pos_0_G1_000003.mzML (written by pwiz 3.0.18138 with the vendor API).
#[test]
fn csi_matches_pwiz_reference() {
    let reference = pwiz_data().join("CsI_Pos_0_G1_000003.mzML");
    let d = csi();
    if !present(&[&d, &reference]) {
        return;
    }
    let ours = ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("read .d");
    assert_spectra_match(&ours, &reference);
}

/// The 3.0.26121 oracle output: spectra and the TIC/BPC chromatograms.
#[test]
fn csi_matches_oracle() {
    let reference = oracle_default();
    let d = csi();
    if !present(&[&d, &reference]) {
        return;
    }
    let ours = ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("read .d");
    assert_spectra_match(&ours, &reference);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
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
        "chromatograms differ: {:?}",
        ab.chromatograms.first().map(|c| c.id().to_string())
    );
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
}

/// Every m/z of the profile within 1e-12 relative of the oracle (the decoder reproduces the
/// vendor FT-ICR calibration to the last bits).
#[test]
fn csi_profile_mz_is_exact() {
    let reference = oracle_default();
    let d = csi();
    if !present(&[&d, &reference]) {
        return;
    }
    let ours = ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let a = ours
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(0, true)
        .unwrap();
    let b = theirs
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .spectrum(0, true)
        .unwrap();
    let (am, bm) = (a.get_mz_array().unwrap(), b.get_mz_array().unwrap());
    assert_eq!(am.data.len(), 433_465);
    assert_eq!(am.data.len(), bm.data.len());
    let worst = am
        .data
        .iter()
        .zip(&bm.data)
        .map(|(x, y)| ((x - y) / y).abs())
        .fold(0.0f64, f64::max);
    assert!(worst < 1e-12, "worst relative m/z difference {worst}");
}

#[test]
fn csi_vendor_centroiding_fails_closed() {
    let d = csi();
    if !present(&[&d]) {
        return;
    }
    let msd = ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let baf = sl
        .as_any()
        .downcast_ref::<rawbridge::adapters::bruker_baf::SpectrumListBrukerBaf>()
        .expect("SpectrumListBrukerBaf");
    let e = baf
        .spectrum_centroided(0, DetailLevel::FullData, &|_| true)
        .unwrap_err();
    assert!(e.to_string().contains("vendor centroiding"), "{e}");
}

#[test]
fn unverified_config_fails_closed() {
    let d = csi();
    if !present(&[&d]) {
        return;
    }
    let cfg = ReaderConfig {
        prefer_only_ms_level: 1,
        ..Default::default()
    };
    let e = ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
}

#[test]
fn yep_and_fid_fail_closed() {
    for p in [
        tarball_data().join("Sample_1-A,1_01_985.d"),
        tarball_data().join("100 fmol BSA"),
    ] {
        if !present(&[&p]) {
            continue;
        }
        let path = p.to_str().unwrap();
        assert!(ReaderBrukerBaf.identify(path, &[]).is_some(), "{path}");
        let e = ReaderBrukerBaf
            .read(path, &[], 0, &ReaderConfig::default())
            .unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
    }
}
