//! UIMF files against pwiz msconvert 3.0.26121 (ed8dc8a, docker + wine, `--64 --zlib`).
//!
//! Data (public; not committed): looked for under `$RAWBRIDGE_UIMF_PUBLIC`, else
//! `~/Data/public/rawbridge/uimf`, with the oracle's output beside each file as
//! `<name>.pwiz-3.0.26121.mzML`; a missing file skips its test.
//! - `BSA_10ugml_CID.UIMF`: pwiz `pwiz/data/vendor_readers/UIMF/Reader_UIMF_Test.data.tar.bz2`
//!   at ed8dc8a (Apache-2.0).
//! - `9pep_mix_...`, `QC_Shew_16_01_...`, `Sarc_MS2_90_...`: `Test_Data/` of
//!   <https://github.com/PNNL-Comp-Mass-Spec/UIMF-Library> at 0ee1ca3 (ECL-2.0).
//! - `derived/BSA_*.UIMF`: written from the first file by `uimf_public/derive.py`.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::uimf::ReaderUimf;
use rawbridge_msdata::io::{Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("RAWBRIDGE_UIMF_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/uimf")
        });
    let path = root.join(name);
    if !path.exists() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    Some(path)
}

fn read(path: &Path) -> Result<MSData> {
    ReaderUimf.read(path.to_str().unwrap(), &[], 0, &ReaderConfig::default())
}

/// Every spectrum, the TIC and the run metadata equal pwiz's, strictly.
fn assert_matches_pwiz(name: &str, spectra: usize) {
    let Some(path) = fixture(name) else { return };
    let reference = path.with_extension("pwiz-3.0.26121.mzML");
    if !reference.exists() {
        require_fixtures::skip(format!("missing {}", reference.display()));
        return;
    }
    let ours = read(&path).unwrap();
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let config = DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        // The references are 64-bit, with 12 digits in the text values.
        precision: 1e-10,
        ..DiffConfig::strict()
    };

    let (a, b) = (
        ours.run.spectrum_list_ptr.as_deref().unwrap(),
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
    );
    assert_eq!((a.size(), b.size()), (spectra, spectra));
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &config).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{} spectra differ, first ours={:?} pwiz={:?}",
        ab.spectra.len(),
        ab.spectra.first(),
        ba.spectra.first(),
    );

    let (a, b) = (
        ours.run.chromatogram_list_ptr.as_deref().unwrap(),
        theirs.run.chromatogram_list_ptr.as_deref().unwrap(),
    );
    assert_eq!((a.size(), b.size()), (1, 1));
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(a, b, &mut ab, &mut ba, &config).unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "TIC differs: ours={:?} pwiz={:?}",
        ab.chromatograms.first(),
        ba.chromatograms.first(),
    );

    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    assert_eq!(ours.run.id, theirs.run.id);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    let ic = |m: &MSData| {
        let ic = &m.instrument_configuration_ptrs[0];
        (ic.id.clone(), ic.cv_params.clone())
    };
    assert_eq!(ic(&ours), ic(&theirs));
    let (a, b) = (
        &ours.file_description.source_file_ptrs[0],
        &theirs.file_description.source_file_ptrs[0],
    );
    assert_eq!((&a.id, &a.name), (&b.id, &b.name));
}

/// Legacy tables, MS1 and MS2 frames, PressureBack.
#[test]
fn bsa_cid() {
    assert_matches_pwiz("BSA_10ugml_CID.UIMF", 547);
}

/// Legacy tables, multiplexed acquisition, RearIonFunnelPressure, negative start time.
#[test]
fn nine_peptide_mix_encoded() {
    assert_matches_pwiz("9pep_mix_1uM_4bit_50_12Dec11_encoded.uimf", 360);
}

/// `Frame_Params` and `Global_Params` tables (2016).
#[test]
fn qc_shew_2016() {
    assert_matches_pwiz(
        "QC_Shew_16_01_Run-3_25Jul16_Oak_16-03-14_Excerpt.uimf",
        6172,
    );
}

/// `Frame_Scans` rows out of order: pwiz reads them by frame and scan.
#[test]
fn derived_shuffled_rows() {
    assert_matches_pwiz("derived/BSA_shuffled.UIMF", 547);
}

/// Calibration and prescan frames.
#[test]
fn derived_frame_types_3_and_4() {
    assert_matches_pwiz("derived/BSA_frametypes.UIMF", 547);
}

/// A bin width other than 1 ns and a TOF correction time.
#[test]
fn derived_bin_width_and_correction_time() {
    assert_matches_pwiz("derived/BSA_binwidth.UIMF", 547);
}

/// Residual mass calibration coefficients, which pwiz does not apply.
#[test]
fn derived_calibration_coefficients() {
    assert_matches_pwiz("derived/BSA_coefficients.UIMF", 547);
}

/// The drift time uses `PressureBack`, else the rear funnel's pressure, else the trap's, else
/// none, frame by frame.
#[test]
fn derived_pressures() {
    assert_matches_pwiz("derived/BSA_pressures.UIMF", 547);
}

/// Scans whose blob has no bytes are empty spectra.
#[test]
fn derived_empty_blobs() {
    assert_matches_pwiz("derived/BSA_emptyblob.UIMF", 547);
}

/// Pressures that would silently give another drift time than msconvert's, or none.
#[test]
fn unclear_pressures_are_refused() {
    for (name, want) in [
        // msconvert divides these by 1000, but not the first frame's.
        ("mtorr", "mTorr"),
        // msconvert fails.
        ("nullpressure", "PressureBack"),
        // msconvert writes negative drift times, and drift times without a pressure.
        ("negativepressure", "PressureBack"),
        ("textpressure", "PressureBack"),
    ] {
        let Some(path) = fixture(&format!("derived/BSA_{name}.UIMF")) else {
            return;
        };
        let error = read(&path).err().map(|e| e.to_string());
        assert!(
            error.as_ref().is_some_and(|e| e.contains(want)),
            "{name}: {error:?}"
        );
    }
}

/// A NULL blob is not an empty spectrum: msconvert fails.
#[test]
fn null_blob_is_refused() {
    let Some(path) = fixture("derived/BSA_nullblob.UIMF") else {
        return;
    };
    let msd = read(&path).unwrap();
    let list = msd.run.spectrum_list_ptr.as_deref().unwrap();
    let failed = (0..list.size()).filter(|&i| list.spectrum(i, true).is_err());
    assert_eq!(failed.count(), 64);
}

/// The start date and the frame count of the run are not needed for the spectra. Both files are
/// made by editing the stored bytes: a 24-hour clock without AM or PM, and one frame number more.
#[test]
fn a_run_with_an_odd_date_or_frame_count_is_read() {
    let Some(path) = fixture("BSA_10ugml_CID.UIMF") else {
        return;
    };
    // DateStarted, then NumFrames (100, one byte) as the record stores them
    let date = b"8/27/2012 2:13:08 PM";
    for (tag, warning) in [
        ("date", "start time left out: DateStarted"),
        ("frames", "the run names 101 frames, but 100 are stored"),
    ] {
        let mut bytes = std::fs::read(&path).unwrap();
        let at = (0..bytes.len())
            .find(|&i| bytes[i..].starts_with(date))
            .unwrap();
        let end = at + date.len();
        if tag == "date" {
            bytes[end - 2..end].copy_from_slice(b"  ");
        } else {
            let n = (end..end + 8).find(|&i| bytes[i] == 100).unwrap();
            bytes[n] = 101;
        }
        let copy = std::env::temp_dir().join(format!("rb-uimf-{tag}-{}.uimf", std::process::id()));
        std::fs::write(&copy, bytes).unwrap();
        let (msd, warnings) = rawbridge_msdata::warning::collect(|| read(&copy).unwrap());
        // the file itself has the warning about its pressures
        assert_eq!(warnings.len(), 2, "{tag}: {warnings:?}");
        assert!(
            warnings.iter().any(|w| w.contains(warning)),
            "{tag}: {warnings:?}"
        );
        let list = msd.run.spectrum_list_ptr.unwrap();
        assert_eq!(list.size(), 547);
        assert!((0..547).all(|i| list.spectrum(i, true).is_ok()));
        std::fs::remove_file(&copy).unwrap();
    }
}

/// Frame type 0: pwiz fails with "invalid frame type".
#[test]
fn frame_type_0_is_refused() {
    let Some(path) = fixture("Sarc_MS2_90_6Apr11_Cheetah_11-02-19_Excerpt.uimf") else {
        return;
    };
    let error = read(&path).err().unwrap().to_string();
    assert!(error.contains("frame type 0"), "{error}");
}

/// The spectra API finds the format from the content, not the extension.
#[test]
fn open_detects_uimf() {
    let Some(path) = fixture("BSA_10ugml_CID.UIMF") else {
        return;
    };
    let copy = std::env::temp_dir().join(format!("rawbridge-uimf-{}.db", std::process::id()));
    std::fs::copy(&path, &copy).unwrap();
    let format = rawbridge::detect(&copy);
    std::fs::remove_file(&copy).unwrap();
    assert_eq!(format.unwrap(), rawbridge::Format::Uimf);
    let mut per_scan = rawbridge::Settings::default();
    per_scan.combine_ion_mobility_spectra = false;
    let run = rawbridge::open_with(&path, &per_scan).unwrap();
    assert_eq!(run.len(), 547);
}

/// The library's read report has the drift time warning that is printed to stderr, once, before and
/// after the spectra are read. A file with pressures in Torr has none.
#[test]
fn the_read_report_has_the_pressure_warning() {
    for (name, warnings) in [
        ("BSA_10ugml_CID.UIMF", 1),
        ("9pep_mix_1uM_4bit_50_12Dec11_encoded.uimf", 0),
    ] {
        let Some(path) = fixture(name) else { continue };
        let run = rawbridge::open(&path).unwrap();
        let count = || {
            let notes = run.read_report().notes;
            let all = notes.iter().filter(|n| n.starts_with("warning: "));
            let drift = notes
                .iter()
                .filter(|n| n.contains("not physical drift times"));
            (all.count(), drift.count())
        };
        assert_eq!(count(), (warnings, warnings), "{name} opened");
        assert!(run.spectra().all(|s| s.is_ok()));
        assert_eq!(count(), (warnings, warnings), "{name} read");
    }
}
