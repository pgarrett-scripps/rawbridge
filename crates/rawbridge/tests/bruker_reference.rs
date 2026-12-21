// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/Reader_Bruker_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each corpus .d with a series of Reader::Config
// settings and diffs the result against the reference mzML files beside it; the cases below are
// those whose reference this reader can reproduce (see docs/differences/reader-bruker.md for
// the rest). Data come from the pwiz checkout and the extracted corpus tarball under
// ~/.cache/msconvert-rs; a missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::bruker::{ReaderBruker, SpectrumListBruker};
use rawbridge_msdata::io::{Reader, ReaderConfig};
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

/// The pwiz test's base config: sortAndJitter on, then peakPicking (vendor centroiding) for the
/// TDF/TSF cases, which for TDF data is the data as stored.
fn config() -> ReaderConfig {
    ReaderConfig::default()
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

fn assert_spectra_match(d: &Path, reference: &Path, cfg: &ReaderConfig) {
    if !present(&[d, reference]) {
        return;
    }
    let ours = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, cfg)
        .expect("read .d");
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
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
fn pasef_ms2_only() {
    let mut cfg = config();
    cfg.prefer_only_ms_level = 2;
    assert_spectra_match(
        &tarball_data().join("Hela_QC_PASEF_Slot1-first-6-frames.d"),
        &pwiz_data().join("Hela_QC_PASEF_Slot1-first-6-frames-ms2-centroid.mzML"),
        &cfg,
    );
}

#[test]
fn pasef_ms2_without_msms_without_precursor() {
    let mut cfg = config();
    cfg.prefer_only_ms_level = 2;
    cfg.allow_ms_ms_without_precursor = false;
    assert_spectra_match(
        &tarball_data().join("Hela_QC_PASEF_Slot1-first-6-frames.d"),
        &pwiz_data()
            .join("Hela_QC_PASEF_Slot1-first-6-frames-ms2-noMsMsWithoutPrecursor-centroid.mzML"),
        &cfg,
    );
}

#[test]
fn prm_ms2_only() {
    let mut cfg = config();
    cfg.prefer_only_ms_level = 2;
    assert_spectra_match(
        &tarball_data().join("ThyroglobMRM000003.d"),
        &pwiz_data().join("ThyroglobMRM000003-ms2-centroid.mzML"),
        &cfg,
    );
}

/// pwiz's `-combineIMS` references are written with the test's base config, sortAndJitter on:
/// each combined spectrum is sorted by m/z (with its intensities and 1/K0 values) and equal m/z
/// values from different scans are spread by 1e-8 steps (`TimsSpectrum::getCombinedSpectrumData`).
/// Arrays must match exactly; the text of the `ion mobility lower/upper limit` userParams may
/// differ from the SDK's 1/K0 in the last bits (docs/differences/reader-bruker.md).
fn assert_combined_sort_and_jitter(name: &str, level: i32, suffix: &str) {
    let mut cfg = config();
    cfg.combine_ion_mobility_spectra = true;
    cfg.sort_and_jitter = true;
    cfg.prefer_only_ms_level = level;
    let d = tarball_data().join(format!("{name}.d"));
    let reference = pwiz_data().join(format!("{name}-combineIMS{suffix}-centroid.mzML"));
    if !present(&[&d, &reference]) {
        return;
    }
    let ours = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .expect("read .d");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(a.size(), b.size(), "{}", reference.display());
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert_eq!(ab.spectra.len(), ba.spectra.len());
    for (x, y) in ab.spectra.iter().zip(&ba.spectra) {
        assert!(
            last_bits_only(x, y),
            "{}: {} differs beyond the last bits of 1/K0 text: ours={x:?} reference={y:?}",
            reference.display(),
            x.id()
        );
    }
}

/// True if two diff residues hold no binary arrays and are equal except for numbers that
/// agree to 1e-14 relative.
fn last_bits_only(x: &SpectrumPtr, y: &SpectrumPtr) -> bool {
    if !x.binary_data_array_ptrs.is_empty() || !y.binary_data_array_ptrs.is_empty() {
        return false;
    }
    let split = |s: &SpectrumPtr| -> Vec<String> {
        format!("{s:?}")
            .split([',', ' ', '"', '{', '}'])
            .map(str::to_owned)
            .collect()
    };
    let (a, b) = (split(x), split(y));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(u, v)| {
            u == v
                || matches!((u.parse::<f64>(), v.parse::<f64>()),
                    (Ok(p), Ok(q)) if (p - q).abs() <= 1e-14 * q.abs())
        })
}

#[test]
fn pasef_combined_sort_and_jitter() {
    for (level, suffix) in [(0, ""), (1, "-ms1"), (2, "-ms2")] {
        assert_combined_sort_and_jitter("Hela_QC_PASEF_Slot1-first-6-frames", level, suffix);
    }
}

#[test]
fn prm_combined_sort_and_jitter() {
    for (level, suffix) in [(0, ""), (1, "-ms1"), (2, "-ms2")] {
        assert_combined_sort_and_jitter("ThyroglobMRM000003", level, suffix);
    }
}

#[test]
fn global_chromatograms_are_ms1_only() {
    let d = tarball_data().join("Hela_QC_PASEF_Slot1-first-6-frames.d");
    let reference =
        pwiz_data().join("Hela_QC_PASEF_Slot1-first-6-frames-globalChromatogramsAreMs1Only.mzML");
    if !present(&[&d, &reference]) {
        return;
    }
    let mut cfg = config();
    cfg.global_chromatograms_are_ms1_only = true;
    let ours = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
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
}

/// The pwiz corpus copy of this acquisition has a truncated analysis.tdf_bin: frame 6 (MS1,
/// Frames.NumScans 100) extends past the end of the file, but its first 312 LZF scans are whole.
/// The SDK reports the first 100 scans (1391 peaks in the msconvert reference); so does the reader.
#[test]
fn truncated_frame_reads_its_whole_scans() {
    let d = tarball_data().join("Hela_QC_PASEF_Slot1-first-6-frames.d");
    if !present(&[&d]) {
        return;
    }
    let mut cfg = config();
    cfg.prefer_only_ms_level = 1;
    let msd = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(sl.size(), 100);
    let peaks: usize = (0..sl.size())
        .map(|i| sl.spectrum(i, true).unwrap().default_array_length)
        .sum();
    assert_eq!(peaks, 1391);
}

/// TSF profile spectra (pwiz's default for `HasProfileSpectra=1`), diffed in full against the
/// msconvert profile output of the urine and MALDI acquisitions when the parity cache holds it.
#[test]
fn tsf_profile_spectra() {
    let oracle = home().join(".cache/msconvert-rs/oracle");
    for (name, sha, cell) in [
        (
            "timsTOF_autoMSMS_Urine_50s_neg",
            "d521dc4313da18dcc855b97ed69000b609642962152e70166b61ac674e40da2c",
            "638526bf16d5880e",
        ),
        (
            "20percLaser_100fold_1_0_H6_MS",
            "72756c9cfae16e88780472f58f88bce16a44a65c8d020a521789963637acd82b",
            "2f45dcdbb8a4f8b8",
        ),
    ] {
        let d = pwiz_data().join(format!("{name}.d"));
        let reference = oracle.join(sha).join(cell).join(format!("out/{name}.mzML"));
        if !present(&[&d, &reference]) {
            continue;
        }
        let ours = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &config())
            .unwrap();
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
        let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
        let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
        assert_eq!(a.size(), b.size());
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        let cfg = DiffConfig {
            precision: 1e-12,
            ..diff_config()
        };
        diff_spectrum_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &cfg).unwrap();
        assert!(
            ab.spectra.is_empty() && ba.spectra.is_empty(),
            "{name}: {} spectra differ, first ours={:?} reference={:?}",
            ab.spectra.len(),
            ab.spectra.first().map(|s| s.id().to_string()),
            ba.spectra.first().map(|s| s.id().to_string()),
        );
        let s = a.spectrum(0, true).unwrap();
        assert!(s.has_cv_param(MS_profile_spectrum));
    }
}

/// TSF line spectra through the vendor-centroiding entry point, diffed in full (metadata and
/// arrays) against pwiz's `peakPicking vendor` references.
#[test]
fn tsf_line_spectra() {
    for (level, name) in [(1, "ms1"), (2, "ms2")] {
        let d = pwiz_data().join("timsTOF_autoMSMS_Urine_50s_neg.d");
        let reference = pwiz_data().join(format!(
            "timsTOF_autoMSMS_Urine_50s_neg-{name}-centroid.mzML"
        ));
        if !present(&[&d, &reference]) {
            return;
        }
        let mut cfg = config();
        cfg.prefer_only_ms_level = level;
        let ours = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &cfg)
            .unwrap();
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
        let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
        let a = a.as_any().downcast_ref::<SpectrumListBruker>().unwrap();
        let centroided = SpectrumListSimple {
            spectra: (0..a.size())
                .map(|i| {
                    // The reader marks vendor-centroided spectra MS_profile_spectrum for
                    // SpectrumList_PeakPicker, which removes the term (pwiz does the same).
                    let mut s = (*a
                        .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                        .unwrap())
                    .clone();
                    s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                    std::sync::Arc::new(s)
                })
                .collect(),
            dp: None,
        };
        let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        diff_spectrum_list(&centroided, b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
        assert!(
            ab.spectra.is_empty() && ba.spectra.is_empty(),
            "{name}: {} spectra differ, first ours={:?} reference={:?}",
            ab.spectra.len(),
            ab.spectra.first().map(|s| format!("{s:?}")),
            ba.spectra.first().map(|s| format!("{s:?}")),
        );
    }
}

/// Frame 1 of Hela_QC_PASEF has 283 peaks within Frames.NumScans (the LZF header describes
/// 6858 over more scans). Per-scan spectra must total 283, and the combined spectra of frame 1
/// must hold exactly the per-scan peaks of their windows.
#[test]
fn frame_peaks_cut_at_num_scans() {
    let d = tarball_data().join("Hela_QC_PASEF_Slot1-first-6-frames.d");
    if !present(&[&d]) {
        return;
    }
    let mut cfg = config();
    cfg.prefer_only_ms_level = 2;
    let per_scan = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
    let sl = per_scan.run.spectrum_list_ptr.as_ref().unwrap();
    let mut by_scan = std::collections::HashMap::new();
    for i in 0..sl.size() {
        let s = sl.spectrum(i, true).unwrap();
        let id = s.id().to_string();
        if let Some(scan) = id.strip_prefix("frame=1 scan=") {
            by_scan.insert(scan.parse::<u32>().unwrap(), s.default_array_length);
        }
    }
    assert_eq!(by_scan.values().sum::<usize>(), 283);

    cfg.combine_ion_mobility_spectra = true;
    let combined = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
    let sl = combined.run.spectrum_list_ptr.as_ref().unwrap();
    let mut checked = 0;
    for i in 0..sl.size() {
        let s = sl.spectrum(i, true).unwrap();
        let id = s.id().to_string();
        let f: Vec<&str> = id.split(' ').collect();
        if f.get(1) != Some(&"frame=1") {
            continue;
        }
        let start: u32 = f[2].strip_prefix("scanStart=").unwrap().parse().unwrap();
        let end: u32 = f[3].strip_prefix("scanEnd=").unwrap().parse().unwrap();
        let expected: usize = (start..=end).map(|k| by_scan[&k]).sum();
        assert_eq!(s.default_array_length, expected, "{id}");
        checked += 1;
    }
    assert!(checked > 0);
}
