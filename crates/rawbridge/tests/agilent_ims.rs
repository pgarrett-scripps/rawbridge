// Agilent 6560 ion-mobility data diffed in full against the pwiz oracle (msconvert 3.0.26121 at
// ed8dc8a): the three ImsSynth*.d acquisitions of pwiz's Reader_Agilent_Test.data, converted
// with default arguments and with --combineIonMobilitySpectra. Neither the inputs nor the oracle
// output are in the repo; a case skips when its files are missing (and fails under
// RAWBRIDGE_REQUIRE_FIXTURES=1).
//
//   $AGILENT_PUBLIC_CORPUS (default ~/.cache/msconvert-rs/fixtures/Reader_Agilent_Test.data)/<name>.d
//   $RAWBRIDGE_PUBLIC_DATA (default ~/Data/public/rawbridge/agilent)/oracle/ims/{default,combine}/<name>.mzML

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::agilent::ReaderAgilent;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn corpus() -> Option<PathBuf> {
    std::env::var_os("AGILENT_PUBLIC_CORPUS")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data")))
}

fn oracle_root() -> Option<PathBuf> {
    std::env::var_os("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join("Data/public/rawbridge/agilent")))
        .map(|r| r.join("oracle/ims"))
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

fn read(name: &str, mode: &str, config: &ReaderConfig) -> Option<(MSData, MSData)> {
    let (Some(corpus), Some(oracle_root)) = (corpus(), oracle_root()) else {
        require_fixtures::skip("no HOME");
        return None;
    };
    let d = corpus.join(format!("{name}.d"));
    let oracle = oracle_root.join(mode).join(format!("{name}.mzML"));
    if !d.is_dir() || !oracle.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            oracle.display()
        ));
        return None;
    }
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, config)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    Some((ours, theirs))
}

fn assert_matches(name: &str, mode: &str, config: &ReaderConfig) {
    let Some((ours, theirs)) = read(name, mode, config) else {
        return;
    };
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(
        ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{name} {mode}: {} spectra differ, first ours={:?} oracle={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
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
        "{name} {mode}: chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
    // MIDAC's metadata: Contents.xml instrument name and software version, no serial number
    let model = |m: &MSData| {
        m.param_group_ptrs
            .first()
            .map(|g| format!("{:?}", g.user_params))
            .unwrap_or_default()
    };
    assert_eq!(model(&ours), model(&theirs), "{name}: instrument model");
    let version = |m: &MSData| {
        m.software_ptrs
            .iter()
            .find(|s| s.id == "MassHunter")
            .map(|s| s.version.clone())
    };
    assert_eq!(
        version(&ours),
        version(&theirs),
        "{name}: MassHunter version"
    );
}

fn combined() -> ReaderConfig {
    ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..ReaderConfig::default()
    }
}

#[test]
fn ims_ccs_drift_scans() {
    assert_matches("ImsSynthCCS", "default", &ReaderConfig::default());
}

#[test]
fn ims_ccs_combined() {
    assert_matches("ImsSynthCCS", "combine", &combined());
}

/// All-ions frames: high-energy frames are MS2 with the collision energy ramp's last energy.
#[test]
fn ims_all_ions_drift_scans() {
    assert_matches("ImsSynthAllIons", "default", &ReaderConfig::default());
}

#[test]
fn ims_all_ions_combined() {
    assert_matches("ImsSynthAllIons", "combine", &combined());
}

#[test]
fn ims_chrom_drift_scans() {
    assert_matches("ImsSynth_Chrom", "default", &ReaderConfig::default());
}

#[test]
fn ims_chrom_combined() {
    assert_matches("ImsSynth_Chrom", "combine", &combined());
}

/// MIDAC options whose output was not checked against pwiz fail closed.
#[test]
fn ims_unverified_options_fail_closed() {
    let Some(d) = corpus().map(|c| c.join("ImsSynthCCS.d")) else {
        require_fixtures::skip("no HOME");
        return;
    };
    if !d.is_dir() {
        require_fixtures::skip(format!("{} is missing", d.display()));
        return;
    }
    for config in [
        ReaderConfig {
            accept_zero_length_spectra: true,
            ..ReaderConfig::default()
        },
        ReaderConfig {
            ignore_zero_intensity_points: true,
            ..combined()
        },
    ] {
        let err = ReaderAgilent
            .read(d.to_str().unwrap(), &[], 0, &config)
            .map(|_| ())
            .expect_err("unverified option");
        assert!(err.to_string().contains("[Reader_Agilent]"), "{err}");
    }
}

/// pwiz's own reference for globalChromatogramsAreMs1Only on all-ions frames
/// (ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML in the pwiz checkout): the TIC
/// keeps the 49 low-energy frames. Chromatograms only, as in Reader_Agilent_Test.cpp.
#[test]
fn ims_all_ions_ms1_only_chromatograms() {
    let (Some(d), Some(h)) = (corpus().map(|c| c.join("ImsSynthAllIons.d")), home()) else {
        require_fixtures::skip("no HOME");
        return;
    };
    let reference = h.join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Agilent/Reader_Agilent_Test.data/ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML",
    );
    if !d.is_dir() || !reference.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            reference.display()
        ));
        return;
    }
    let config = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..combined()
    };
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &config)
        .expect("read");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read reference");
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
        "chromatograms differ: ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}
