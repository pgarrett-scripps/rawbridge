//! Mobilion `.mbi` files against pwiz msconvert 3.0.26121 (ed8dc8a, docker + wine, `--64 --zlib`).
//!
//! Data (public; not committed): looked for under `$RAWBRIDGE_MOBILION_PUBLIC`, else
//! `~/Data/public/rawbridge/mobilion`, with msconvert's output beside each file as
//! `<name>.<mode>.pwiz-3.0.26121.mzML`; a missing file skips its test.
//! - `ccs.mbi`: `2024-02-16-16.02.20-CCS Calibration_02.mbi` and `tunemix.mbi`:
//!   `ExampleTuneMix_binned5.mbi`, both from pwiz
//!   `pwiz/data/vendor_readers/Mobilion/Reader_Mobilion_Test.data` at ed8dc8a (Apache-2.0).
//! - `pamaf.mbi`: `2024-11-09_17.47.05-50fmolQQ_200S-updated.mbi` of PRIDE PXD068773 (CC0). Its
//!   references hold part of the run (`--filter "index ..."`).

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::mobilion::ReaderMobilion;
use rawbridge_msdata::io::{Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixture(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("RAWBRIDGE_MOBILION_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/mobilion")
        });
    let path = root.join(name);
    if !path.exists() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    Some(path)
}

fn read(path: &Path, combined: bool, no_zeros: bool) -> Result<MSData> {
    let config = ReaderConfig {
        combine_ion_mobility_spectra: combined,
        ignore_zero_intensity_points: no_zeros,
        ..Default::default()
    };
    ReaderMobilion.read(path.to_str().unwrap(), &[], 0, &config)
}

/// Every spectrum of the reference, the whole TIC and the run metadata equal msconvert's.
/// `total` is the spectrum count of the whole run, `compared` that of the reference.
fn assert_matches_pwiz(
    file: &str,
    mode: &str,
    (combined, no_zeros): (bool, bool),
    (total, compared): (usize, usize),
) {
    let reference = format!("{file}.{mode}.pwiz-3.0.26121.mzML");
    let (Some(path), Some(reference)) = (fixture(&format!("{file}.mbi")), fixture(&reference))
    else {
        return;
    };
    let ours = read(&path, combined, no_zeros).unwrap();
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
    assert_eq!((a.size(), b.size()), (total, compared));
    // the spectra of the reference, renumbered as its filter does
    let mut subset = SpectrumListSimple::default();
    for i in 0..compared {
        let id = &b.spectrum_identity(i).unwrap().id;
        let found = a.find(id);
        assert!(found < total, "no spectrum {id}");
        if total == compared {
            assert_eq!(found, i);
        }
        let mut spectrum = Arc::unwrap_or_clone(a.spectrum(found, true).unwrap());
        spectrum.identity.index = i;
        subset.spectra.push(Arc::new(spectrum));
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&subset, b, &mut ab, &mut ba, &config).unwrap();
    let show = |s: &SpectrumListSimple| s.spectra.first().map(|s| format!("{s:.1500?}"));
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{} spectra differ, first ours={:?} pwiz={:?}",
        ab.spectra.len(),
        show(&ab),
        show(&ba),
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
    // the MS level of each TIC point, exactly
    let levels = |list: &dyn ChromatogramList| {
        let tic = list.chromatogram(0, true).unwrap();
        assert_eq!(tic.integer_data_array_ptrs.len(), 1);
        tic.integer_data_array_ptrs[0].data.clone()
    };
    assert_eq!(levels(a), levels(b));

    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    assert_eq!(ours.run.id, theirs.run.id);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    let ic = |m: &MSData| {
        let ic = &m.instrument_configuration_ptrs[0];
        let components: Vec<_> = ic
            .component_list
            .iter()
            .map(|c| (c.order, c.cv_params.clone()))
            .collect();
        let user: Vec<_> = ic
            .user_params
            .iter()
            .map(|u| (u.name.clone(), u.value.clone(), u.type_.clone()))
            .collect();
        (ic.id.clone(), ic.cv_params.clone(), user, components)
    };
    assert_eq!(ic(&ours), ic(&theirs));
    let source = |m: &MSData| {
        let s = &m.file_description.source_file_ptrs[0];
        (s.id.clone(), s.name.clone(), s.cv_params[..2].to_vec())
    };
    assert_eq!(source(&ours), source(&theirs));
    let acquisition = |m: &MSData| {
        let s = &m.software_ptrs[0];
        (s.id.clone(), s.version.clone(), s.cv_params.clone())
    };
    assert_eq!(acquisition(&ours), acquisition(&theirs));
}

const TUNEMIX_SCANS: usize = 19570;
const PAMAF_SCANS: usize = 1603611;
const FRAMES: (bool, bool) = (true, false);
const SCANS: (bool, bool) = (false, false);
const FRAMES_NO_ZEROS: (bool, bool) = (true, true);
const SCANS_NO_ZEROS: (bool, bool) = (false, true);

/// Agilent 6546, `mz_residual_terms`, no zeros stored.
#[test]
fn ccs_calibration() {
    assert_matches_pwiz("ccs", "frames", FRAMES, (15, 15));
    assert_matches_pwiz("ccs", "scans", SCANS, (11773, 11773));
    assert_matches_pwiz("ccs", "frames-nozero", FRAMES_NO_ZEROS, (15, 15));
    assert_matches_pwiz("ccs", "scans-nozero", SCANS_NO_ZEROS, (11773, 11773));
}

/// Agilent 6545 in 2020: the older `residual_terms`, zeros stored among the points.
#[test]
fn tune_mix() {
    assert_matches_pwiz("tunemix", "frames", FRAMES, (29, 29));
    assert_matches_pwiz("tunemix", "scans", SCANS, (TUNEMIX_SCANS, TUNEMIX_SCANS));
    assert_matches_pwiz("tunemix", "frames-nozero", FRAMES_NO_ZEROS, (29, 29));
    assert_matches_pwiz(
        "tunemix",
        "scans-nozero",
        SCANS_NO_ZEROS,
        (TUNEMIX_SCANS, TUNEMIX_SCANS),
    );
}

/// Alternating MS1 and all-ions MS2 frames.
#[test]
fn all_ions_ms2() {
    assert_matches_pwiz("pamaf", "frames-first", FRAMES, (829, 40));
    assert_matches_pwiz("pamaf", "frames-late", FRAMES, (829, 24));
    assert_matches_pwiz("pamaf", "scans-part", SCANS, (PAMAF_SCANS, 4000));
}

/// Files with other text in an attribute, made by editing the stored bytes: negative polarity is
/// written as such, and a label or a date that cannot be read is left out. One warning each; the
/// points are the same.
#[test]
fn edited_attributes_are_read_with_a_warning() {
    let Some(path) = fixture("ccs.mbi") else {
        return;
    };
    let original = read(&path, true, false).unwrap();
    for (tag, from, to, warning) in [
        (
            "neg",
            "positive",
            "negative",
            "negative polarity (first: frame 1)",
        ),
        (
            "date",
            "2024-02-16 ",
            "16.02.2024 ",
            "start time left out: ",
        ),
        (
            "model",
            "acq-ms-model",
            "acq-ms-modeX",
            "acq-ms-model left out: ",
        ),
    ] {
        let mut bytes = std::fs::read(&path).unwrap();
        let mut edited = 0;
        for i in 0..bytes.len() - from.len() {
            if bytes[i..].starts_with(from.as_bytes()) {
                bytes[i..i + from.len()].copy_from_slice(to.as_bytes());
                edited += 1;
            }
        }
        assert!(edited > 0, "{tag}");
        let copy = std::env::temp_dir().join(format!("rawbridge-{tag}-{}.mbi", std::process::id()));
        std::fs::write(&copy, bytes).unwrap();
        let (msd, warnings) =
            rawbridge_msdata::warning::collect(|| read(&copy, true, false).unwrap());
        assert_eq!(warnings.len(), 1, "{tag}: {warnings:?}");
        assert!(warnings[0].contains(warning), "{tag}: {warnings:?}");
        assert_eq!(msd.run.start_time_stamp.is_empty(), tag == "date");
        let (a, b) = (
            original.run.spectrum_list_ptr.as_ref().unwrap(),
            msd.run.spectrum_list_ptr.as_ref().unwrap(),
        );
        assert_eq!(a.size(), b.size());
        for i in 0..a.size() {
            let (a, b) = (a.spectrum(i, true).unwrap(), b.spectrum(i, true).unwrap());
            assert_eq!(
                arrays(&a.binary_data_array_ptrs),
                arrays(&b.binary_data_array_ptrs)
            );
            assert_eq!(b.params.has_cv_param(MS_negative_scan), tag == "neg");
        }
        std::fs::remove_file(&copy).unwrap();
    }
}

/// The spectra API finds the format from the content, not the extension.
#[test]
fn open_detects_mobilion() {
    let Some(path) = fixture("ccs.mbi") else {
        return;
    };
    let copy = std::env::temp_dir().join(format!("rawbridge-mbi-{}.h5", std::process::id()));
    std::fs::copy(&path, &copy).unwrap();
    let format = rawbridge::detect(&copy);
    std::fs::remove_file(&copy).unwrap();
    assert_eq!(format.unwrap(), rawbridge::Format::Mobilion);
    assert_eq!(rawbridge::open(&path).unwrap().len(), 11773);
}

/// `Settings::mobilion`: drift scans by default, whole frames when combined.
#[test]
fn settings_combine_ion_mobility_spectra() {
    let Some(path) = fixture("ccs.mbi") else {
        return;
    };
    let scans = rawbridge::open(&path).unwrap();
    assert_eq!(scans.len(), 11773);
    let scan = scans.get(0).unwrap();
    assert!(scan.scan_ion_mobility.is_some() && scan.ion_mobility.is_none());

    let settings: rawbridge::Settings =
        serde_json::from_str(r#"{"mobilion": {"combine_ion_mobility_spectra": true}}"#).unwrap();
    let frames = rawbridge::open_with(&path, &settings).unwrap();
    assert_eq!(frames.len(), 15);
    let frame = frames.get(0).unwrap();
    assert!(!frame.mz.is_empty() && frame.ion_mobility.is_some());
}

/// The library's read report has the warning about the residual correction of an older file, once.
#[test]
fn the_read_report_has_the_residual_warning() {
    for (name, warnings) in [("tunemix.mbi", 1), ("ccs.mbi", 0)] {
        let Some(path) = fixture(name) else { continue };
        let run = rawbridge::open(&path).unwrap();
        run.get(0).unwrap();
        let notes = run.read_report().notes;
        let held: Vec<_> = notes
            .iter()
            .filter(|n| n.starts_with("warning: "))
            .collect();
        assert_eq!(held.len(), warnings, "{name}: {notes:?}");
        assert!(held.iter().all(|n| n.contains("residual")), "{held:?}");
    }
}

/// The numbers of a spectrum's or chromatogram's arrays.
fn arrays(ptrs: &[BinaryDataArrayPtr]) -> Vec<&[f64]> {
    ptrs.iter().map(|a| &a.data[..]).collect()
}
