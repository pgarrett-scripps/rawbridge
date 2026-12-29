//! The scans of a cut last cycle, which msconvert leaves out, are counted in `ReadReport::excluded`.
//! The expected numbers come from the scan index of each file (`SampleSubtree/Sample<n>/Idx`): its
//! records with data after the last whole cycle. The files are public and not in the repository
//! (see docs/differences/reader-sciex.md); a test without its file is skipped.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::PathBuf;

const CUT_CYCLE: &str = "SCIEX scans of an incomplete last cycle (msconvert leaves them out)";

/// The scans counted for `sample` (0-based) of `wiff`, and the spectra of the run.
fn cut_cycle(wiff: &str, sample: usize) -> Option<(Option<usize>, usize)> {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/sciex")
        .join(wiff);
    if !path.is_file() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    let mut settings = rawbridge::Settings::default();
    settings.sciex.sample = sample;
    let run = rawbridge::open_with(&path, &settings).unwrap_or_else(|e| panic!("{wiff}: {e}"));
    let counted = run.read_report().excluded.get(CUT_CYCLE).copied();
    Some((counted, run.len()))
}

#[test]
fn scans_of_a_cut_last_cycle_are_counted() {
    // 13768 records: 1059 cycles of 13 and one MS1 scan
    if let Some(got) = cut_cycle("MTBLS11360/Col-0-1_N.wiff", 0) {
        assert_eq!(got, (Some(1), 8489));
    }
    // 87965 records, all with data: 870 cycles of 101 and 95 scans
    if let Some(got) = cut_cycle("PXD066161/SWATH_mFPE_no_15.wiff", 0) {
        assert_eq!(got, (Some(95), 87870));
    }
    // several MRM experiments: 4195 records, 2097 cycles of 2 and one scan
    if let Some(got) = cut_cycle("MTBLS14720/e11.wiff", 0) {
        assert_eq!(got, (Some(1), 0));
    }
    // three periods, 564 records: 10 x 1, 10 x 2, 19 of 20 cycles of 27 and 21 scans
    if let Some((counted, _)) = cut_cycle("MTBLS143/51803_R014_SGP_PL_20121126.wiff", 1) {
        assert_eq!(counted, Some(21));
    }
}

#[test]
fn a_cut_cycle_without_data_is_not_counted() {
    // 110020 records, the last one (cycle 3550) without data
    let wiff = "PXD028735/LFQ_TTOF6600_DDA_Condition_A_Sample_Alpha_01.wiff";
    if let Some((counted, _)) = cut_cycle(wiff, 0) {
        assert_eq!(counted, None);
    }
}
