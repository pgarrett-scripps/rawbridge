//! Every scan of a Waters run is a spectrum or is counted in `ReadReport::excluded` with the
//! reason. The expected numbers are the sizes of the `_FUNCnnn.IDX` files over their record length.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Run, Settings};
use std::path::{Path, PathBuf};

const LOCK_MASS: &str = "Waters lock mass scans (waters.ignore_calibration_scans = true)";
const SRM: &str = "Waters SRM/MRM scans, read as chromatograms, not spectra (msconvert's default)";
const SIM: &str = "Waters SIM scans, read as chromatograms, not spectra (as msconvert does)";
const NEUTRAL: &str =
    "Waters neutral loss and neutral gain scans (msconvert writes no spectra for them)";
const UNKNOWN: &str = "Waters scans of a function type msconvert does not know";
const NO_DAT: &str = "Waters scans of a function without its _FUNCnnn.DAT file";
const NO_CALIBRATION: &str = "Waters lock mass scans of a function without a known calibration";

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

fn fixture(name: &str) -> PathBuf {
    home()
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data")
        .join(name)
}

fn public(name: &str) -> PathBuf {
    home().join("Data/public/rawbridge/waters").join(name)
}

fn present(path: &Path) -> bool {
    if !path.exists() {
        require_fixtures::skip(format!("missing {}", path.display()));
    }
    path.exists()
}

fn open(path: &Path, ignore: bool) -> Run {
    let mut settings = Settings::default();
    settings.waters.ignore_calibration_scans = ignore;
    settings.combine_ion_mobility_spectra = false;
    rawbridge::open_with(path, &settings).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn excluded(run: &Run) -> Vec<(String, usize)> {
    run.read_report().excluded.into_iter().collect()
}

fn expect(run: &Run, spectra: usize, want: &[(&str, usize)], what: &str) {
    let want: Vec<(String, usize)> = want.iter().map(|&(k, n)| (k.into(), n)).collect();
    assert_eq!((run.len(), excluded(run)), (spectra, want), "{what}");
}

/// The indices of the spectra of 1-based `function` in a run without combined spectra.
fn spectra_of(run: &Run, function: u32) -> Vec<usize> {
    (1..)
        .map_while(|scan| run.find(&format!("function={function} process=0 scan={scan}")))
        .collect()
}

/// A run of `spectra` spectra with the setting on, whose lock mass function `function` has
/// `scans` scans: they are MS1 spectra with the setting off, left out and counted with it on.
fn lock_mass(path: &Path, function: u32, spectra: usize, scans: usize) {
    if !present(path) {
        return;
    }
    let what = path.display().to_string();
    let off = open(path, false);
    expect(&off, spectra + scans, &[], &what);
    let lock = spectra_of(&off, function);
    assert_eq!(lock.len(), scans, "{what}");
    for i in lock {
        assert_eq!(off.get_metadata(i).unwrap().ms_level, 1, "{what} {i}");
    }
    let on = open(path, true);
    expect(&on, spectra, &[(LOCK_MASS, scans)], &what);
    assert!(spectra_of(&on, function).is_empty(), "{what}");
}

#[test]
fn lock_mass_scans_are_counted() {
    lock_mass(&fixture("MSe_Short.raw"), 3, 2, 1);
    lock_mass(&fixture("ATEHLSTLSEK_profile.raw"), 3, 6, 2);
    lock_mass(&fixture("091204_NFDM_008.raw"), 10, 38, 3);
}

/// Public runs of a Xevo G2-S (MSe) and a Xevo G2-XS (DDA). Only the lock mass scans are read.
#[test]
fn lock_mass_scans_of_public_runs_are_counted() {
    lock_mass(&public("PXD026505/raw/SP-2019-06-27-50n.raw"), 3, 2417, 57);
    lock_mass(
        &public("PXD084819/raw/20250711_PMA_RF436_1h_2_7 uL.raw"),
        9,
        1899,
        33,
    );
}

/// Drift bins are spectra; the scans they belong to are counted.
#[test]
fn a_lock_mass_function_with_drift_bins_counts_scans() {
    let path = fixture("SONAR_Short.raw");
    if !present(&path) {
        return;
    }
    let off = open(&path, false);
    let bins = spectra_of(&off, 3).len();
    assert!(bins > 1);
    let kept = off.len() - bins;
    expect(&open(&path, true), kept, &[(LOCK_MASS, 1)], "SONAR_Short");
}

/// A lock mass function without files has no scans, so nothing is reported.
#[test]
fn a_lock_mass_function_without_scans_is_not_reported() {
    let path = fixture("HDDDA_Short_noLM.raw");
    if present(&path) {
        assert_eq!(excluded(&open(&path, true)), []);
    }
}

#[test]
fn scans_read_as_chromatograms_are_counted() {
    let path = fixture("160109_Mix1_calcurve_070.raw");
    if present(&path) {
        expect(&open(&path, false), 15, &[(SRM, 5097)], "160109");
    }
    let path = public("MTBLS209/raw/QC10.raw");
    if present(&path) {
        expect(
            &open(&path, false),
            23370,
            &[(SIM, 2517), (SRM, 2143)],
            "QC10",
        );
    }
}

/// `change` on a copy of 091204_NFDM_008.raw (41 scans; function 3 has 4, the lock mass
/// function 10 has 3), then `want`, with the setting on.
///
/// Returns the warnings in the notes of the read report, or `None` without the fixture.
fn changed(
    tag: &str,
    change: impl FnOnce(&Path),
    spectra: usize,
    want: &[(&str, usize)],
) -> Option<Vec<String>> {
    let source = fixture("091204_NFDM_008.raw");
    if !present(&source) {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("rb-waters-lo-{}-{tag}.raw", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&source).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            std::fs::write(dir.join(p.file_name().unwrap()), std::fs::read(&p).unwrap()).unwrap();
        }
    }
    change(&dir);
    let run = open(&dir, true);
    expect(&run, spectra, want, tag);
    let notes = run.read_report().notes;
    std::fs::remove_dir_all(&dir).unwrap();
    let warnings = notes.iter().filter_map(|n| n.strip_prefix("warning: "));
    Some(warnings.map(String::from).collect())
}

/// The file of `dir` named `name` in any case.
fn file(dir: &Path, name: &str) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case(name)
        })
        .unwrap()
}

/// Give 1-based `function` the type `code`, keeping its flags.
fn set_type(dir: &Path, function: usize, code: u8) {
    let path = file(dir, "_FUNCTNS.INF");
    let mut b = std::fs::read(&path).unwrap();
    let at = (function - 1) * 416;
    b[at] = b[at] & !0x1F | code;
    std::fs::write(&path, b).unwrap();
}

fn remove(dir: &Path, name: &str) {
    std::fs::remove_file(file(dir, name)).unwrap();
}

#[test]
fn functions_without_spectra_are_counted() {
    changed("unchanged", |_| {}, 38, &[(LOCK_MASS, 3)]);
    for (code, why) in [(7, NEUTRAL), (8, NEUTRAL), (27, UNKNOWN)] {
        changed(
            &format!("type-{code}"),
            |d| set_type(d, 3, code),
            34,
            &[(LOCK_MASS, 3), (why, 4)],
        );
    }
    // the reason that holds under any setting wins, and a function is counted once
    changed("lock-type-27", |d| set_type(d, 10, 27), 38, &[(UNKNOWN, 3)]);
    changed(
        "no-dat",
        |d| remove(d, "_FUNC003.DAT"),
        34,
        &[(LOCK_MASS, 3), (NO_DAT, 4)],
    );
    changed(
        "no-calibration",
        |d| {
            let path = file(d, "_HEADER.TXT");
            let text = std::fs::read(&path).unwrap();
            let kept: Vec<&[u8]> = text
                .split_inclusive(|&b| b == b'\n')
                .filter(|l| !l.starts_with(b"$$ Cal Function 10:"))
                .collect();
            assert!(kept.concat().len() < text.len());
            std::fs::write(&path, kept.concat()).unwrap();
        },
        38,
        &[(NO_CALIBRATION, 3)],
    );
}

/// Scans that are lost, not left out by a setting or read as chromatograms, give one warning per
/// run that names the functions.
#[test]
fn lost_scans_give_one_warning() {
    let check = |warnings: Option<Vec<String>>, want: &[&str]| {
        if let Some(warnings) = warnings {
            assert_eq!(warnings, want);
        }
    };
    let lock = (LOCK_MASS, 3);
    check(changed("w-unchanged", |_| {}, 38, &[lock]), &[]);
    check(
        changed(
            "w-no-dat",
            |d| {
                remove(d, "_FUNC003.DAT");
                remove(d, "_FUNC005.DAT");
            },
            32,
            &[lock, (NO_DAT, 6)],
        ),
        &[
            "[Reader_Waters] files are missing, and the scans that need them are left out: \
           function 3 (4 scans, no _FUNC003.DAT), function 5 (2 scans, no _FUNC005.DAT)",
        ],
    );
    // the scans are in the lost file, so there is no count to report
    check(
        changed("w-no-idx", |d| remove(d, "_FUNC003.IDX"), 34, &[lock]),
        &[
            "[Reader_Waters] files are missing, and the scans that need them are left out: \
           function 3 (unknown number of scans, no _FUNC003.IDX)",
        ],
    );
    // nothing is lost: an index without scans, and no data, each without the other file
    check(
        changed(
            "w-empty",
            |d| {
                std::fs::write(file(d, "_FUNC003.IDX"), []).unwrap();
                remove(d, "_FUNC003.DAT");
                std::fs::write(file(d, "_FUNC005.DAT"), []).unwrap();
                remove(d, "_FUNC005.IDX");
            },
            32,
            &[lock],
        ),
        &[],
    );
    check(
        changed(
            "w-neutral",
            |d| {
                set_type(d, 3, 7);
                set_type(d, 5, 8);
            },
            32,
            &[lock, (NEUTRAL, 6)],
        ),
        &[
            "[SpectrumList_Waters] neutral loss and neutral gain scans are left out, as in \
           msconvert: function 3 (4 scans), function 5 (2 scans)",
        ],
    );
    check(
        changed(
            "w-unknown",
            |d| set_type(d, 3, 27),
            34,
            &[lock, (UNKNOWN, 4)],
        ),
        &[
            "[Reader_Waters] Unable to translate function type \"ASP CNL\": function 3 (4 scans) \
           is left out",
        ],
    );
}
