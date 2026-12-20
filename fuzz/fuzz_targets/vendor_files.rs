#![no_main]
//! Fuzzes the single-file vendor readers through `rawbridge::open`: the input is written as a
//! file and every spectrum is read. The first byte picks the extension (Thermo `.raw`,
//! Shimadzu `.lcd`, SCIEX `.wiff`); content detection picks the reader. Directory formats
//! (Waters, Agilent, Bruker) are covered by the mutation tests in crates/rawbridge-robustness
//! and by `vendor_decoders`.
use libfuzzer_sys::fuzz_target;
use std::io::Write;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() || data.len() > 4 * 1024 * 1024 {
        return;
    }
    let suffix = match data[0] % 3 {
        0 => ".raw",
        1 => ".lcd",
        _ => ".wiff",
    };
    let Ok(mut file) = tempfile::Builder::new().suffix(suffix).tempfile() else {
        return;
    };
    if file.write_all(&data[1..]).is_err() || file.flush().is_err() {
        return;
    }
    if let Ok(run) = rawbridge::open(file.path()) {
        for i in 0..run.len().min(64) {
            let _ = run.get(i);
        }
    }
});
