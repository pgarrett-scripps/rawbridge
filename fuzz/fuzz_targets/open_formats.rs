#![no_main]
//! Fuzzes the open-format readers: rawbridge_formats::mzml (from a temp file) and rawbridge_formats::mgf (in memory).
//! The first byte selects the format; the rest is the file content.
use libfuzzer_sys::fuzz_target;
use rawbridge_msdata::model::MSData;
use std::io::{Cursor, Write};

fn touch_spectra(msd: &MSData) {
    if let Some(list) = msd.run.spectrum_list_ptr.clone() {
        for i in 0..list.size().min(64) {
            let _ = list.spectrum(i, true);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if data.is_empty() || data.len() > 1024 * 1024 {
        return;
    }
    let body = &data[1..];
    if data[0] & 1 == 0 {
        let Ok(mut file) = tempfile::Builder::new().suffix(".mzML").tempfile() else {
            return;
        };
        if file.write_all(body).is_ok()
            && file.flush().is_ok()
            && let Ok(msd) = rawbridge_formats::mzml::read::read_mzml(file.path())
        {
            touch_spectra(&msd);
        }
    } else if let Ok(msd) = rawbridge_formats::mgf::read_mgf("fuzz.mgf", Box::new(Cursor::new(body.to_vec()))) {
        touch_spectra(&msd);
    }
});
