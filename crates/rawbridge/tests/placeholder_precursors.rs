// The library reports no selected ion m/z where none was selected. msconvert writes the middle of
// the scan range as selected ion of all-ion fragmentation spectra, which `rawbridge convert` keeps;
// `Precursor::selected_mz` is `None` there, and the isolation window, activation and collision
// energy stay. Isolated precursors and real isolation windows (SWATH, diaPASEF) are unchanged.
//
// Data (public; not committed): the pwiz fixtures under `~/.cache/msconvert-rs`, and
// `~/Data/public/rawbridge`; a missing file skips its test.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Dissociation, Precursor, Run};

/// Opens a file given relative to the home directory (`HOME`, or `USERPROFILE` on Windows).
fn open(relative: &str) -> Option<Run> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let Some(path) = home.map(|h| std::path::PathBuf::from(h).join(relative)) else {
        require_fixtures::skip(format!("{relative}: no HOME or USERPROFILE"));
        return None;
    };
    if !path.exists() {
        require_fixtures::skip(format!("{} is missing", path.display()));
        return None;
    }
    Some(rawbridge::open(&path).unwrap())
}

fn pwiz(relative: &str) -> Option<Run> {
    open(&format!(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{relative}"
    ))
}

fn public(relative: &str) -> Option<Run> {
    open(&format!("Data/public/rawbridge/{relative}"))
}

/// The scan window and precursor of the first `limit` spectra that have a precursor.
fn precursors(run: &Run, limit: usize) -> Vec<(Option<(f64, f64)>, Precursor)> {
    let found: Vec<_> = (0..run.len())
        .map(|i| run.get_metadata(i).unwrap())
        .filter(|s| !s.precursors.is_empty())
        .take(limit)
        .map(|s| {
            assert_eq!(s.precursors.len(), 1, "{}", s.native_id);
            (s.scan_window, s.precursors[0].clone())
        })
        .collect();
    assert!(!found.is_empty(), "no spectrum with a precursor");
    found
}

/// Every precursor: no selected ion, and an isolation window equal to the scan window.
fn assert_all_ions(run: &Run) -> Vec<Precursor> {
    precursors(run, 200)
        .into_iter()
        .map(|(scan, p)| {
            assert_eq!(p.selected_mz, None, "{p:?}");
            assert_eq!(p.charge, None);
            let (low, high) = scan.unwrap();
            let target = p.isolation_target_mz.unwrap();
            assert!((target - p.isolation_lower_offset.unwrap() - low).abs() < 1e-3);
            assert!((target + p.isolation_upper_offset.unwrap() - high).abs() < 1e-3);
            assert!(!p.activation.is_empty());
            p
        })
        .collect()
}

#[test]
fn uimf_ms2() {
    let Some(run) = public("uimf/BSA_10ugml_CID.UIMF") else {
        return;
    };
    for (_, p) in precursors(&run, 200) {
        assert_eq!(p.selected_mz, None);
        assert_eq!(p.isolation_target_mz, None);
        assert_eq!(p.activation, [Dissociation::Cid]);
    }
}

#[test]
fn mobilion_all_ions() {
    let Some(run) = public("mobilion/pamaf.mbi") else {
        return;
    };
    let all = assert_all_ions(&run);
    assert!(all.iter().all(|p| p.collision_energy.is_some()));
}

#[test]
fn waters_mse_hdmse_and_sonar() {
    for name in ["MSe_Short", "HDMSe_Short_noLM", "SONAR_Short"] {
        let file = format!("Waters/Reader_Waters_Test.data/{name}.raw");
        if let Some(run) = pwiz(&file) {
            let all = assert_all_ions(&run);
            assert_eq!(all[0].isolation_target_mz, Some(1025.0), "{name}");
        }
    }
}

#[test]
fn agilent_all_ions() {
    let Some(run) = public("agilent/MTBLS8088/P_UV2_2_allions.d") else {
        return;
    };
    let all = assert_all_ions(&run);
    assert!(all.iter().all(|p| p.collision_energy > Some(0.0)));
}

#[test]
fn bruker_baf_broad_band_cid() {
    let Some(run) = public("baf/MSV000093095/ZDG-39A_79_1_1609.d") else {
        return;
    };
    let all = assert_all_ions(&run);
    assert_eq!(all[0].isolation_target_mz, Some(675.0));
}

/// The mzML of msconvert says no more than the scan and isolation windows: read the same way.
#[test]
fn mzml_of_all_ions() {
    if let Some(run) = pwiz("Waters/Reader_Waters_Test.data/MSe_Short.mzML") {
        assert_all_ions(&run);
    }
    if let Some(run) = public("uimf/BSA_10ugml_CID.pwiz-3.0.26121.mzML") {
        for (_, p) in precursors(&run, 200) {
            assert_eq!(p.selected_mz, None);
        }
    }
}

/// A constant neutral loss scan: msconvert writes the loss as selected ion m/z.
#[test]
fn sciex_neutral_loss() {
    let Some(run) = public("sciex/MTBLS143/51803_R014_SGN_PL_20121126.wiff") else {
        return;
    };
    for (_, p) in precursors(&run, 5) {
        assert_eq!(p.selected_mz, None);
        assert!(!p.activation.is_empty());
    }
}

/// Real isolation windows and isolated precursors keep their selected ion.
#[test]
fn isolated_precursors_are_unchanged() {
    let runs = [
        open(".cache/msconvert-rs/large/inputs/sciex/T24_WT_1_cj.wiff"),
        pwiz("Bruker/Reader_Bruker_Test.data/diaPASEF.d"),
        pwiz("Waters/Reader_Waters_Test.data/Minimal_DDA.raw"),
        public("baf/MSV000100692/H4_+42_saccum_30s_512k_iso_757p7_ECD_0p05_1p6_16_000001.d"),
    ];
    for run in runs.into_iter().flatten() {
        for (_, p) in precursors(&run, 200) {
            assert!(p.selected_mz.is_some(), "{}: {p:?}", run.path().display());
        }
    }
}
