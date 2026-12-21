#![no_main]
//! Fuzzes the `--filter` string parser (rawbridge-filters factory) on the tiny example run.
use libfuzzer_sys::fuzz_target;
use rawbridge_msdata::model::{MSData, examples};

fuzz_target!(|data: &[u8]| {
    if data.len() > 65536 {
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    if rawbridge_filters::wrap(&mut msd, text).is_ok()
        && let Some(list) = msd.run.spectrum_list_ptr.clone()
    {
        for i in 0..list.size().min(16) {
            let _ = list.spectrum(i, true);
        }
    }
});
