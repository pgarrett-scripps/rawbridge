// Ported from ProteoWizard pwiz/data/vendor_readers/Agilent/Reader_Agilent_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each .d of Reader_Agilent_Test.data and diffs
// the result against the reference mzML beside it; the cases below are those whose reference this
// reader reproduces (the rest are stale or out of scope; see docs/differences/reader-agilent.md).
// Data come from the pwiz checkout and the extracted Reader_Agilent_Test.data.tar.bz2 under
// ~/.cache/msconvert-rs; vendor centroiding is checked against cached oracle output. A missing file
// skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::agilent::{ReaderAgilent, SpectrumListAgilent};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}
fn pwiz_data() -> PathBuf {
    home()
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Agilent/Reader_Agilent_Test.data")
}
fn tarball_data() -> PathBuf {
    home().join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data")
}
const TOF: &str = "TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile";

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

fn read(d: &Path, cfg: &ReaderConfig) -> MSData {
    ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, cfg)
        .expect("read .d")
}

fn assert_spectra_match(ours: &dyn SpectrumList, theirs: &dyn SpectrumList, what: &str) {
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(ours, theirs, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{what}: {} spectra differ, first ours={:?} reference={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );
}

fn assert_chromatograms_match(ours: &MSData, theirs: &MSData, what: &str) {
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
        "{what}: chromatograms differ, first ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}

/// The pwiz test's first pass (default Reader::Config, spectra and chromatograms diffed), against
/// the ed8dc8a oracle's output for the same .d: the reference mzML files in the tarball predate
/// ed8dc8a (no instrument serial number, no TIC ms level array, no neutral-loss spectra, older
/// lowest observed m/z) and are not reproduced.
fn assert_oracle(name: &str, input_sha256: &str, args: &[&str], cfg: &ReaderConfig) {
    let d = tarball_data().join(format!("{name}.d"));
    let Some(oracle) = cached_oracle(input_sha256, args, name) else {
        require_fixtures::skip(format!(
            "no cached oracle output for {name} {args:?} under ~/.cache/msconvert-rs/oracle/{input_sha256}"
        ));
        return;
    };
    if !present(&[&d]) {
        return;
    }
    let ours = read(&d, cfg);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    assert_spectra_match(
        ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        name,
    );
    assert_chromatograms_match(&ours, &theirs, name);
}

const QQQ: [(&str, &str); 6] = [
    (
        "GFb_4Scan_TimeSegs_1530_100ng",
        "896025ce452adaf94e5c756cf07742e4af7e8dd3cd2cf2f89e8a621221c0d363",
    ),
    (
        "MRM Neg C5",
        "095727b2110800ad0b0343c4a9cf71535620c82afc844759793271adcdd30095",
    ),
    (
        "RS080806_APCI_PIscan_CE35",
        "94287c03f8f131dabb7b19d553357139a448ea587a56d7418836df1d4f9dea31",
    ),
    (
        "RS080806_NL_448.2_001",
        "0105903e1f9e0db98beb4dbe0773d8c5523f4db50eb65a280d82499e9cda716a",
    ),
    (
        "RS080906_MMI_PIscan_CE35_250ms",
        "5cece90e04852fee3f419fd81214c22fbe657fcfe110b24fd41efe37af2edc0f",
    ),
    (
        "Thyrxox 5 TS Diff Scan B",
        "754c91494f58976342b65175b50ddee41934dc99f230b94baf964d915d3636ff",
    ),
];

#[test]
fn qqq_default_matches_oracle() {
    for (name, sha) in QQQ {
        assert_oracle(name, sha, &[], &ReaderConfig::default());
    }
}

#[test]
fn qqq_srm_as_spectra_matches_oracle() {
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    for (name, sha) in QQQ {
        // MRM Neg C5.d has zero-intensity one-point spectra (see zero_intensity_mrm_spectrum_fails_closed)
        if name != "MRM Neg C5" {
            assert_oracle(name, sha, &["--srmAsSpectra"], &cfg);
        }
    }
}

/// The pwiz test's globalChromatogramsAreMs1Only pass (indexRange 0-0, so only the chromatograms
/// are compared).
#[test]
fn global_chromatograms_are_ms1_only() {
    let name = "GFb_4Scan_TimeSegs_1530_100ng";
    let d = tarball_data().join(format!("{name}.d"));
    let reference = pwiz_data().join(format!(
        "{name}-combineIMS-globalChromatogramsAreMs1Only.mzML"
    ));
    if !present(&[&d, &reference]) {
        return;
    }
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    let ours = read(&d, &cfg);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read reference");
    assert_chromatograms_match(&ours, &theirs, name);
}

/// The oracle output of a cell on `input_sha256` with exactly `args`, if cached.
fn cached_oracle(input_sha256: &str, args: &[&str], name: &str) -> Option<PathBuf> {
    let dir = home().join(".cache/msconvert-rs/oracle").join(input_sha256);
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let meta = std::fs::read_to_string(e.path().join("meta.json")).unwrap_or_default();
        let compact: String = meta.split_whitespace().collect();
        let want = format!(
            "\"args\":[{}]",
            args.iter()
                .map(|a| format!("\"{}\"", a.replace(' ', "")))
                .collect::<Vec<_>>()
                .join(",")
        );
        if compact.contains(&want) {
            let out = e.path().join("out").join(format!("{name}.mzML"));
            if out.exists() {
                return Some(out);
            }
        }
    }
    None
}

const TOF_SHA256: &str = "9cef26bc84b77ab2f3b1cfd7eb97740108eafa07de50e593eeba676cb01ff622";

/// TOF centroids through the vendor-centroiding entry point, diffed in full against the oracle's
/// `peakPicking vendor msLevel=1-` output (MSProfile.bin is absent, so MHDAC returns the
/// MSPeak.bin centroids).
#[test]
fn tof_vendor_centroiding_matches_oracle() {
    let d = pwiz_data().join(format!("{TOF}.d"));
    let Some(oracle) = cached_oracle(
        TOF_SHA256,
        &["--filter", "peakPicking vendor msLevel=1-"],
        TOF,
    ) else {
        require_fixtures::skip(format!(
            "no cached oracle output for {TOF} peakPicking vendor under ~/.cache/msconvert-rs/oracle/{TOF_SHA256}"
        ));
        return;
    };
    if !present(&[&d]) {
        return;
    }
    let ours = read(&d, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let a = a.as_any().downcast_ref::<SpectrumListAgilent>().unwrap();
    let centroided = SpectrumListSimple {
        spectra: (0..a.size())
            .map(|i| {
                // SpectrumList_PeakPicker replaces the profile term the reader leaves for it
                let s = a
                    .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                    .unwrap();
                if !s.params.has_cv_param(MS_ms_level) {
                    // DAD spectra have no MS level and pass the peak picker unchanged
                    return s;
                }
                let mut s = (*s).clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                std::sync::Arc::new(s)
            })
            .collect(),
        dp: None,
    };
    assert_spectra_match(
        &centroided,
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        "TOF peakPicking vendor",
    );
}

/// The TOF + DAD fixture against its oracle default output: MS centroids, DAD spectra, TIC and the
/// DAD signal.
#[test]
fn tof_dad_matches_oracle() {
    let d = pwiz_data().join(format!("{TOF}.d"));
    let Some(oracle) = cached_oracle(TOF_SHA256, &[], TOF) else {
        require_fixtures::skip(format!(
            "no cached oracle output for {TOF} under ~/.cache/msconvert-rs/oracle/{TOF_SHA256}"
        ));
        return;
    };
    if !present(&[&d]) {
        return;
    }
    let ours = read(&d, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    assert_spectra_match(
        ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        TOF,
    );
    assert_chromatograms_match(&ours, &theirs, TOF);
}

/// pwiz reads past the end of a one-point MRM spectrum whose intensity is 0 (the lowest observed
/// m/z it writes is undefined); such spectra are read without that value.
#[test]
fn zero_intensity_mrm_spectrum_has_no_lowest_observed_mz() {
    let d = tarball_data().join("MRM Neg C5.d");
    if !present(&[&d]) {
        return;
    }
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let msd = read(&d, &cfg);
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    // scanId=1 has intensity 0, scanId=4 has 4
    for (index, has) in [(0, false), (3, true)] {
        let s = sl.spectrum(index, true).unwrap();
        assert_eq!(s.has_cv_param(MS_lowest_observed_m_z), has, "{index}");
    }
}

/// An MS/MS scan whose `MzOfInterest` is not a positive finite number is refused when the file is
/// opened, as one with 0 is: a NaN passed for a neutral-loss scan, whose spectrum then panicked,
/// and left a product-ion scan without its precursor.
#[test]
fn msms_scan_without_a_finite_mz_of_interest_is_refused() {
    for name in ["RS080806_NL_448.2_001", "RS080806_APCI_PIscan_CE35"] {
        let source = tarball_data().join(format!("{name}.d"));
        if !present(&[&source]) {
            continue;
        }
        let mz = rawbridge_agilent::AgilentDataset::open(&source)
            .unwrap()
            .records()[0]
            .mz_of_interest
            .unwrap();
        let copy = tempfile::tempdir().unwrap();
        let d = copy.path().join(format!("{name}.d"));
        std::fs::create_dir_all(d.join("AcqData")).unwrap();
        for entry in std::fs::read_dir(source.join("AcqData")).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let bytes = std::fs::read(&path).unwrap();
                std::fs::write(d.join("AcqData").join(path.file_name().unwrap()), bytes).unwrap();
            }
        }
        // the copy is read as long as its MzOfInterest is the stored one
        let first = |d: &Path| {
            let msd = ReaderAgilent
                .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
                .map_err(|e| e.to_string())?;
            let spectra = msd.run.spectrum_list_ptr.unwrap();
            spectra.spectrum(0, true).map_err(|e| e.to_string())
        };
        assert_eq!(first(&d).unwrap().precursors.len(), 1, "{name}");
        let scans = d.join("AcqData/MSScan.bin");
        let bytes = std::fs::read(&scans).unwrap();
        let at = bytes
            .windows(8)
            .position(|w| w == mz.to_le_bytes())
            .unwrap();
        for bad in [f64::NAN, -f64::NAN, f64::INFINITY, 0.0] {
            let mut bytes = bytes.clone();
            bytes[at..at + 8].copy_from_slice(&bad.to_le_bytes());
            std::fs::write(&scans, bytes).unwrap();
            let error = first(&d).expect_err(&format!("{name}: {bad} is read"));
            assert!(error.contains("m/z of interest"), "{error}");
        }
    }
}
