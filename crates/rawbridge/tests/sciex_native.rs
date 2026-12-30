//! The library and the native reader `SciexDataset` give the same m/z for a SCIEX spectrum, the one the
//! file states, where msconvert's differs (docs/differences/reader-sciex.md). The files are public
//! and not in the repository; a test without its file is skipped.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::SpectrumType;
use rawbridge_sciex::SciexDataset;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

fn pairs(wiff: &str, limit: usize) -> Option<Vec<(rawbridge::Spectrum, rawbridge_core::Spectrum)>> {
    sample_pairs(wiff, 0, limit)
}

/// Every spectrum of sample `sample` (0-based) of `wiff` as (library, native), at most `limit`.
fn sample_pairs(
    wiff: &str,
    sample: u32,
    limit: usize,
) -> Option<Vec<(rawbridge::Spectrum, rawbridge_core::Spectrum)>> {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/sciex")
        .join(wiff);
    if !path.is_file() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    let run = {
        let mut settings = rawbridge::Settings::default();
        settings.sciex.sample = sample as usize;
        rawbridge::open_with(&path, &settings).unwrap()
    };
    let library: Vec<_> = run.spectra().take(limit).map(Result::unwrap).collect();
    let mut wanted: HashSet<_> = library.iter().map(|s| s.native_id.clone()).collect();
    let mut native = SciexDataset::open(&path).unwrap();
    let mut by_id = HashMap::new();
    // it says so when it leaves out scans of a type it does not decode (enhanced resolution)
    let undecoded = native.warnings().iter().any(|w| w.contains("not decoded"));
    // the native reader also lists the MRM scans, which are chromatograms in the library
    let runs = native.runs();
    let run = runs.iter().find(|r| r.index == sample);
    for i in 0..run.map_or(0, |r| r.scan_count) {
        if wanted.is_empty() {
            break;
        }
        let s = native.read_spectrum(sample, i).unwrap();
        let id = s.native_id.clone().unwrap();
        if wanted.remove(&id) {
            by_id.insert(id, s);
        }
    }
    let pairs: Vec<_> = library
        .into_iter()
        .filter_map(|s| {
            let n = by_id.remove(&s.native_id);
            assert!(
                n.is_some() || undecoded,
                "{wiff}: no native {}",
                s.native_id
            );
            Some((s, n?))
        })
        .collect();
    assert!(!pairs.is_empty());
    Some(pairs)
}

/// msconvert puts these scans 0.001 low: their m/z range starts at a value stored just below 80.04.
#[test]
fn grid_scans_lie_where_the_file_puts_them() {
    for wiff in [
        "PXD022088/Rcor2KOESC1.wiff",
        "PXD001824/02222013_Ecoli_MP_standardCond_chymo_wash2.wiff",
        "PXD009850/B5801_rep2.wiff",
    ] {
        for (s, n) in pairs(wiff, 2000).unwrap_or_default() {
            // not assert_eq, which would print every point
            assert!(
                s.mz == n.mz,
                "{wiff} {}: {} {}",
                s.native_id,
                s.mz[0],
                n.mz[0]
            );
            let base = s.base_peak_mz.unwrap();
            assert!(
                s.mz.iter().any(|m| (m - base).abs() < 1e-9),
                "{wiff} {}: {base}",
                s.native_id
            );
        }
    }
}

/// SWATH selects no ion: both give the centre of the isolation window.
#[test]
fn a_swath_precursor_is_the_centre_of_its_window() {
    for wiff in [
        "MTBLS851/fresh_Mar1_neg.wiff",
        "PXD066161/SWATH_mFPE_no_15.wiff",
    ] {
        for (s, n) in pairs(wiff, 300).unwrap_or_default() {
            let Some(p) = s.precursors.first() else {
                assert_eq!(n.precursor_mz, None);
                continue;
            };
            let (target, low, high) = (
                p.isolation_target_mz.unwrap(),
                p.isolation_lower_offset.unwrap(),
                p.isolation_upper_offset.unwrap(),
            );
            assert_eq!(p.selected_mz, Some(target));
            let centre = n.precursor_mz.unwrap();
            assert!(
                (centre - target).abs() < 1e-9,
                "{wiff} {}: {centre}",
                s.native_id
            );
            let window = n.isolation_window_mz.unwrap();
            assert!((window[0] - (target - low)).abs() < 1e-9);
            assert!((window[1] - (target + high)).abs() < 1e-9);
        }
    }
}

/// Precursor ion and neutral loss scans, of methods with one and with three periods: the same scans
/// under the same ids.
#[test]
fn scans_have_the_experiment_of_their_period() {
    for (wiff, experiments) in [
        ("MTBLS143/51803_R014_SGN_PL_20121126.wiff", 51),
        ("MTBLS143/51803_R014_SGP_PL_20121126.wiff", 30),
    ] {
        let Some(pairs) = pairs(wiff, 2000) else {
            continue;
        };
        let mut seen = std::collections::BTreeSet::new();
        for (s, n) in &pairs {
            let id = &s.native_id;
            assert!(s.mz == n.mz, "{wiff} {id}");
            assert!((s.rt - n.rt_s.unwrap()).abs() < 1e-6, "{wiff} {id}");
            let kind = match s.spectrum_type {
                Some(SpectrumType::PrecursorIon) => "precursor ion",
                Some(SpectrumType::ConstantNeutralLoss) => "neutral loss",
                _ => panic!("{wiff} {id}: {:?}", s.spectrum_type),
            };
            assert_eq!(n.extra["scan_type"], kind, "{wiff} {id}");
            seen.insert(n.extra["experiment"].as_u64().unwrap());
        }
        assert_eq!(seen, (1..=experiments).collect(), "{wiff}");
    }
}

/// The samples of MTBLS15115 have a method each: Q1 scans (1 to 3), product ion scans (4 and 5) and
/// MRM (6 and 7). The other file has one method for its three samples.
#[test]
fn samples_are_described_by_their_own_method() {
    let methods = "MTBLS15115/C13-AKG-NEG.wiff";
    for (wiff, sample, ms_level) in [
        (methods, 0, 1),
        (methods, 1, 1),
        (methods, 2, 1),
        (methods, 3, 2),
        (methods, 4, 2),
        ("PXD009850/B5801_rep2.wiff", 0, 2),
        ("PXD009850/B5801_rep2.wiff", 2, 2),
    ] {
        for (s, n) in sample_pairs(wiff, sample, 2000).unwrap_or_default() {
            let id = &s.native_id;
            assert_eq!(
                (s.ms_level, n.ms_level),
                (ms_level, ms_level.into()),
                "{wiff} {id}"
            );
            assert!(s.mz == n.mz && s.intensity == n.intensity, "{wiff} {id}");
            let selected = s.precursors.first().and_then(|p| p.selected_mz);
            assert_eq!(selected.is_some(), ms_level == 2, "{wiff} {id}");
            let difference = selected.unwrap_or(0.0) - n.precursor_mz.unwrap_or(0.0);
            assert!(difference.abs() < 1e-9, "{wiff} {id}: {difference}");
            let energy = s.precursors.first().and_then(|p| p.collision_energy);
            assert_eq!(energy, n.collision_energy.map(f64::abs), "{wiff} {id}");
        }
    }
}

/// The third sample names method 99 of 7; msconvert fails its run, too.
#[test]
fn a_sample_of_an_unknown_method_is_refused() {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/sciex/edited/tableMethod99.wiff");
    if !path.is_file() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return;
    }
    let mut native = SciexDataset::open(&path).unwrap();
    let e = native.read_spectrum(2, 0).unwrap_err().to_string();
    assert!(e.contains("method"), "{e}");
    assert_eq!(native.read_spectrum(3, 0).unwrap().ms_level, 2);
    // the last two samples are MRM
    for run in [5, 6] {
        let s = native.read_spectrum(run, 0).unwrap();
        assert_eq!(s.extra["scan_type"], "MRM");
        assert!(s.precursor_mz.is_some() && !s.mz.is_empty());
    }
}
