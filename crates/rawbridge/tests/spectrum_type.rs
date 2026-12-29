//! `Spectrum::spectrum_type`, files cut short, and the read report's words.
//!
//! Data: the timsTOF slices in this folder, an mzML of rawbridge-cli's tests, and pwiz's vendor reader
//! test data under `~/.cache/msconvert-rs`; a missing file skips its case.

#![cfg(feature = "all-formats")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Error, ErrorKind, PeakPickingAlgorithm, Settings, SpectrumType};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const SLICE: &str = "tests/bruker_fixtures/PXD036134_EV1106_frames_327-343.d";
const MZML: &str = "../app/tests/data/mini-parity/inputs/FT-HCD-MSX.mzML";

fn here(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn pwiz(vendor: &str, name: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?);
    let folder = format!("Reader_{vendor}_Test.data/{name}");
    let found = [
        format!(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/{folder}"),
        format!(".cache/msconvert-rs/fixtures/{folder}"),
    ]
    .iter()
    .map(|r| home.join(r))
    .find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(folder);
    }
    found
}

/// A folder of this test's own, removed at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rawbridge-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn types(path: &Path, settings: &Settings) -> BTreeMap<(u8, String), usize> {
    let run = rawbridge::open_with(path, settings).unwrap();
    let mut counts = BTreeMap::new();
    for s in run.headers().map(Result::unwrap) {
        *counts
            .entry((s.ms_level, format!("{:?}", s.spectrum_type)))
            .or_default() += 1;
    }
    counts
}

/// The Thermo scans are read directly, not through the adapter, and must have the adapter's types.
#[test]
fn thermo_types_are_those_of_the_adapter() {
    let public = |name: &str| {
        let path = std::env::home_dir()?
            .join("Data/public/rawbridge/thermo")
            .join(name);
        if !path.exists() {
            require_fixtures::skip(name.to_string());
        }
        path.exists().then_some(path)
    };
    let files = [
        (
            pwiz("Thermo", "090701-LTQVelos-unittest-01.raw"),
            "Ms1 Msn Sim",
        ),
        (public("PXD066444/NB_Q_06_tSIM1.raw"), "Msn Sim"),
        (public("PXD020246/joh_wt2_3-1.RAW"), "Srm"),
    ];
    for (path, kinds) in files {
        let Some(path) = path else { continue };
        let name = path.to_str().unwrap();
        let head = rawbridge_msdata::io::read_head(name, 512).unwrap();
        let mut config = rawbridge_msdata::io::ReaderConfig::default();
        (config.sim_as_spectra, config.srm_as_spectra) = (true, true);
        let reader = rawbridge::adapters::thermo::ReaderThermo;
        let msd = rawbridge_msdata::io::Reader::read(&reader, name, &head, 0, &config).unwrap();
        let list = msd.run.spectrum_list_ptr.unwrap();
        let run = rawbridge::open(&path).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for s in run.headers().take(500).map(Result::unwrap) {
            let theirs = list.spectrum(list.find(&s.native_id), false).unwrap();
            let theirs = rawbridge::spectrum_from_msconvert(&theirs);
            assert_eq!(
                s.spectrum_type, theirs.spectrum_type,
                "{name} {}",
                s.native_id
            );
            seen.insert(format!("{:?}", s.spectrum_type.unwrap()));
        }
        let seen: Vec<_> = seen.into_iter().collect();
        assert_eq!(seen.join(" "), kinds, "{name}");
    }
}

#[test]
fn every_vendor_states_the_type() {
    let default = Settings::default();
    let slice = types(&here(SLICE), &default);
    let kinds: Vec<_> = slice
        .keys()
        .map(|(level, k)| (*level, k.as_str()))
        .collect();
    assert_eq!(kinds, [(1, "Some(Ms1)"), (2, "Some(Msn)")]);
    if let Some(path) = pwiz("Waters", "QC_LCMS2-2_23_268-1-1.raw") {
        let light = (0, "Some(ElectromagneticRadiation)".to_string());
        assert_eq!(types(&path, &default)[&light], 1801);
    }
    if let Some(path) = pwiz("ABI", "Enolase_repeats_AQv1.4.2.wiff") {
        let mut settings = Settings::default();
        settings.sciex.srm_as_spectra = true;
        let srm = types(&path, &settings);
        assert!(srm.keys().all(|(_, k)| k == "Some(Srm)"), "{srm:?}");
    }
}

/// The first failure of opening and reading everything.
fn failure(path: &Path) -> Error {
    match rawbridge::open(path) {
        Err(e) => e,
        Ok(run) => run
            .spectra()
            .find_map(Result::err)
            .unwrap_or_else(|| panic!("{}: a cut file was read without an error", path.display())),
    }
}

#[test]
fn a_cut_file_is_corrupt_and_says_so() {
    let scratch = Scratch::new("cut");
    let copy = scratch.0.join("cut.d");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::copy(here(SLICE).join("analysis.tdf"), copy.join("analysis.tdf")).unwrap();
    let mut files = vec![
        (
            here(SLICE).join("analysis.tdf_bin"),
            copy.join("analysis.tdf_bin"),
            copy.clone(),
        ),
        (
            here(MZML),
            scratch.0.join("cut.mzML"),
            scratch.0.join("cut.mzML"),
        ),
    ];
    if let Some(raw) = pwiz("Thermo", "090701-LTQVelos-unittest-01.raw") {
        let cut = scratch.0.join("cut.raw");
        files.push((raw, cut.clone(), cut));
    }
    for (whole, cut, run) in files {
        let bytes = std::fs::read(&whole).unwrap();
        // in the middle, in the last frame or spectrum, and one byte short
        for length in [bytes.len() / 2, bytes.len() * 98 / 100, bytes.len() - 40] {
            std::fs::write(&cut, &bytes[..length]).unwrap();
            let e = failure(&run);
            let text = e.to_string();
            assert!(matches!(e, Error::Truncated { .. }), "{length}: {text}");
            assert_eq!(e.kind(), ErrorKind::Corrupt);
            assert!(text.contains("copy it again"), "{text}");
            assert_eq!(text.matches("cut.").count(), 1, "one path: {text}");
            if let Error::Truncated {
                index: Some(_),
                source: None,
                detail,
                ..
            } = &e
            {
                // what the reader said, then what is missing
                assert!(detail.contains("; "), "{text}");
            }
        }
    }
}

/// A damaged frame of a whole file is not called cut.
#[test]
fn a_damaged_file_is_not_called_cut() {
    let scratch = Scratch::new("damaged");
    for name in ["analysis.tdf", "analysis.tdf_bin"] {
        std::fs::copy(here(SLICE).join(name), scratch.0.join(name)).unwrap();
    }
    let binary = scratch.0.join("analysis.tdf_bin");
    let mut bytes = std::fs::read(&binary).unwrap();
    bytes[440_469 + 16..440_469 + 40].fill(0xff); // inside the compressed frame 9
    std::fs::write(&binary, bytes).unwrap();
    let e = failure(&scratch.0);
    assert!(matches!(e, Error::Spectrum { .. }), "{e}");
}

#[test]
fn the_report_counts_centroided_spectra_and_names_the_picker() {
    let Some(path) = pwiz("Waters", "MSe_Short.raw") else {
        return;
    };
    let mut settings = Settings::default();
    settings.peak_picking.enabled = true;
    settings.peak_picking.algorithm = PeakPickingAlgorithm::Cwt;
    settings.peak_picking.ms_levels = "2-".into();
    let profiles = rawbridge::open(&path).unwrap();
    let profiles = profiles
        .ms_level(2)
        .filter(|s| !s.as_ref().unwrap().centroided);
    let profiles = profiles.count();
    assert!(profiles > 0);
    let run = rawbridge::open_with(&path, &settings).unwrap();
    assert_eq!(run.spectra().filter(Result::is_ok).count(), run.len());
    let report = run.read_report();
    assert_eq!(report.centroided, profiles);
    let named =
        |n: &&String| n.contains("wavelet picker (CWT)") && n.contains(&profiles.to_string());
    assert_eq!(
        report.notes.iter().filter(named).count(),
        1,
        "{:?}",
        report.notes
    );
    for note in &report.notes {
        assert!(!note.contains("::") && !note.contains("adapter"), "{note}");
    }
    assert_eq!(run.get(0).unwrap().spectrum_type, Some(SpectrumType::Ms1));
}
