// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/Reader_Waters_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each corpus .raw with a series of
// Reader::Config settings and diffs the result against the reference mzML files beside it
// (precision 1e-5). The cases below are those this reader reproduces; the others are fail-closed
// checks (docs/differences/reader-waters.md). Data come from the pwiz checkout under
// ~/.cache/msconvert-rs; a missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::waters::{ReaderWaters, SpectrumListWaters};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data")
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
        precision: 1e-5,
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

/// Spectra `range` (all when `None`, pwiz `indexRange`) and all chromatograms of `raw` read
/// with `cfg`, diffed against `reference`.
fn assert_matches(raw: &str, reference: &str, cfg: &ReaderConfig, range: Option<(usize, usize)>) {
    let (d, r) = (data().join(raw), data().join(reference));
    if !present(&[&d, &r]) {
        return;
    }
    let ours = ReaderWaters
        .read(d.to_str().unwrap(), &[], 0, cfg)
        .unwrap_or_else(|e| panic!("{raw}: {e}"));
    let theirs = rawbridge_formats::mzml::read::read_mzml(&r).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let take = |l: &dyn SpectrumList| SpectrumListSimple {
        spectra: match range {
            Some((first, last)) => (first..=last.min(l.size().saturating_sub(1)))
                .map(|i| l.spectrum(i, true).unwrap())
                .collect(),
            None => (0..l.size())
                .map(|i| l.spectrum(i, true).unwrap())
                .collect(),
        },
        dp: None,
    };
    let (sa, sb) = (take(a.as_ref()), take(b.as_ref()));
    if range.is_none() {
        assert_eq!(a.size(), b.size(), "{reference}: spectrum count");
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&sa, &sb, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{reference}: {} spectra differ, first ours={:#?} reference={:#?}",
        ab.spectra.len(),
        ab.spectra.first(),
        ba.spectra.first(),
    );
    let (mut cab, mut cba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut cab,
        &mut cba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        cab.chromatograms.is_empty() && cba.chromatograms.is_empty(),
        "{reference}: chromatograms differ: ours={:#?} reference={:#?}",
        cab.chromatograms.first(),
        cba.chromatograms.first()
    );
}

macro_rules! default_case {
    ($name:ident, $raw:literal, $reference:literal) => {
        #[test]
        fn $name() {
            assert_matches($raw, $reference, &ReaderConfig::default(), None);
        }
    };
}

default_case!(mse_short, "MSe_Short.raw", "MSe_Short.mzML");
default_case!(
    dda_isolation_window,
    "DDA_IsolationWindow.raw",
    "DDA_IsolationWindow.mzML"
);
default_case!(minimal_dda, "Minimal_DDA.raw", "Minimal_DDA.mzML");
default_case!(nfdm_centroid, "091204_NFDM_008.raw", "091204_NFDM_008.mzML");
default_case!(
    lockmass_684,
    "ATEHLSTLSEK_LM_684.3469.raw",
    "ATEHLSTLSEK_LM_684.3469.mzML"
);
default_case!(
    lockmass_785,
    "ATEHLSTLSEK_LM_785.8426.raw",
    "ATEHLSTLSEK_LM_785.8426.mzML"
);
default_case!(
    profile,
    "ATEHLSTLSEK_profile.raw",
    "ATEHLSTLSEK_profile.mzML"
);
default_case!(hdmse, "HDMSe_Short_noLM.raw", "HDMSe_Short_noLM.mzML");
default_case!(hddda, "HDDDA_Short_noLM.raw", "HDDDA_Short_noLM.mzML");
default_case!(hdmrm, "HDMRM_Short_noLM.raw", "HDMRM_Short_noLM.mzML");
default_case!(sonar, "SONAR_Short.raw", "SONAR_Short.mzML");
default_case!(
    mrm_and_daughters,
    "160109_Mix1_calcurve_070.raw",
    "160109_Mix1_calcurve_070.mzML"
);

/// pwiz: analog channels, with indexRange (0, 9).
#[test]
fn analog_channels_and_photodiode_array() {
    assert_matches(
        "QC_LCMS2-2_23_268-1-1.raw",
        "QC_LCMS2-2_23_268-1-1.mzML",
        &ReaderConfig::default(),
        Some((0, 9)),
    );
}

/// pwiz: globalChromatogramsAreMs1Only with indexRange (0, 0).
#[test]
fn global_chromatograms_are_ms1_only() {
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..Default::default()
    };
    for name in ["MSe_Short", "HDMRM_Short_noLM", "HDDDA_Short_noLM"] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-globalChromatogramsAreMs1Only.mzML"),
            &cfg,
            Some((0, 0)),
        );
    }
}

/// pwiz: combineIonMobilitySpectra on the ion-mobility files.
#[test]
fn combine_ion_mobility_spectra() {
    let cfg = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    for name in [
        "HDMSe_Short_noLM",
        "HDDDA_Short_noLM",
        "HDMRM_Short_noLM",
        "SONAR_Short",
    ] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-combineIMS.mzML"),
            &cfg,
            None,
        );
    }
}

/// pwiz: ddaProcessing on ATEHLSTLSEK_LM_684.3469, Minimal_DDA and DDA_IsolationWindow.
#[test]
fn dda_processing() {
    let cfg = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    for name in [
        "ATEHLSTLSEK_LM_684.3469",
        "Minimal_DDA",
        "DDA_IsolationWindow",
    ] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-ddaProcessing.mzML"),
            &cfg,
            None,
        );
    }
}

fn read_err(raw: &str, cfg: &ReaderConfig) -> Option<String> {
    let d = data().join(raw);
    if !present(&[&d]) {
        return None;
    }
    Some(
        ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, cfg)
            .err()
            .unwrap_or_else(|| panic!("{raw} should fail closed"))
            .to_string(),
    )
}

#[test]
fn unsupported_modes_fail_closed() {
    let dda = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    // The SDK DDA processor does not read ion-mobility data (pwiz sets block -1); unverified.
    if let Some(e) = read_err("HDDDA_Short_noLM.raw", &dda) {
        assert!(e.contains("ddaProcessing"), "{e}");
    }
    let bins = ReaderConfig {
        report_sonar_bins: true,
        ..Default::default()
    };
    if let Some(e) = read_err("SONAR_Short.raw", &bins) {
        assert!(e.contains("reportSonarBins"), "{e}");
    }
    let srm = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    if let Some(e) = read_err("160109_Mix1_calcurve_070.raw", &srm) {
        assert!(e.contains("srmAsSpectra"), "{e}");
    }
    // pwiz's only ignoreCalibrationScans reference (HDDDA_Short_noLM, combined and CWT-picked)
    // cannot be compared: CWT on drift-bin spectra fails closed. Dropping the lock mass function
    // is therefore unverified (spectra and chromatograms).
    let calib = ReaderConfig {
        ignore_calibration_scans: true,
        ..Default::default()
    };
    if let Some(e) = read_err("MSe_Short.raw", &calib) {
        assert!(e.contains("ignoreCalibrationScans"), "{e}");
    }
    if let Some(e) = read_err("HDDDA_Short_noLM.raw", &calib) {
        assert!(e.contains("ignoreCalibrationScans"), "{e}");
    }
}

/// peakPicking vendor: profile spectra (including drift bins) fail closed, centroid spectra pass
/// through.
#[test]
fn vendor_centroiding_fails_closed_on_profile_data() {
    for (raw, profile) in [
        ("ATEHLSTLSEK_profile.raw", true),
        ("ATEHLSTLSEK_LM_684.3469.raw", false),
        ("HDMSe_Short_noLM.raw", true),
    ] {
        let d = data().join(raw);
        if !present(&[&d]) {
            continue;
        }
        let msd = ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap();
        let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
        let w = sl.as_any().downcast_ref::<SpectrumListWaters>().unwrap();
        let r = w.spectrum_centroided(0, DetailLevel::FullData, &|_| true);
        assert_eq!(r.is_err(), profile, "{raw}");
    }
}

/// Open peak picking (`peakPicking` in any form) of drift-bin profile spectra fails closed on the
/// msconvert path: their m/z differ from MassLynx by up to 2e-7 relative and the pickers depend
/// on the exact spacing. Non-IMS profile data still picks; the library opt-in still picks.
#[test]
fn open_peak_picking_of_drift_bins_fails_closed() {
    for (raw, refused) in [
        ("HDMSe_Short_noLM.raw", true),
        ("HDDDA_Short_noLM.raw", true),
        ("MSe_Short.raw", false),
    ] {
        let d = data().join(raw);
        if !present(&[&d]) {
            continue;
        }
        for (allow, expect_refused) in [(false, refused), (true, false)] {
            let cfg = ReaderConfig {
                allow_unverified_open_peak_picking: allow,
                ..Default::default()
            };
            for filter in ["peakPicking true 1-", "peakPicking vendor msLevel=1-"] {
                let mut msd = ReaderWaters
                    .read(d.to_str().unwrap(), &[], 0, &cfg)
                    .unwrap_or_else(|e| panic!("{raw}: {e}"));
                let r = rawbridge_filters::wrap(&mut msd, filter);
                match (expect_refused, r) {
                    (true, Err(e)) => assert!(e.to_string().contains("drift-bin"), "{raw}: {e}"),
                    (false, Ok(())) => {}
                    (want, got) => {
                        panic!("{raw} {filter} allow={allow}: refused={want}, got {got:?}")
                    }
                }
            }
        }
    }
}
