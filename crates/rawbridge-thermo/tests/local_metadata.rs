mod support;
use rawbridge_thermo::RawFileReader;

// Public MassIVE MSV000098979 (Fusion Lumos, RNA oligonucleotides, negative mode).
#[test]
#[ignore = "requires the public MSV000098979 fixture"]
fn local_metadata_regressions() {
    let large = support::public(
        "THERMO_LARGE_RAW",
        "MSV000098979",
        "A_1_neg_2100u15c_BEH130_18Jul2025.raw",
    );
    // `faims_voltage_on` below is read off the trailer record, so this asks
    // for the records.
    let raw = RawFileReader::open_path_with(&large, rawbridge_thermo::OpenOptions::with_records())
        .unwrap();
    assert_eq!(raw.num_scans, 5445);
    let mut source = std::fs::File::open(&large).unwrap();
    let mut scans = 0;
    let mut peaks = 0;
    for spectrum in rawbridge_thermo::try_iter_spectra(&raw, &mut source, false) {
        let spectrum = spectrum.unwrap();
        scans += 1;
        peaks += spectrum.mz.len();
        assert_eq!(
            spectrum.scan_mode,
            Some(rawbridge_thermo::ScanMode::Centroid)
        );
        assert_eq!(spectrum.faims_cv, None);
        assert_eq!(
            raw.scan_params(spectrum.scan_number)
                .unwrap()
                .faims_voltage_on(),
            Some(false)
        );
    }
    assert_eq!(scans, 5445);
    assert_eq!(peaks, 470235);
    assert_eq!(
        raw.scan_events
            .iter()
            .filter(|e| e.preamble.bytes[6] == 2)
            .count(),
        2000
    );
    assert!(raw.scan_events.iter().all(|e| e.coefficients.len() == 7));
}
