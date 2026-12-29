//! Opening an ion mobility run keeps nothing per drift spectrum: a run can have 12 million, and a
//! native ID for each took 3.4 GB. The heap comes from a counting global allocator, so this file
//! holds one test only.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use peak_alloc::PeakAlloc;
use rawbridge::adapters::agilent::ReaderAgilent;
use rawbridge::adapters::waters::ReaderWaters;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use std::path::{Path, PathBuf};

#[global_allocator]
static HEAP: PeakAlloc = PeakAlloc;

/// Heap kept by the open run, and its number of spectra.
fn kept(reader: &dyn Reader, path: &Path, combined: bool) -> (usize, usize) {
    let config = ReaderConfig {
        combine_ion_mobility_spectra: combined,
        ..Default::default()
    };
    let before = HEAP.current_usage();
    let run = reader
        .read(path.to_str().unwrap(), &[], 0, &config)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let kept = HEAP.current_usage().saturating_sub(before);
    let list = run.run.spectrum_list_ptr.unwrap();
    (kept, list.size())
}

#[test]
fn opening_keeps_nothing_per_drift_spectrum() {
    let waters = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/waters_fixtures/PXD028735_SynaptXS_DDA.raw");
    let agilent = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data/ImsSynthCCS.d");
    let runs: [(&dyn Reader, PathBuf); 2] = [(&ReaderWaters, waters), (&ReaderAgilent, agilent)];
    for (reader, path) in runs {
        if !path.exists() {
            require_fixtures::skip(format!("missing {}", path.display()));
            continue;
        }
        // the first read also fills the process-wide tables
        kept(reader, &path, true);
        let (combined, blocks) = kept(reader, &path, true);
        let (single, spectra) = kept(reader, &path, false);
        let more = single.saturating_sub(combined);
        println!(
            "{}: {spectra} spectra of {blocks} blocks, {more} bytes more",
            path.display()
        );
        assert!(spectra >= 50 * blocks, "{spectra} spectra, {blocks} blocks");
        assert!(
            more < 2 * spectra,
            "{}: {more} bytes more for {spectra} spectra than for {blocks}",
            path.display()
        );
    }
}
