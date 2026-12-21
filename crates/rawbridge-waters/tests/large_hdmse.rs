//! A large HDMSe acquisition (250501_ZMM_KMI_sFtsk_2.raw, 1.9 GB, not committed) whose
//! function 1 stores 8-byte long-intensity records from scan 1086 on: before they were read,
//! that scan failed and every later scan of the function was read at a shifted offset ("the
//! position section does not decompress"). Skips when the file is missing.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use std::path::PathBuf;

use rawbridge_waters::WatersRawReader;
use rawbridge_waters::drift::parse_drift_index;
use rawbridge_waters::openreadout_core::FormatReader;

/// The home directory (`HOME`, or `USERPROFILE` on Windows); `None` when neither is set.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn large() -> Option<PathBuf> {
    let p = home()?.join(".cache/msconvert-rs/large/inputs/waters/250501_ZMM_KMI_sFtsk_2.raw");
    if p.join("_func001.ind").is_file() {
        Some(p)
    } else {
        require_fixtures::skip(format!("{} is missing", p.display()));
        None
    }
}

#[test]
fn long_intensity_records_keep_the_drift_index_aligned() {
    let Some(path) = large() else { return };
    let ind = std::fs::read(path.join("_func001.ind")).unwrap();
    let cdt = std::fs::metadata(path.join("_func001.cdt")).unwrap().len();
    let ix = parse_drift_index(&ind).unwrap();
    let last = ix.scans.last().unwrap();
    // The scans tile the .cdt exactly once the long-intensity bytes are counted.
    assert_eq!(last.offset + last.byte_len(), cdt);
    // Scan 1086 (index 1085) holds 48 bytes of long-intensity records in bins 44 to 47.
    let s = &ix.scans[1085];
    assert_eq!(s.long_values[44..48], [8, 8, 16, 16]);
    assert!(!s.unknown_nonzero);
}

#[test]
fn drift_bins_after_long_intensity_records_decode() {
    let Some(path) = large() else { return };
    let mut ds = WatersRawReader.open(&path).unwrap();
    let bins = 200u64;
    // Scan 1086 holds long-intensity records, 1087 was the first shifted scan, 2825 the last.
    for scan in [1086u64, 1087, 1109, 1110, 2825] {
        let mut points = 0usize;
        for bin in 0..bins {
            let k = ds
                .find_spectrum(1, (scan - 1) * bins + bin + 1)
                .unwrap()
                .unwrap();
            let sp = ds
                .read_spectrum(1, k)
                .unwrap_or_else(|e| panic!("function 1 scan {scan} bin {bin}: {e}"));
            points += sp.mz.len();
        }
        assert!(points > 0, "scan {scan} has no drift points");
    }
    // Function 1 scan 1086, bin 46: the intensity rises by 36650 at point 1184 of the bin,
    // beyond an i16 difference.
    let k = ds.find_spectrum(1, 1085 * bins + 46 + 1).unwrap().unwrap();
    let sp = ds.read_spectrum(1, k).unwrap();
    assert!(sp.intensity.iter().any(|&v| v > 32767.0));
}
