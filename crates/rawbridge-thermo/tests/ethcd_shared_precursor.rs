//! EThcD events whose supplemental HCD reaction repeats the ETD precursor m/z.
//!
//! Peng et al. 2021 Herceptin acquisitions (lysC scan 1719, filter
//! `FTMS + c NSI d sa Full ms2 449.3022@etd150.00 449.3022@hcd27.00`;
//! chymo scan 1335, the same shape at 887.3957). The
//! files are large and not redistributed here: set `RAWBRIDGE_ETHCD_DIR` to
//! the directory holding them and run with `--ignored`.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use rawbridge_thermo::{Activation, RawFileReader};
use std::path::PathBuf;

fn fixture(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("RAWBRIDGE_ETHCD_DIR")?).join(name);
    path.exists().then_some(path)
}

#[test]
#[ignore = "requires the Peng2021 Herceptin RAW files in RAWBRIDGE_ETHCD_DIR"]
fn shared_precursor_ethcd_is_ethcd() {
    let mut checked = 0;
    for (name, scan, mz) in [
        ("Peng2021_Herceptin_lysC.raw", 1719u32, 449.3022),
        ("Peng2021_Herceptin_chymo.raw", 1335, 887.3957),
    ] {
        let Some(path) = fixture(name) else {
            require_fixtures::skip(format!("{name}: not in RAWBRIDGE_ETHCD_DIR"));
            continue;
        };
        let raw = RawFileReader::open_path(&path).unwrap();
        let idx = scan - raw.run_header.sample_info.first_scan_number;
        let event = &raw.scan_events[idx as usize];
        let [etd, hcd] = &event.reactions[..] else {
            panic!("{name} scan {scan}: expected two reactions");
        };
        assert_eq!((etd.unknown_long1, hcd.unknown_long1), (9, 11));
        assert_eq!(etd.precursor_mz.to_bits(), hcd.precursor_mz.to_bits());
        assert!((etd.precursor_mz - mz).abs() < 5e-5, "{name} scan {scan}");
        assert_eq!((etd.energy, hcd.energy), (150.0, 27.0));
        assert!(event.preamble.has_supplemental_activation());
        assert!(event.has_supplemental_reaction());
        assert_eq!(
            event.qualified_activation(raw.version),
            Some(Activation::EThcD),
            "{name} scan {scan}"
        );
        let meta = rawbridge_thermo::scan_metadata(&raw, idx).unwrap();
        assert_eq!(meta.precursor.unwrap().activation, Some(Activation::EThcD));
        checked += 1;
    }
    eprintln!("checked {checked} EThcD scans");
}
