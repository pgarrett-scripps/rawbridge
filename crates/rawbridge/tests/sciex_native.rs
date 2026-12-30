//! The library and the native reader `SciexDataset` give the same m/z for a SCIEX spectrum, the one the
//! file states, where msconvert's differs (docs/differences/reader-sciex.md). The files are public
//! and not in the repository; a test without its file is skipped.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge_sciex::SciexDataset;
use std::collections::HashMap;
use std::path::PathBuf;

/// Every spectrum of `wiff`'s first sample as (library, native), at most `limit`.
fn pairs(wiff: &str, limit: usize) -> Option<Vec<(rawbridge::Spectrum, rawbridge_core::Spectrum)>> {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/sciex")
        .join(wiff);
    if !path.is_file() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    let mut native = SciexDataset::open(&path).unwrap();
    let count = native.runs()[0].scan_count.min(2 * limit as u64);
    let mut by_id: HashMap<_, _> = (0..count)
        .map(|i| native.read_spectrum(0, i).unwrap())
        .map(|s| (s.native_id.clone().unwrap(), s))
        .collect();
    let run = rawbridge::open(&path).unwrap();
    let pairs: Vec<_> = run
        .spectra()
        .take(limit)
        .map(Result::unwrap)
        .filter_map(|s| {
            let n = by_id.remove(&s.native_id)?;
            Some((s, n))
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
