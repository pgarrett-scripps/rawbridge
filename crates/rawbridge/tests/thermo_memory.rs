//! What the msconvert layer keeps of a Thermo run beside the reader's own tables: no trailer
//! records (7.8 KB a scan before) and no native IDs. The heap comes from a counting global
//! allocator, so this file holds one test only.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use peak_alloc::PeakAlloc;
use rawbridge::adapters::thermo::ReaderThermo;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_thermo::RawFileReader;
use std::path::PathBuf;

#[global_allocator]
static HEAP: PeakAlloc = PeakAlloc;

#[test]
fn a_run_keeps_little_per_scan() {
    let path = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/thermo/PXD003558/SILAC_1.raw");
    if !path.exists() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return;
    }
    let before = HEAP.current_usage();
    let raw = RawFileReader::open_path(&path).unwrap();
    let scans = raw.num_scans as usize;
    let reader = HEAP.current_usage() - before;
    drop(raw);

    let before = HEAP.current_usage();
    HEAP.reset_peak_usage();
    let run = ReaderThermo
        .read(path.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let peak = HEAP.peak_usage() - before;
    let open = HEAP.current_usage() - before;
    let list = run.run.spectrum_list_ptr.clone().unwrap();
    for i in (0..list.size()).step_by(20) {
        list.spectrum(i, true).unwrap();
    }
    let read = HEAP.current_usage() - before;
    println!("{scans} scans: reader {reader}, open {open} (peak {peak}), read {read} bytes");
    assert!(open - reader < 80 * scans, "{open} - {reader} bytes kept");
    assert!(
        peak - reader < 160 * scans,
        "{peak} - {reader} bytes at the peak"
    );
    // cached precursor spectra, not one record per scan read
    assert!(read - open < 2_000_000, "{read} - {open} bytes kept");
}
