#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| rawbridge_bruker_tdf_fuzz::schema_calibration(data));
