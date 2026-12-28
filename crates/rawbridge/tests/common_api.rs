//! What every vendor's run has in common: one spectrum per scan or frame.
//!
//! Data: pwiz's vendor reader test data under `~/.cache/msconvert-rs`, public runs under
//! `~/Data/public/rawbridge`, and the timsTOF slices in this folder; a missing file skips its case.

#![cfg(feature = "all-formats")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Run, Settings};
use std::path::{Path, PathBuf};

/// The first of `relative` that exists under the home directory.
fn data(relative: &[String]) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?);
    let found = relative.iter().map(|r| home.join(r)).find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(relative.join(" or "));
    }
    found
}

fn pwiz(vendor: &str, name: &str) -> Option<PathBuf> {
    let folder = format!("Reader_{vendor}_Test.data/{name}");
    data(&[
        format!(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/{folder}"),
        format!(".cache/msconvert-rs/fixtures/{folder}"),
    ])
}

fn public(name: &str) -> Option<PathBuf> {
    data(&[format!("Data/public/rawbridge/{name}")])
}

fn slice(name: &str) -> Option<PathBuf> {
    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/bruker_fixtures/{name}.d")))
}

fn per_scan(path: &Path) -> Run {
    let mut settings = Settings::default();
    settings.combine_ion_mobility_spectra = false;
    rawbridge::open_with(path, &settings).unwrap()
}

/// A frame of an ion mobility run is one spectrum with the mobility of every peak. Its scan has no
/// mobility of its own: msconvert writes the middle of the range there. Only the setting splits it.
#[test]
fn an_ion_mobility_frame_is_one_spectrum() {
    // (file, frames, mobility scans)
    let runs = [
        (pwiz("Waters", "HDMSe_Short_noLM.raw"), 2, 400),
        (pwiz("Agilent", "ImsSynthAllIons.d"), 97, 1192),
        (public("mobilion/ccs.mbi"), 15, 11773),
    ];
    for (path, frames, scans) in runs {
        let Some(path) = path else { continue };
        let name = path.display();
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(run.len(), frames, "{name}");
        let mut points = 0;
        for s in run.spectra().map(Result::unwrap) {
            assert_eq!(s.scan_ion_mobility, None, "{name} {}", s.native_id);
            let mobility = s.ion_mobility.as_ref();
            assert_eq!(mobility.map_or(0, |m| m.values.len()), s.len(), "{name}");
            points += s.intensity.iter().filter(|i| **i > 0.0).count();
        }
        let split = per_scan(&path);
        assert_eq!(split.len(), scans, "{name}");
        let mut split_points = 0;
        for s in split.spectra().map(Result::unwrap) {
            assert!(s.scan_ion_mobility.is_some() && s.ion_mobility.is_none());
            split_points += s.intensity.iter().filter(|i| **i > 0.0).count();
        }
        assert_eq!(points, split_points, "{name}");
    }
}

/// timsTOF runs follow the same setting.
#[test]
fn a_timstof_frame_is_one_spectrum() {
    let path = slice("PXD036594_prm_frames_3204-3224").unwrap();
    let run = rawbridge::open(&path).unwrap();
    let frame = run.get(0).unwrap();
    assert!(frame.ion_mobility.is_some() && frame.scan_ion_mobility.is_none());
    let split = per_scan(&path);
    assert!(split.len() > run.len());
    assert!(split.get(0).unwrap().scan_ion_mobility.is_some());
}

/// The settings are one place for every vendor; a config file with a former key is refused.
#[test]
fn one_setting_for_every_vendor() {
    let read = |json: &str| serde_json::from_str::<Settings>(json);
    assert!(Settings::default().combine_ion_mobility_spectra);
    assert!(read("{}").unwrap().combine_ion_mobility_spectra);
    let off = read(r#"{"combine_ion_mobility_spectra": false}"#).unwrap();
    assert!(!off.combine_ion_mobility_spectra);
    for vendor in ["bruker", "waters", "agilent", "mobilion"] {
        let old = format!(r#"{{"{vendor}": {{"combine_ion_mobility_spectra": true}}}}"#);
        assert!(read(&old).is_err(), "{vendor}");
    }
}
