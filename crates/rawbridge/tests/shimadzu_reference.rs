// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each .lcd in Reader_Shimadzu_Test.data with
// a series of Reader::Config settings and diffs the result against the reference mzML files
// beside it. The Q-TOF cases are reproduced here; the triple-quadrupole SRM file's
// chromatograms are checked in shimadzu_round2.rs, and srmAsSpectra must fail closed
// (docs/differences/reader-shimadzu.md). A missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::shimadzu::{ReaderShimadzu, SpectrumListShimadzu};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn data() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Test.data",
    )
}

const QTOF: &str = "10nmol_Negative_MS_ID_ON_055";
const SRM: &str = "20140312_六mix_column_1 (scheduled) 一个试";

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

fn read(name: &str, cfg: &ReaderConfig) -> MSData {
    ReaderShimadzu
        .read(
            data().join(format!("{name}.lcd")).to_str().unwrap(),
            &[],
            0,
            cfg,
        )
        .expect("read .lcd")
}

fn assert_spectra_equal(a: &dyn SpectrumList, b: &dyn SpectrumList, what: &str) {
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{what}: {} spectra differ, first ours={:?} reference={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );
}

fn assert_chromatograms_equal(a: &dyn ChromatogramList, b: &dyn ChromatogramList, what: &str) {
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{what}: chromatograms differ: ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}

/// Default config: profile spectra and the TIC.
#[test]
fn qtof_profile() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!("{QTOF}.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    assert_spectra_equal(
        ours.run.spectrum_list_ptr.as_deref().unwrap(),
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
        "profile",
    );
    assert_chromatograms_equal(
        ours.run.chromatogram_list_ptr.as_deref().unwrap(),
        theirs.run.chromatogram_list_ptr.as_deref().unwrap(),
        "profile",
    );

    // file-level metadata the spectrum diff does not cover
    assert_eq!(ours.id, QTOF);
    assert_eq!(ours.run.id, QTOF);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    let (sa, sb) = (
        &ours.file_description.source_file_ptrs[0],
        &theirs.file_description.source_file_ptrs[0],
    );
    assert_eq!((&sa.id, &sa.name), (&sb.id, &sb.name));
    assert_eq!(sa.cv_params[..2], sb.cv_params[..2]); // nativeID format, file format (then SHA-1)
    assert_eq!(ours.software_ptrs.len(), theirs.software_ptrs.len());
    assert_eq!(ours.software_ptrs[0].id, theirs.software_ptrs[0].id);
    assert_eq!(
        ours.software_ptrs[0].version,
        theirs.software_ptrs[0].version
    );
    assert_eq!(
        ours.software_ptrs[0].cv_params,
        theirs.software_ptrs[0].cv_params
    );
    let (ia, ib) = (
        &ours.instrument_configuration_ptrs[0],
        &theirs.instrument_configuration_ptrs[0],
    );
    assert_eq!(ia.id, ib.id);
    assert_eq!(ia.cv_params, ib.cv_params);
    assert_eq!(ia.component_list.len(), ib.component_list.len());
    for (ca, cb) in ia.component_list.iter().zip(ib.component_list.iter()) {
        assert_eq!((ca.type_, ca.order), (cb.type_, cb.order));
        assert_eq!(ca.cv_params, cb.cv_params);
    }
}

/// pwiz `config.peakPicking = true`: vendor centroiding through `SpectrumList_PeakPicker`.
#[test]
fn qtof_vendor_centroid() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!("{QTOF}-centroid.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let sl = sl.as_any().downcast_ref::<SpectrumListShimadzu>().unwrap();
    let centroided = SpectrumListSimple {
        spectra: (0..sl.size())
            .map(|i| {
                // SpectrumList_PeakPicker removes the profile term the reader leaves for it
                let mut s = (*sl
                    .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                    .unwrap())
                .clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                Arc::new(s)
            })
            .collect(),
        dp: None,
    };
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    assert_spectra_equal(
        &centroided,
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
        "centroid",
    );
}

/// The pwiz test's commented-out globalChromatogramsAreMs1Only case has a reference file
/// written by pwiz 3.0.25282 whose TIC time axis is in minutes with 0.02 per 200 ms scan, unlike
/// the default TIC. The option is not reachable from msconvert, so the oracle cannot show the
/// ed8dc8a behaviour: it must fail closed. The intensities do match the default TIC.
#[test]
fn qtof_global_chromatograms_are_ms1_only_fails_closed() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!(
        "{QTOF}-centroid-globalChromatogramsAreMs1Only.mzML"
    ));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..Default::default()
    };
    let e = ReaderShimadzu
        .read(lcd.to_str().unwrap(), &[], 0, &cfg)
        .unwrap_err();
    assert!(
        e.to_string().contains("globalChromatogramsAreMs1Only"),
        "{e}"
    );

    let ours = read(QTOF, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let a = ours
        .run
        .chromatogram_list_ptr
        .as_ref()
        .unwrap()
        .chromatogram(0, true)
        .unwrap();
    let b = theirs
        .run
        .chromatogram_list_ptr
        .as_ref()
        .unwrap()
        .chromatogram(0, true)
        .unwrap();
    assert_eq!(
        a.get_intensity_array().unwrap().data,
        b.get_intensity_array().unwrap().data
    );
}

/// The triple-quadrupole SRM file: its chromatograms are read (compared with the reference in
/// `shimadzu_round2.rs`); SRM spectra (srmAsSpectra) are not verified and must be refused.
#[test]
fn srm_as_spectra_fails_closed() {
    let lcd = data().join(format!("{SRM}.lcd"));
    if !present(&[&lcd]) {
        return;
    }
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let e = ReaderShimadzu
        .read(lcd.to_str().unwrap(), &[], 0, &cfg)
        .unwrap_err();
    let msg = e.to_string();
    assert!(
        matches!(e, rawbridge_msdata::io::Error::Unsupported(_)),
        "{msg}"
    );
    assert!(msg.contains("srmAsSpectra"), "{msg}");
    let ours = read(SRM, &ReaderConfig::default());
    assert_eq!(ours.run.chromatogram_list_ptr.unwrap().size(), 144);
}

/// Spectrum identity, `find` and detail levels.
#[test]
fn qtof_index_and_detail_levels() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    if !present(&[&lcd]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(sl.size(), 150);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=1");
    assert_eq!(sl.find("scan=150"), 149);
    assert_eq!(sl.find("scan=151"), 150);
    let s = sl.spectrum(0, false).unwrap();
    assert!(s.binary_data_array_ptrs.is_empty());
    assert_eq!(s.default_array_length, 339);
    let s = sl
        .spectrum_with_detail(0, DetailLevel::FastMetadata)
        .unwrap();
    assert!(!s.has_cv_param(MS_base_peak_intensity));
    assert!(sl.spectrum(150, true).is_err());
    let cl = ours.run.chromatogram_list_ptr.as_ref().unwrap();
    assert_eq!(cl.size(), 1);
    assert_eq!(cl.find("TIC"), 0);
    assert_eq!(cl.chromatogram(0, false).unwrap().default_array_length, 150);
}

/// The oracle's `--filter "peakPicking vendor msLevel=1-"` conversion (64-bit arrays), if the
/// parity harness has cached one: vendor-centroided spectra diffed in full against it. The
/// cell is not in the committed manifest (msconvert-rs has no vendor peak picking wired yet);
/// see docs/differences/reader-shimadzu.md for how it was produced.
#[test]
fn qtof_vendor_centroid_oracle() {
    const INPUT_SHA256: &str = "b56d14a031b531da3166685cdf4ebbc5738b45c2014e9da87f60c58717097ee2";
    let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/oracle")
        .join(INPUT_SHA256);
    let Some(out) = std::fs::read_dir(&dir).ok().and_then(|entries| {
        entries.flatten().map(|e| e.path()).find(|p| {
            std::fs::read_to_string(p.join("meta.json"))
                .is_ok_and(|m| m.contains("\"pwiz-shimadzu-qtof-neg::peakpick-vendor\""))
        })
    }) else {
        require_fixtures::skip(format!(
            "no cached peakpick-vendor oracle output under {dir:?}"
        ));
        return;
    };
    let reference = out.join(format!("out/{QTOF}.mzML"));
    let lcd = data().join(format!("{QTOF}.lcd"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let sl = sl.as_any().downcast_ref::<SpectrumListShimadzu>().unwrap();
    let centroided = SpectrumListSimple {
        spectra: (0..sl.size())
            .map(|i| {
                let mut s = (*sl
                    .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                    .unwrap())
                .clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                Arc::new(s)
            })
            .collect(),
        dp: None,
    };
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let theirs_sl = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_spectra_equal(&centroided, theirs_sl.as_ref(), "centroid vs oracle");
    // bit-identical m/z and intensities (the oracle writes 64-bit m/z)
    for i in 0..sl.size() {
        let a = centroided.spectrum(i, true).unwrap();
        let b = theirs_sl.spectrum(i, true).unwrap();
        assert_eq!(
            a.get_mz_array().unwrap().data,
            b.get_mz_array().unwrap().data
        );
        assert_eq!(
            a.get_intensity_array().unwrap().data,
            b.get_intensity_array().unwrap().data
        );
    }
}
