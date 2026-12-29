//! The Waters, Agilent and Thermo spectrum lists make a native ID from the index and find the index from
//! the ID: every spectrum of a list is found by its own ID, and an ID that only resembles one of
//! the list is not found. The first and last IDs are those msconvert writes.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::adapters::agilent::ReaderAgilent;
use rawbridge::adapters::thermo::ReaderThermo;
use rawbridge::adapters::waters::ReaderWaters;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// Reads `path` and checks its IDs; `first` is the ID of the first spectrum, `last` of the last.
fn check(reader: &dyn Reader, path: &Path, config: &ReaderConfig, first: &str, last: &str) {
    if !path.exists() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return;
    }
    let what = path.display();
    let msd = reader
        .read(path.to_str().unwrap(), &[], 0, config)
        .unwrap_or_else(|e| panic!("{what}: {e}"));
    let list = msd.run.spectrum_list_ptr.unwrap();
    let size = list.size();
    assert!(size > 0, "{what}");
    for i in 0..size {
        let identity = list.spectrum_identity(i).unwrap();
        assert_eq!(identity.index, i, "{what}");
        assert_eq!(&list.make_spectrum_identity(i).unwrap(), identity, "{what}");
        assert_eq!(list.find(&identity.id), i, "{what}: {}", identity.id);
        for other in [
            format!("{} ", identity.id),
            format!("{}0000000", identity.id),
            identity.id.replacen('=', "=0", 1),
            identity.id.replacen('=', "=-", 1),
        ] {
            assert_eq!(list.find(&other), size, "{what}: {other}");
        }
    }
    for i in [0, size / 2, size - 1] {
        let spectrum = list.spectrum(i, false).unwrap();
        let identity = list.spectrum_identity(i).unwrap();
        assert_eq!(spectrum.identity.id, identity.id, "{what}");
        assert_eq!(spectrum.identity.index, i, "{what}");
    }
    let id = |i| list.spectrum_identity(i).unwrap().id.as_str();
    assert_eq!((id(0), id(size - 1)), (first, last), "{what}");
    for i in [size, usize::MAX] {
        assert!(list.spectrum_identity(i).is_err(), "{what}");
        assert!(list.make_spectrum_identity(i).is_err(), "{what}");
        assert!(list.spectrum(i, false).is_err(), "{what}");
        assert_eq!(list.known_ms_level(i), None, "{what}");
    }
}

fn combined() -> ReaderConfig {
    ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    }
}

#[test]
fn waters() {
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/waters_fixtures/PXD028735_SynaptXS_DDA.raw");
    let pwiz = home()
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data");
    let dda = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    let plain = ReaderConfig::default();
    let run = |path: &Path, config: &ReaderConfig, first, last| {
        check(&ReaderWaters, path, config, first, last)
    };
    run(
        &bundled,
        &plain,
        "function=1 process=0 scan=1",
        "function=1 process=0 scan=2800",
    );
    run(
        &bundled,
        &combined(),
        "merged=1 function=1 block=1",
        "merged=14 function=1 block=14",
    );
    run(
        &pwiz.join("HDMSe_Short_noLM.raw"),
        &plain,
        "function=1 process=0 scan=1",
        "function=2 process=0 scan=200",
    );
    run(
        &pwiz.join("HDDDA_Short_noLM.raw"),
        &dda,
        "function=1 process=0 scan=1",
        "function=2 process=0 scan=1",
    );
    run(
        &pwiz.join("ATEHLSTLSEK_LM_684.3469.raw"),
        &plain,
        "function=3 process=0 scan=1",
        "function=2 process=0 scan=5",
    );
    run(
        &pwiz.join("ATEHLSTLSEK_LM_684.3469.raw"),
        &dda,
        "function=1 process=0 scan=1",
        "merged=1 function=2 process=0 scans=1-5",
    );
}

#[test]
fn agilent() {
    let pwiz = home().join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data");
    let public = home().join("Data/public/rawbridge/agilent");
    let plain = ReaderConfig::default();
    let run = |path: &Path, config: &ReaderConfig, first, last| {
        check(&ReaderAgilent, path, config, first, last)
    };
    run(
        &pwiz.join("ImsSynthCCS.d"),
        &plain,
        "scanId=198",
        "scanId=2664",
    );
    run(
        &pwiz.join("ImsSynthCCS.d"),
        &combined(),
        "merged=1 frame=1",
        "merged=8 frame=8",
    );
    run(
        &public.join("PXD001507/HemocyteCellIngelS4_6.d"),
        &plain,
        "scanId=2287",
        "scanId=4800529",
    );
    // with diode array spectra
    run(
        &public.join("MTBLS8088/Me_27_UV_auto_POs_2.d"),
        &plain,
        "scanId=1992",
        "merged=4029 row=1949",
    );
}

#[test]
fn thermo() {
    let run = |path: &Path, config: &ReaderConfig, first, last| {
        check(&ReaderThermo, path, config, first, last)
    };
    let pwiz = home().join(".cache/msconvert-rs/fixtures/Reader_Thermo_Test.data");
    let public = home().join("Data/public/rawbridge/thermo");
    let plain = ReaderConfig::default();
    // every seventh scan is a SIM scan, which gives chromatograms and no spectrum
    run(
        &pwiz.join("090701-LTQVelos-unittest-01.raw"),
        &plain,
        "controllerType=0 controllerNumber=1 scan=1",
        "controllerType=0 controllerNumber=1 scan=99",
    );
    // with diode array spectra
    run(
        &public.join("MSV000096510/20220301_OK_75_OK2_50_29_1_neg.raw"),
        &plain,
        "controllerType=0 controllerNumber=1 scan=1",
        "controllerType=4 controllerNumber=1 scan=10801",
    );
}
