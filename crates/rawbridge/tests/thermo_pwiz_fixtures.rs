//! Reads the pwiz Reader_Thermo test RAW files (when the pwiz checkout is present) and checks
//! values taken from the oracle's conversion of the same files.
//!
//! The RAW files are not in the repository, so these tests are ignored by default; run them
//! with `cargo test -p rawbridge --features thermo-msconvert --test thermo_pwiz_fixtures -- --ignored`. A missing fixture then fails the test.

use rawbridge::adapters::thermo::ReaderThermo;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    // the pwiz checkout's extracted test data, else the parity harness's extraction
    let candidates = [
        home.join(format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Thermo/Reader_Thermo_Test.data/{name}"
        )),
        home.join(format!(
            ".cache/msconvert-rs/fixtures/Reader_Thermo_Test.data/{name}"
        )),
    ];
    let p = candidates
        .iter()
        .find(|p| p.exists())
        .unwrap_or_else(|| panic!("fixture missing: {}", candidates[0].display()));
    p.to_string_lossy().into_owned()
}

#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn bsa_ft_hcd_matches_oracle() {
    let path = fixture("BSA-FT-HCD.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.id, "BSA-FT-HCD");
    assert_eq!(msd.run.start_time_stamp, "2019-11-07T13:33:43Z");
    assert!(msd.param_group_ptrs[0].has_cv_param(MS_Thermo_Electron_instrument_model));
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 1);
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.identity.id, "controllerType=0 controllerNumber=1 scan=1");
    assert_eq!(s.default_array_length, 1077);
    let scan = &s.scan_list.scans[0];
    assert_eq!(
        scan.cv_param(MS_filter_string).value,
        "FTMS + p NSI d Full ms2 722.32@hcd30.00 [120.00-1455.00]"
    );
    let p = &s.precursors[0];
    assert_eq!(
        p.isolation_window
            .cv_param(MS_isolation_window_lower_offset)
            .value_as::<f64>()
            .unwrap(),
        0.5
    );
    assert!(p.activation.has_cv_param(MS_HCD));
    assert_eq!(p.selected_ions[0].cv_param(MS_charge_state).value, "2");
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_eq!(cl.size(), 1);
    assert_eq!(cl.chromatogram(0, true).unwrap().identity.id, "TIC");
}

#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn ion_trap_turbo_sps_ms3_matches_oracle() {
    // turbo scan rate ("t") ion-trap profile SPS MS3; values from the oracle's conversion
    let path = fixture("IT-HCD-SPS.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 1);
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.default_array_length, 3984);
    assert_eq!(s.cv_param(MS_ms_level).value, "3");
    assert!(s.has_cv_param(MS_profile_spectrum));
    let scan = &s.scan_list.scans[0];
    assert_eq!(
        scan.cv_param(MS_filter_string).value,
        "ITMS + p NSI t Full ms3 599.77@hcd27.00 677.31@cid33.00 [107.00-605.00]"
    );
    assert_eq!(s.precursors.len(), 5);
    let p = &s.precursors[0];
    assert_eq!(
        p.isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as::<f64>()
            .unwrap(),
        996.46
    );
    assert!(p.activation.has_cv_param(MS_collision_induced_dissociation));
}

#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn source_cid_matches_oracle() {
    // scan 1 is a turbo scan without source CID; scans 2 and 3 have source CID at 10 and 20 V,
    // the event's source fragmentation values
    let path = fixture("source_cid_test_3scans.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 3);
    let expected = [
        (
            "ITMS + c NSI t Full ms2 413.2496@hcd30.00 [200.0000-1500.0000]",
            None,
        ),
        (
            "ITMS + c NSI sid=10.00 t Full ms2 413.2496@hcd30.00 [200.0000-1500.0000]",
            Some(10.0),
        ),
        (
            "ITMS + c NSI sid=20.00 t Full ms2 413.2496@hcd30.00 [200.0000-1500.0000]",
            Some(20.0),
        ),
    ];
    for (i, (filter, volts)) in expected.into_iter().enumerate() {
        let s = sl.spectrum(i, false).unwrap();
        let scan = &s.scan_list.scans[0];
        assert_eq!(scan.cv_param(MS_filter_string).value, filter);
        match volts {
            None => assert!(!scan.has_cv_param(MS_offset_voltage), "scan {}", i + 1),
            Some(x) => assert_eq!(
                scan.cv_param(MS_offset_voltage).value_as::<f64>().unwrap(),
                x
            ),
        }
    }
}

#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn ltqvelos_sim_chromatograms_and_ion_trap_profiles_match_oracle() {
    // multi-range SIM scans and ion-trap profile bin positions
    let path = fixture("090701-LTQVelos-unittest-01.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    // the 14 SIM scans become chromatograms, not spectra
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 85);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
        .collect();
    assert_eq!(ids, ["TIC", "SIM SIC 433", "SIM SIC 649", "SIM SIC 677"]);
    let c = cl.chromatogram(1, true).unwrap();
    assert!(c.has_cv_param(MS_SIM_chromatogram));
    let w = &c.precursor.isolation_window;
    assert_eq!(
        w.cv_param(MS_isolation_window_lower_offset)
            .value_as::<f64>()
            .unwrap(),
        5.0
    );
    let t = c.get_time_array().unwrap();
    let v = c.get_intensity_array().unwrap();
    assert_eq!(t.data.len(), 14);
    // oracle (32-bit): first and last points of "SIM SIC 433"
    assert_eq!(f64::from(v.data[0] as f32), 1_945_253.375);
    assert_eq!(f64::from(v.data[13] as f32), 1_568_452.125);
}

#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn ltqvelos_sim_as_spectra_matches_oracle() {
    // simAsSpectra: the 14 multi-range SIM scans become SIM spectra; oracle: 99 spectra,
    // scan 7 at index 6 with three scan windows and 27 centroid points
    let path = fixture("090701-LTQVelos-unittest-01.raw");
    let config = ReaderConfig {
        sim_as_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 99);
    let s = sl.spectrum(6, true).unwrap();
    assert_eq!(s.identity.id, "controllerType=0 controllerNumber=1 scan=7");
    assert!(s.has_cv_param(MS_SIM_spectrum));
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert_eq!(s.default_array_length, 27);
    let scan = &s.scan_list.scans[0];
    assert_eq!(
        scan.cv_param(MS_filter_string).value,
        "ITMS + c NSI SIM ms [428.00-438.00, 646.50-651.50, 669.50-684.50]"
    );
    let w: Vec<(f64, f64)> = scan
        .scan_windows
        .iter()
        .map(|w| {
            (
                w.cv_param(MS_scan_window_lower_limit)
                    .value_as::<f64>()
                    .unwrap(),
                w.cv_param(MS_scan_window_upper_limit)
                    .value_as::<f64>()
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(w, [(428.0, 438.0), (646.5, 651.5), (669.5, 684.5)]);
    // scan 94 (index 93) takes charge 2 from zoom scan 24 [459-469]: with every scan in the
    // index, pwiz's index+1 scan lookup finds the right zoom scan
    let s = sl.spectrum(93, true).unwrap();
    assert_eq!(
        s.precursors[0].selected_ions[0]
            .cv_param(MS_charge_state)
            .value,
        "2"
    );
    // only the TIC is left as a chromatogram
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_eq!(cl.size(), 1);
}

/// Library reads of a fixture copy with `change` applied to its bytes. `Err` is the open error.
fn open_changed(
    name: &str,
    centroid: bool,
    change: impl Fn(&mut [u8], &rawbridge_thermo::RawFileReader),
) -> rawbridge::Result<rawbridge::Run> {
    let path = fixture(name);
    let raw = rawbridge_thermo::RawFileReader::open_path(&path).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    change(&mut bytes, &raw);
    static COPY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COPY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let copy = std::env::temp_dir().join(format!("rb-thermo-{}-{n}.raw", std::process::id()));
    std::fs::write(&copy, &bytes).unwrap();
    let mut settings = rawbridge::Settings::default();
    settings.thermo.centroid = centroid;
    rawbridge::open_with(&copy, &settings)
}

/// Offset of preamble byte `i` of the first scan event (v64+: a u32 precedes the stream).
fn event_byte(raw: &rawbridge_thermo::RawFileReader, i: usize) -> usize {
    raw.run_header.scan_trailer_addr as usize + 4 + i
}

/// An empty or tiny first scan (index data size under 100 bytes) does not turn the file into a
/// TSQ flat-peak file: every scan was then decoded with the wrong record layout.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn small_first_scan_is_not_flat_peak_data() {
    let expected = open_changed("BSA-FT-HCD.raw", true, |_, _| {})
        .unwrap()
        .get(0)
        .unwrap();
    assert_eq!(expected.mz.len(), 70); // the stored centroids
    let run = open_changed("BSA-FT-HCD.raw", true, |bytes, raw| {
        let at = raw.run_header.scan_index_addr as usize + 20;
        assert_eq!(bytes[at..at + 4], raw.scan_index[0].data_size.to_le_bytes());
        bytes[at..at + 4].copy_from_slice(&44u32.to_le_bytes());
    })
    .unwrap();
    let s = run.get(0).unwrap();
    assert_eq!(s.mz, expected.mz);
    assert_eq!(s.precursors, expected.precursors);
}

/// An event stream that does not decode to its exact end is refused, not read with guessed
/// event sizes. Here the reaction count is 0 instead of 1.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn undecodable_event_stream_is_refused() {
    let result = open_changed("BSA-FT-HCD.raw", true, |bytes, raw| {
        let at = event_byte(raw, 136);
        assert_eq!(bytes[at..at + 4], 1u32.to_le_bytes());
        bytes[at..at + 4].fill(0);
    });
    assert!(result.is_err(), "opened with guessed event sizes");
}

/// A scan whose MS level is not known (neutral loss, neutral gain and parent scans use codes above
/// 8) is an error in every way of reading it, never an MS1 scan.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn unknown_ms_level_is_an_error_not_ms1() {
    for centroid in [true, false] {
        let run = open_changed("BSA-FT-HCD.raw", centroid, |bytes, raw| {
            let at = event_byte(raw, 6);
            assert_eq!(bytes[at], 2);
            bytes[at] = 0xFD;
        })
        .unwrap();
        assert!(run.get(0).is_err(), "centroid {centroid}");
        assert!(run.get_metadata(0).is_err(), "centroid {centroid}");
    }
}

/// A profile scan without calibration coefficients is on an m/z axis only for an ion trap. On
/// another analyzer its axis values are frequencies, which must not come out as m/z.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn profile_without_calibration_is_refused_outside_the_ion_trap() {
    let run = open_changed("IT-HCD-SPS.raw", false, |_, _| {}).unwrap();
    assert!(!run.get(0).unwrap().mz.is_empty());
    let as_ftms = |bytes: &mut [u8], raw: &rawbridge_thermo::RawFileReader| {
        let at = event_byte(raw, 40);
        assert_eq!(bytes[at], 0);
        bytes[at] = 4;
    };
    let run = open_changed("IT-HCD-SPS.raw", false, as_ftms).unwrap();
    assert!(run.get(0).is_err());
    let copy = run.path().to_string_lossy().into_owned();
    let converted = ReaderThermo
        .read(&copy, &[], 0, &ReaderConfig::default())
        .map(|msd| msd.run.spectrum_list_ptr.clone().unwrap().spectrum(0, true));
    assert!(!matches!(converted, Ok(Ok(_))));
}

/// A multiplexed scan: the library's one precursor has its own window, as msconvert writes it (522.99
/// +/- 2.5), not the span of all four (270.12 m/z) that the trailer has.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn library_msx_isolation_window_and_filter() {
    let run = rawbridge::open(fixture("FT-HCD-MSX.raw")).unwrap();
    for s in run.headers().map(|s| s.unwrap()) {
        let p = &s.precursors[0];
        assert!((p.isolation_target_mz.unwrap() - 522.9876).abs() < 1e-3);
        assert_eq!(p.isolation_lower_offset, Some(2.5));
        assert_eq!(p.isolation_upper_offset, Some(2.5));
        let filter = s.filter_string.unwrap();
        assert!(
            filter.contains(" Full msx ms2 522.99@hcd27.00 698.07@hcd27.00 "),
            "{filter}"
        );
    }
}

/// HCD, then CID of four SPS masses: with msconvert's precursors the HCD stage keeps the mark of its
/// normalized energy, and the CID stage has none.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn normalized_energy_of_an_earlier_stage() {
    let mut settings = rawbridge::Settings::default();
    settings.thermo.precursors = rawbridge::ThermoPrecursors::Msconvert;
    let run = rawbridge::open_with(fixture("IT-HCD-SPS.raw"), &settings).unwrap();
    let s = run.get_metadata(0).unwrap();
    let energies: Vec<_> = s
        .precursors
        .iter()
        .map(|p| {
            (
                p.collision_energy.unwrap(),
                p.collision_energy_is_normalized,
            )
        })
        .collect();
    assert_eq!(energies.last(), Some(&(27.0, true)));
    assert_eq!(energies.len(), 5);
    assert!(energies[..4].iter().all(|e| *e == (33.0, false)));
}

/// Ion-trap profile scans store no centroids: a SIM chromatogram of them is summed from the profile,
/// which adds up to the scan's total ion current, and not zero. No file with such SIM scans is known,
/// so the scan type of the 15 full MS1 profile scans of the LTQ Velos file is changed to SIM.
#[test]
#[ignore = "needs the pwiz Thermo test RAW files under ~/.cache/msconvert-rs/pwiz"]
fn sim_chromatogram_of_profile_scans_is_not_zero() {
    let path = fixture("090701-LTQVelos-unittest-01.raw");
    let raw = rawbridge_thermo::RawFileReader::open_path(&path).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let mut at = raw.run_header.scan_trailer_addr as usize;
    let mut tic = Vec::new();
    for (event, entry) in raw.scan_events.iter().zip(&raw.scan_index) {
        let preamble = &event.preamble.bytes[..];
        let found = bytes[at..]
            .windows(preamble.len())
            .position(|w| w == preamble);
        at += found.unwrap();
        // MS1, full scan, profile, ion trap
        if (preamble[6], preamble[7], preamble[5], preamble[40]) == (1, 0, 1, 0) {
            bytes[at + 7] = 2;
            tic.push((entry.start_time * 60.0, entry.total_current));
        }
        at += preamble.len();
    }
    assert_eq!(tic.len(), 15);
    let copy = tempfile::Builder::new().suffix(".raw").tempfile().unwrap();
    std::fs::write(copy.path(), bytes).unwrap();
    let run = rawbridge::open(copy.path()).unwrap();
    let chromatograms: Vec<_> = run
        .chromatograms()
        .unwrap()
        .iter()
        .map(|s| s.unwrap())
        .collect();
    let mut points: Vec<(f64, f64)> = chromatograms
        .iter()
        .filter(|c| c.native_id.contains("SIM SIC"))
        .flat_map(|c| c.time.iter().copied().zip(c.values.iter().copied()))
        .filter(|(t, _)| tic.iter().any(|(u, _)| (t - u).abs() < 1e-3))
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(points.len(), 15);
    for ((_, sum), (_, tic)) in points.iter().zip(&tic) {
        assert!((sum / tic - 1.0).abs() < 1e-5, "{sum} {tic}");
    }
    let report = run.read_report();
    let warned = report
        .notes
        .iter()
        .any(|w| w.contains("summed from profiles"));
    assert!(warned, "{report:?}");
}
