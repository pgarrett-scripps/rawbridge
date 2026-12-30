//! Independent ProteoWizard acquisition regressions, required by CI.
use rawbridge_thermo::{Activation, RawFileReader, ScanMode};
use std::{fs::File, io::Cursor, path::PathBuf};

fn fixture(name: &str) -> PathBuf {
    let root =
        PathBuf::from(std::env::var("THERMO_PUBLIC_CORPUS").expect("set THERMO_PUBLIC_CORPUS"));
    let root = if root.is_absolute() {
        root
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(root)
    };
    root.join(name)
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn qualified_activation_uses_reaction_tags_not_identical_preambles() {
    let etd = RawFileReader::open_path(fixture("BSA-FT-ETD.raw")).unwrap();
    let hcd = RawFileReader::open_path(fixture("BSA-FT-HCD.raw")).unwrap();
    assert_eq!(
        etd.scan_events[0].preamble.bytes,
        hcd.scan_events[0].preamble.bytes
    );
    for (raw, name, activation, cv, token) in [
        (&etd, "BSA-FT-ETD", Activation::ETD, "MS:1000598", "@etd"),
        (&hcd, "BSA-FT-HCD", Activation::HCD, "MS:1000422", "@hcd"),
    ] {
        let reference = std::fs::read_to_string(fixture(&format!("{name}.mzML"))).unwrap();
        assert!(reference.contains(cv));
        assert!(reference.contains(token));
        let meta = rawbridge_thermo::scan_metadata(raw, 0).unwrap();
        assert_eq!(
            meta.precursor.as_ref().unwrap().activation,
            Some(activation)
        );
        assert!(meta.precursor.unwrap().master_scan_number.is_none());
        assert!(meta.filter.unwrap().contains(token));
    }
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn strict_paths_propagate_decode_errors_and_label_centroids() {
    let path = fixture("BSA-FT-HCD.raw");
    let raw = RawFileReader::open_path(&path).unwrap();
    assert_eq!(
        rawbridge_thermo::scan_metadata(&raw, 0).unwrap().scan_mode,
        Some(ScanMode::Profile)
    );
    let spectrum =
        rawbridge_thermo::try_extract_spectrum(&raw, &mut File::open(&path).unwrap(), 0, false)
            .unwrap();
    assert_eq!(spectrum.scan_mode, Some(ScanMode::Centroid));
    assert!(!spectrum.mz.is_empty());
    assert!(rawbridge_thermo::try_extract_spectrum(
        &raw,
        &mut Cursor::new(Vec::<u8>::new()),
        0,
        false
    )
    .is_err());
    assert!(rawbridge_thermo::try_extract_spectrum(
        &raw,
        &mut File::open(&path).unwrap(),
        1,
        false
    )
    .is_err());
    let results: Vec<_> =
        rawbridge_thermo::try_iter_spectra(&raw, &mut Cursor::new(Vec::<u8>::new()), false)
            .collect();
    assert_eq!(results.len(), raw.num_scans as usize);
    assert!(results.iter().all(Result::is_err));
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn unknown_activation_tags_stay_unknown() {
    let path = fixture("BSA-FT-HCD.raw");
    let mut raw = RawFileReader::open_path(&path).unwrap();
    raw.scan_events[0].reactions[0].unknown_long1 = 999;
    assert!(rawbridge_thermo::scan_metadata(&raw, 0)
        .unwrap()
        .precursor
        .unwrap()
        .activation
        .is_none());
    // an activation without a known token: no filter string
    assert_eq!(raw.scan_filter(1), None);
    raw.scan_events[0].reactions[0].unknown_long1 = 11;
    std::sync::Arc::make_mut(&mut raw.scan_events[0].preamble.bytes)[6] = 3;
    let meta = rawbridge_thermo::scan_metadata(&raw, 0).unwrap();
    assert_eq!(meta.ms_level, 3);
    assert!(meta.precursor.is_some());
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn profile_requires_calibration_and_strict_metadata_requires_an_event() {
    let path = fixture("BSA-FT-HCD.raw");
    let mut raw = RawFileReader::open_path(&path).unwrap();
    let profile =
        rawbridge_thermo::try_extract_spectrum(&raw, &mut File::open(&path).unwrap(), 0, true)
            .unwrap();
    assert_eq!(profile.scan_mode, Some(ScanMode::Profile));
    assert!(!profile.mz.is_empty());
    raw.scan_events[0].coefficients.clear();
    assert!(
        rawbridge_thermo::try_extract_spectrum(&raw, &mut File::open(&path).unwrap(), 0, true)
            .is_err()
    );
    raw.scan_events.clear();
    assert!(rawbridge_thermo::try_extract_spectrum(
        &raw,
        &mut File::open(&path).unwrap(),
        0,
        false
    )
    .is_err());
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn multiple_reactions_and_offset_isolation_are_preserved() {
    let path = fixture("FT-HCD-MSX.raw");
    let raw = RawFileReader::open_path(&path).unwrap();
    let expected = [522.987607, 698.067188, 502.978512, 768.099021];
    assert_eq!(raw.scan_events[0].reactions.len(), expected.len());
    for (reaction, expected) in raw.scan_events[0].reactions.iter().zip(expected) {
        assert!((reaction.precursor_mz - expected).abs() < 1e-9);
        assert_eq!(reaction.unknown_double, 5.0);
    }
    // The precursor describes the first multiplexed reaction.
    let precursor = rawbridge_thermo::scan_metadata(&raw, 0)
        .unwrap()
        .precursor
        .unwrap();
    assert!((precursor.target_mz.unwrap() - expected[0]).abs() < 1e-9);
    let raw =
        RawFileReader::open_path(fixture("IsolationMzOffset-ReportedMassOffset.raw")).unwrap();
    let precursor = rawbridge_thermo::scan_metadata(&raw, 0)
        .unwrap()
        .precursor
        .unwrap();
    assert!((precursor.target_mz.unwrap() - 379.7113342285156).abs() < 1e-9);
    assert!((precursor.selected_mz.unwrap() - 384.7153374006682).abs() < 1e-9);
    // Variable-length event streams open and decode every event in step.
    for (name, levels) in [
        ("IT-HCD-SPS.raw", &[3u8][..]),
        ("source_cid_test_3scans.raw", &[2, 2, 2][..]),
    ] {
        let raw = RawFileReader::open_path(fixture(name)).unwrap();
        let decoded: Vec<u8> = raw
            .scan_events
            .iter()
            .map(|event| event.preamble.bytes[6])
            .collect();
        assert_eq!(decoded, levels, "{name}");
    }
}

#[test]
#[ignore = "requires normalized public references, run by CI"]
fn full_precision_arrays_match_independent_proteowizard_references() {
    use std::io::Read;
    fn u32_value(reader: &mut impl Read) -> u32 {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes).unwrap();
        u32::from_le_bytes(bytes)
    }
    fn f64_value(reader: &mut impl Read) -> f64 {
        let mut bytes = [0; 8];
        reader.read_exact(&mut bytes).unwrap();
        f64::from_le_bytes(bytes)
    }
    // Spectra msconvert writes for each file: every scan, except the 14 SIM
    // scans of the LTQ Velos file, which it writes as chromatograms instead.
    // The two ion-trap files carry ITMS profile scans, the FT files FTMS ones.
    // Scans stored as profile only, skipped in the centroid comparison.
    let mut picked_profile_scans = 0;
    for (name, written) in [
        ("BSA-FT-ETD", None),
        ("BSA-FT-HCD", None),
        ("FT-HCD-MSX", None),
        ("IsolationMzOffset-ReportedMassOffset", None),
        ("IT-HCD-SPS", None),
        ("090701-LTQVelos-unittest-01", Some(85)),
    ] {
        let path = fixture(&format!("{name}.raw"));
        let raw = RawFileReader::open_path(&path).unwrap();
        for profile in [false, true] {
            let suffix = if profile { "" } else { "-centroid" };
            let mut reference = File::open(fixture(&format!("{name}{suffix}.arrays"))).unwrap();
            let spectra = u32_value(&mut reference);
            assert_eq!(spectra, written.unwrap_or(raw.num_scans), "{name}");
            for _ in 0..spectra {
                let idx = u32_value(&mut reference);
                let level = u32_value(&mut reference);
                let rt = f64_value(&mut reference);
                let count = u32_value(&mut reference) as usize;
                let arrays = rawbridge_thermo::try_extract_spectrum_arrays(
                    &raw,
                    &mut File::open(&path).unwrap(),
                    idx,
                    profile,
                )
                .unwrap();
                assert_eq!(arrays.metadata.ms_level, level, "{name} scan {idx}");
                assert!(
                    (arrays.metadata.retention_time_min - rt).abs() < 1e-6,
                    "{name} scan {idx} RT"
                );
                let pairs: Vec<_> = (0..count)
                    .map(|_| (f64_value(&mut reference), f64_value(&mut reference)))
                    .filter(|(_, intensity)| !profile || *intensity != 0.0)
                    .collect();
                // A scan stored as profile only, with no centroid list of its
                // own: msconvert's centroid reference holds its peak picking.
                if !profile
                    && arrays.metadata.scan_mode == Some(ScanMode::Profile)
                    && arrays.mz.is_empty()
                {
                    picked_profile_scans += 1;
                    continue;
                }
                // Zero-intensity profile points are compared on neither side:
                // msconvert pads FTMS profile chunks with zeros this crate
                // does not emit, while ITMS profiles carry their zeros on both.
                let ours: Vec<(f64, f64)> = arrays
                    .mz
                    .iter()
                    .copied()
                    .zip(arrays.intensity.iter().copied())
                    .filter(|(_, intensity)| !profile || *intensity != 0.0)
                    .collect();
                assert_eq!(
                    ours.len(),
                    pairs.len(),
                    "{name} scan {idx} profile={profile}"
                );
                for (peak, ((our_mz, our_intensity), (mz, intensity))) in
                    ours.into_iter().zip(pairs).enumerate()
                {
                    assert!(
                        (our_mz - mz).abs() <= f64::from(f32::EPSILON) * mz.abs(),
                        "{name} scan {idx} peak {peak} profile={profile} mz {our_mz} != {mz}"
                    );
                    assert!((our_intensity - intensity).abs() <= f64::from(f32::EPSILON) * intensity.abs().max(1.0), "{name} scan {idx} peak {peak} profile={profile} intensity {our_intensity} != {intensity}");
                }
            }
        }
    } // The IT-HCD-SPS scan and the 43 LTQ Velos profile scans; no FT scan.
    assert_eq!(picked_profile_scans, 44);
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn failures_retain_scan_offsets_categories_and_io_sources() {
    use rawbridge_thermo::{ErrorKind, Operation};
    let path = fixture("BSA-FT-HCD.raw");
    let raw = RawFileReader::open_path(&path).unwrap();
    let error = rawbridge_thermo::try_extract_spectrum_arrays(&raw, &mut Cursor::new([]), 0, false)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Corrupt);
    let context = error.context().unwrap();
    assert_eq!(context.operation, Operation::DecodeSpectrum);
    assert_eq!(context.scan_index, Some(0));
    assert_eq!(context.scan_number, Some(1));
    assert!(context.byte_offset.is_some_and(|offset| offset > 0));
    assert!(matches!(
        error.root_cause(),
        rawbridge_thermo::Error::UnexpectedEof { .. } | rawbridge_thermo::Error::Io(_)
    ));
    let invalid = rawbridge_thermo::try_extract_spectrum_arrays(
        &raw,
        &mut File::open(&path).unwrap(),
        u32::MAX,
        false,
    )
    .unwrap_err();
    assert_eq!(invalid.kind(), ErrorKind::InvalidInput);
    assert_eq!(invalid.context().unwrap().scan_index, Some(u32::MAX));
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn faims_requires_explicit_enablement_and_preserves_active_zero() {
    use rawbridge_thermo::generic_data::GenericValue;
    let mut raw = RawFileReader::open_path_with(
        fixture("BSA-FT-HCD.raw"),
        rawbridge_thermo::OpenOptions::with_records(),
    )
    .unwrap();
    for (enabled, voltage, expected) in [
        (Some(GenericValue::Bool(false)), 0.0, None),
        (Some(GenericValue::Bool(false)), -45.0, None),
        (Some(GenericValue::Bool(true)), 0.0, Some(0.0)),
        (Some(GenericValue::Bool(true)), -45.0, Some(-45.0)),
        (Some(GenericValue::Bool(true)), f64::NAN, None),
        (Some(GenericValue::String(" On ".into())), 0.0, Some(0.0)),
        (Some(GenericValue::String("Off".into())), -45.0, None),
        (Some(GenericValue::String("not on".into())), -45.0, None),
        (None, -45.0, None),
    ] {
        let params = &mut raw.scan_parameters[0].values;
        params.retain(|(key, _)| !matches!(&**key, "FAIMS CV:" | "FAIMS Voltage On:"));
        params.push(("FAIMS CV:".into(), GenericValue::Float64(voltage)));
        if let Some(enabled) = enabled {
            params.push(("FAIMS Voltage On:".into(), enabled));
        }
        // Decoding reads the compact trailer row, taken out of the record
        // while the file was opened, so an edited record reaches it the way
        // the open loop puts it there.
        raw.scan_trailers[0] = rawbridge_thermo::ScanTrailer::from_params(
            &rawbridge_thermo::ScanParams(&raw.scan_parameters[0]),
        );
        assert_eq!(
            rawbridge_thermo::scan_metadata(&raw, 0).unwrap().faims_cv,
            expected
        );
    }
}

/// Every acquisition in the public corpus, decoded twice: once per scan into
/// a fresh record, once into two buffers reused across the whole file. The
/// reused path must produce the identical record, filter string and error.
#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn scan_index_entries_are_eighty_eight_bytes_apart_in_version_66_files() {
    // The scan index is read back to back from `scan_index_addr`, so the
    // entry size is the stride. Every public fixture is version 66, and in
    // each the bytes between the scan index and the trailer stream that
    // follows it are exactly `num_scans * 88`. 92 bytes, which this struct's
    // documentation claimed before, would overrun the trailer.
    for name in [
        "BSA-FT-ETD.raw",
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "IT-HCD-SPS.raw",
        "source_cid_test_3scans.raw",
    ] {
        let raw = RawFileReader::open_path(fixture(name)).unwrap();
        assert_eq!(raw.version, 66, "{name}");
        let header = &raw.run_header;
        let span = header
            .scan_trailer_addr
            .checked_sub(header.scan_index_addr)
            .unwrap_or_else(|| panic!("{name}: trailer does not follow the scan index"));
        assert_eq!(span, u64::from(raw.num_scans) * 88, "{name}");
        // The entries decoded at that stride are coherent: sequential
        // indices, non-decreasing start times, and each scan's packet ending
        // where the next one begins.
        for (position, entry) in raw.scan_index.iter().enumerate() {
            assert_eq!(u64::from(entry.index), position as u64, "{name}");
        }
        for pair in raw.scan_index.windows(2) {
            assert!(pair[1].start_time >= pair[0].start_time, "{name}");
            assert_eq!(
                pair[1].offset,
                pair[0].offset + u64::from(pair[0].data_size),
                "{name}"
            );
        }
    }
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn reused_buffers_decode_what_fresh_allocations_do() {
    for name in [
        "BSA-FT-ETD.raw",
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "IT-HCD-SPS.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "source_cid_test_3scans.raw",
    ] {
        let path = fixture(name);
        let raw = RawFileReader::open_path(&path).unwrap();
        let mut mz = Vec::new();
        let mut intensity = Vec::new();
        let mut filter = String::new();
        for include_profile in [false, true] {
            let mut fresh = File::open(&path).unwrap();
            let mut reused = File::open(&path).unwrap();
            for idx in 0..raw.num_scans {
                let expected =
                    rawbridge_thermo::try_extract_spectrum(&raw, &mut fresh, idx, include_profile);
                let header = rawbridge_thermo::try_extract_spectrum_into(
                    &raw,
                    &mut reused,
                    idx,
                    include_profile,
                    &mut mz,
                    &mut intensity,
                );
                match (expected, header) {
                    (Ok(record), Ok(header)) => {
                        assert_eq!(record.mz, mz, "{name} scan index {idx} m/z");
                        assert_eq!(record.intensity, intensity, "{name} scan index {idx}");
                        let rebuilt = header.into_record(mz.clone(), intensity.clone());
                        assert_eq!(
                            format!("{record:?}"),
                            format!("{rebuilt:?}"),
                            "{name} scan index {idx} record"
                        );
                    }
                    (Err(expected), Err(found)) => {
                        assert_eq!(expected.to_string(), found.to_string());
                        assert!(mz.is_empty() && intensity.is_empty());
                    }
                    (expected, found) => {
                        panic!("{name} scan index {idx}: {expected:?} vs {found:?}")
                    }
                }

                let scan_number = raw.run_header.sample_info.first_scan_number + idx;
                let rendered = raw.scan_filter_into(scan_number, &mut filter);
                match raw.scan_filter(scan_number) {
                    Some(owned) => {
                        assert!(rendered, "{name} scan {scan_number}");
                        assert_eq!(owned, filter, "{name} scan {scan_number} filter");
                    }
                    None => {
                        assert!(!rendered && filter.is_empty(), "{name} scan {scan_number}");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn one_handle_decodes_what_two_handles_do() {
    // The sequential reader holds the handle it parsed the file with, so a
    // caller does not open the same path twice. Same bytes in, same records
    // out, scan for scan.
    for name in [
        "BSA-FT-ETD.raw",
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "IT-HCD-SPS.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "source_cid_test_3scans.raw",
    ] {
        let path = fixture(name);
        let raw = RawFileReader::open_path(&path).unwrap();
        for include_profile in [false, true] {
            let mut two_handles = File::open(&path).unwrap();
            let expected =
                rawbridge_thermo::try_iter_spectra(&raw, &mut two_handles, include_profile);
            let found = rawbridge_thermo::iter_spectra_from_path(&path, include_profile).unwrap();
            assert_eq!(found.len(), raw.num_scans as usize, "{name}");
            let mut scans = 0;
            for (idx, (expected, found)) in expected.zip(found).enumerate() {
                scans += 1;
                match (expected, found) {
                    (Ok(expected), Ok(found)) => assert_eq!(
                        format!("{expected:?}"),
                        format!("{found:?}"),
                        "{name} scan index {idx}"
                    ),
                    (Err(expected), Err(found)) => {
                        assert_eq!(
                            expected.to_string(),
                            found.to_string(),
                            "{name} index {idx}"
                        )
                    }
                    (expected, found) => {
                        panic!("{name} scan index {idx}: {expected:?} vs {found:?}")
                    }
                }
            }
            assert_eq!(scans, raw.num_scans, "{name}");
        }

        // Reading by index through the owned handle, and into reused
        // buffers, agrees with the same scan read the existing way.
        let mut reader = rawbridge_thermo::SpectrumReader::open(&path).unwrap();
        assert_eq!(reader.len(), raw.num_scans as usize);
        assert_eq!(reader.path(), path);
        assert_eq!(reader.raw().num_scans, raw.num_scans);
        let mut handle = File::open(&path).unwrap();
        let mut mz = Vec::new();
        let mut intensity = Vec::new();
        // Back to front: the buffer suits a forward read, the index must not.
        for idx in (0..raw.num_scans).rev() {
            let expected = rawbridge_thermo::try_extract_spectrum(&raw, &mut handle, idx, false);
            let header = reader.read_spectrum_into(idx, false, &mut mz, &mut intensity);
            match (expected, header) {
                (Ok(expected), Ok(header)) => {
                    let found = header.into_record(mz.clone(), intensity.clone());
                    assert_eq!(
                        format!("{expected:?}"),
                        format!("{found:?}"),
                        "{name} {idx}"
                    );
                }
                (Err(expected), Err(found)) => {
                    assert_eq!(expected.to_string(), found.to_string(), "{name} {idx}");
                    assert!(mz.is_empty() && intensity.is_empty());
                }
                (expected, found) => panic!("{name} scan index {idx}: {expected:?} vs {found:?}"),
            }
        }
    }
}

/// The instrument status log of every public fixture decodes, and each scan
/// sees the last record written at or before its own start time.
///
/// The header is not at the record address (upstream OpenTFRaw e5f4aff).
#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn the_instrument_status_log_decodes_on_every_public_fixture() {
    for name in [
        "BSA-FT-ETD.raw",
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "IT-HCD-SPS.raw",
        "source_cid_test_3scans.raw",
    ] {
        let raw = RawFileReader::open_path_with(
            fixture(name),
            rawbridge_thermo::OpenOptions::with_records(),
        )
        .unwrap();
        assert_eq!(raw.status_log_error(), None, "{name}");
        // Every record the run header declares, with the schema the log's own
        // header gives, and no empty schema passing as a decoded log.
        assert_eq!(
            raw.inst_log.len(),
            raw.run_header.sample_info.inst_log_length as usize,
            "{name}"
        );
        assert!(!raw.inst_log.is_empty(), "{name}");
        assert!(!raw.inst_log_header.fields.is_empty(), "{name}");
        for record in &raw.inst_log {
            assert!(record.time.is_finite(), "{name}");
            assert_eq!(
                record.record.values.len(),
                raw.inst_log_header.fields.len(),
                "{name} at {}",
                record.time
            );
        }

        // The time axis is a non-decreasing run of the log.
        let axis = &raw.inst_log[raw.inst_log_time_axis.clone()];
        assert!(!axis.is_empty(), "{name}");
        assert!(
            axis.windows(2).all(|w| w[0].time <= w[1].time),
            "{name}: time axis is not monotonic"
        );

        let first = raw.run_header.sample_info.first_scan_number;
        let last = raw.run_header.sample_info.last_scan_number;
        let mut with_status = 0;
        for scan in first..=last {
            let rt = raw.scan_index[(scan - first) as usize].start_time;
            match raw.status_log_record(scan) {
                Ok(record) => {
                    with_status += 1;
                    assert!(
                        f64::from(record.time) <= rt + f64::EPSILON,
                        "{name} scan {scan} sees a later record"
                    );
                    // The typed view reads the same record.
                    assert!(raw.status_log_entry(scan).is_ok(), "{name} scan {scan}");
                }
                // A scan acquired before the first record has none; a scan
                // number in range is never any other error.
                Err(error) => assert_eq!(
                    error.to_string(),
                    rawbridge_thermo::Error::InvalidScanNumber(scan).to_string(),
                    "{name} scan {scan}"
                ),
            }
        }
        assert!(with_status > 0, "{name}");
        // Out of range is out of range, with or without a status log.
        assert!(raw.status_log_record(u32::MAX).is_err(), "{name}");
    }
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn dropping_the_per_scan_records_decodes_the_same_spectra() {
    // A reader leaves the per-scan trailer and instrument-log records
    // unparsed unless asked for them, which is what makes a concurrent
    // five-file search hold hundreds of megabytes less. Everything decoding
    // reads from a trailer record is taken out while the file is opened, so
    // every scan's metadata, filter string and peak arrays must come out
    // byte for byte as they do with the records kept.
    use rawbridge_thermo::ErrorKind;
    for name in [
        "BSA-FT-ETD.raw",
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "IT-HCD-SPS.raw",
        "source_cid_test_3scans.raw",
    ] {
        let path = fixture(name);
        let kept =
            RawFileReader::open_path_with(&path, rawbridge_thermo::OpenOptions::with_records())
                .unwrap();
        // The plain open is the dropped one: that is the default.
        let dropped = RawFileReader::open_path(&path).unwrap();
        assert!(!kept.scan_parameters.is_empty(), "{name}");
        assert!(dropped.scan_parameters.is_empty(), "{name}");
        assert!(dropped.inst_log.is_empty(), "{name}");
        // Asking a reader for records it was not given does not look like a
        // record without the field: it says so.
        let first = kept.run_header.sample_info.first_scan_number;
        let not_kept = dropped.scan_params(first).unwrap_err();
        assert_eq!(not_kept.kind(), ErrorKind::InvalidInput, "{name}");
        assert!(not_kept.to_string().contains("were not kept"), "{name}");
        assert!(dropped.scan_parameters(first).is_err(), "{name}");
        assert!(dropped.status_log_entry(first).is_err(), "{name}");
        assert!(dropped.inst_log_record(first).is_err(), "{name}");
        assert!(dropped.status_log_record(first).is_err(), "{name}");
        // The status log's layout is still read and still checked when its
        // records are not kept: only the records are missing.
        assert_eq!(dropped.status_log_error(), None, "{name}");
        assert_eq!(
            dropped.inst_log_header.fields.len(),
            kept.inst_log_header.fields.len(),
            "{name}"
        );
        // With the records, a scan that is not there is a scan number error,
        // not a missing stream.
        assert!(kept.scan_params(first).is_ok(), "{name}");
        assert_eq!(
            kept.scan_params(u32::MAX).unwrap_err().kind(),
            ErrorKind::InvalidInput,
            "{name}"
        );
        assert!(
            !kept
                .scan_params(u32::MAX)
                .unwrap_err()
                .to_string()
                .contains("were not kept"),
            "{name}"
        );
        // The compact table is there either way, and is the same table.
        assert_eq!(kept.scan_trailers.len(), kept.num_scans as usize, "{name}");
        assert_eq!(kept.scan_trailers, dropped.scan_trailers, "{name}");
        assert_eq!(
            dropped.scan_parameters_header.fields.len(),
            kept.scan_parameters_header.fields.len(),
            "{name}"
        );

        // A record read on demand is the kept one, in any order of scans.
        let mut source = std::io::BufReader::new(File::open(&path).unwrap());
        for scan_number in (kept.run_header.sample_info.first_scan_number
            ..=kept.run_header.sample_info.last_scan_number)
            .rev()
        {
            let read = dropped
                .read_scan_parameters(&mut source, scan_number)
                .unwrap();
            let expected = kept.scan_parameters(scan_number).unwrap();
            let decoded = read.decode().unwrap();
            assert_eq!(format!("{decoded:?}"), format!("{expected:?}"), "{name}");
            for (label, _) in &expected.values {
                let (one, kept) = (read.get(label), expected.get(label));
                assert_eq!(
                    format!("{one:?}"),
                    format!("{:?}", kept.cloned()),
                    "{label}"
                );
            }
            assert!(read.get("no such field").is_none());
        }
        for outside in [first.wrapping_sub(1), first + kept.num_scans, u32::MAX] {
            assert!(
                dropped.read_scan_parameters(&mut source, outside).is_err(),
                "{name} scan {outside}"
            );
        }

        for scan_number in kept.run_header.sample_info.first_scan_number
            ..=kept.run_header.sample_info.last_scan_number
        {
            assert_eq!(
                kept.scan_filter(scan_number),
                dropped.scan_filter(scan_number),
                "{name} scan {scan_number}"
            );
            assert_eq!(
                kept.source_cid_energy_ev(scan_number),
                dropped.source_cid_energy_ev(scan_number),
                "{name} scan {scan_number}"
            );
            assert_eq!(
                kept.source_cid_energy_source(scan_number),
                dropped.source_cid_energy_source(scan_number),
                "{name} scan {scan_number}"
            );
        }
        for idx in 0..kept.num_scans {
            assert_eq!(
                format!("{:?}", rawbridge_thermo::scan_metadata(&kept, idx)),
                format!("{:?}", rawbridge_thermo::scan_metadata(&dropped, idx)),
                "{name} scan index {idx}"
            );
        }
        for include_profile in [false, true] {
            let mut with_records = rawbridge_thermo::SpectrumReader::open_with(
                &path,
                rawbridge_thermo::OpenOptions::with_records(),
            )
            .unwrap();
            let mut without = rawbridge_thermo::SpectrumReader::open(&path).unwrap();
            for idx in 0..kept.num_scans {
                let expected = with_records.read_spectrum(idx, include_profile);
                let found = without.read_spectrum(idx, include_profile);
                match (expected, found) {
                    (Ok(expected), Ok(found)) => assert_eq!(
                        format!("{expected:?}"),
                        format!("{found:?}"),
                        "{name} scan index {idx}"
                    ),
                    (Err(expected), Err(found)) => assert_eq!(
                        expected.to_string(),
                        found.to_string(),
                        "{name} scan index {idx}"
                    ),
                    (expected, found) => {
                        panic!("{name} scan index {idx}: {expected:?} vs {found:?}")
                    }
                }
            }
        }
    }
}

// ProteoWizard's public LTQ Velos test acquisition (format 64), from
// Reader_Thermo_Test.data.tar.bz2 at the pinned revision. Every seventh scan
// is a three-range SIM scan whose packet stores one peak list per range. The
// expected intensities are msconvert 3.0.26121's `SIM SIC 433`, `649` and
// `677` chromatograms (090701-LTQVelos-unittest-01.mzML in the same archive):
// one point per SIM scan, the summed intensity of that range.
#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn multi_range_sim_scans_decode_one_peak_list_per_range() {
    let path = fixture("090701-LTQVelos-unittest-01.raw");
    let raw = RawFileReader::open_path(&path).unwrap();
    assert_eq!(raw.num_scans, 99);
    let ranges = [(428.0, 438.0), (646.5, 651.5), (669.5, 684.5)];
    let expected: [[f64; 14]; 3] = [
        [
            1945253.375,
            1263389.125,
            1428600.375,
            1346423.875,
            1957912.75,
            2085732.5,
            1720737.125,
            1335181.125,
            2205693.0,
            1508961.625,
            967122.125,
            2000602.875,
            1200835.875,
            1568452.125,
        ],
        [
            130079.0469,
            136874.7656,
            164648.2969,
            117920.7812,
            128148.2734,
            180312.3438,
            133016.875,
            111025.0859,
            211023.9844,
            170147.3594,
            162665.5312,
            176009.5781,
            367138.7188,
            172288.3438,
        ],
        [
            360994.75,
            498123.6562,
            594933.8125,
            211119.8281,
            216706.0156,
            305507.1562,
            247050.75,
            349492.75,
            547492.8125,
            238978.3281,
            942028.5625,
            345730.2188,
            485598.5625,
            348763.6875,
        ],
    ];
    let mut source = File::open(&path).unwrap();
    // Every scan decodes, on both the centroid and the profile path.
    for include_profile in [false, true] {
        for spectrum in rawbridge_thermo::try_iter_spectra(&raw, &mut source, include_profile) {
            spectrum.unwrap();
        }
    }
    let first = raw.run_header.sample_info.first_scan_number;
    // The scans msconvert leaves out of the spectrum list for its SIM
    // chromatograms: every seventh until 77, then one scan earlier.
    let sim = [7u32, 14, 21, 28, 35, 42, 49, 56, 63, 70, 77, 83, 90, 97];
    for (point, &scan) in sim.iter().enumerate() {
        let spectrum =
            rawbridge_thermo::try_extract_spectrum(&raw, &mut source, scan - first, false).unwrap();
        assert!(!spectrum.mz.is_empty(), "scan {scan}");
        // Peaks come back in file order: range by range, ascending.
        assert!(spectrum.mz.windows(2).all(|w| w[0] <= w[1]), "scan {scan}");
        for (range, &(lo, hi)) in ranges.iter().enumerate() {
            let sum: f64 = spectrum
                .mz
                .iter()
                .zip(&spectrum.intensity)
                .filter(|(&mz, _)| mz >= lo && mz <= hi)
                .map(|(_, &intensity)| f64::from(intensity))
                .sum();
            let want = expected[range][point];
            assert!(
                (sum - want).abs() <= want * 1e-6,
                "scan {scan} range {lo}-{hi}: {sum} against msconvert {want}"
            );
        }
        // No peak lies outside the three ranges.
        assert!(spectrum
            .mz
            .iter()
            .all(|&mz| ranges.iter().any(|&(lo, hi)| mz >= lo && mz <= hi)));
    }
}

#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn multiplexed_reactions_are_all_read() {
    let path = fixture("FT-HCD-MSX.raw");
    let raw = RawFileReader::open_path(&path).unwrap();
    let expected = [522.987607, 698.067188, 502.978512, 768.099021];
    assert_eq!(raw.scan_events[0].reactions.len(), expected.len());
    for (r, mz) in raw.scan_events[0].reactions.iter().zip(expected) {
        assert!((r.precursor_mz - mz).abs() < 1e-9);
        assert_eq!(r.unknown_double, 5.0);
    }
    // The precursor describes the first multiplexed reaction.
    let precursor = rawbridge_thermo::scan_metadata(&raw, 0)
        .unwrap()
        .precursor
        .unwrap();
    assert!((precursor.target_mz.unwrap() - expected[0]).abs() < 1e-9);
    assert!(RawFileReader::open_path(fixture("source_cid_test_3scans.raw")).is_ok());
}

/// The precursor of an MS3 scan is the ion isolated for its last stage, with that stage's window:
/// not the MS2 precursor. A value of another stage is left out.
#[test]
#[ignore = "requires downloaded public fixtures, run by CI"]
fn ms3_precursor_is_of_the_last_stage() {
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-3);

    // 599.77@hcd27.00 677.31@cid33.00, four SPS masses; the trailer has the MS2 isolation width
    // (2.5) and the HCD energy, both of the first stage.
    let raw = RawFileReader::open_path(fixture("IT-HCD-SPS.raw")).unwrap();
    let meta = rawbridge_thermo::scan_metadata(&raw, 0).unwrap();
    assert_eq!(meta.ms_level, 3);
    let p = meta.precursor.unwrap();
    assert!(near(p.target_mz, 677.31), "{p:?}");
    assert!(near(p.selected_mz, 677.31), "{p:?}");
    assert_eq!(p.isolation_width, Some(2.0));
    // the CID energy of the event; the trailer's 27 is the HCD stage's
    assert_eq!((p.collision_energy, p.ce_is_nce), (Some(33.0), false));
    assert_eq!(p.activation, Some(rawbridge_thermo::Activation::CID));
    assert_eq!(
        meta.filter.as_deref(),
        Some("ITMS + p NSI t Full ms3 599.77@hcd27.00 677.31@cid33.00 [107.00-605.00]")
    );

    // LTQ Velos, 433.19@cid35.00 583.41@cid35.00, no isolation width in the trailer.
    let raw = RawFileReader::open_path(fixture("090701-LTQVelos-unittest-01.raw")).unwrap();
    let p = rawbridge_thermo::scan_metadata(&raw, 4)
        .unwrap()
        .precursor
        .unwrap();
    assert!(near(p.target_mz, 583.4101), "{p:?}");
    assert!(near(p.selected_mz, 583.4101), "{p:?}");
    assert_eq!(p.isolation_width, None);
}
