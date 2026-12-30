// ddaPASEF MS2 merged per precursor (`BrukerSettings::ddapasef_ms2`), against the frames of
// `Run::tdf` and against the per-frame spectra of the same run.
//
// To check a whole run: `RAWBRIDGE_TIMS_RUN=RUN.d cargo test ... whole_run -- --ignored --nocapture`

#![allow(missing_docs)]

use rawbridge::bruker::TdfReader;
use rawbridge::{DdaPasefMs2, PrecursorMerging, Run, Settings, Spectrum};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Among them one with another accumulation time than 100 ms and one with a calibration state.
const DDA: [&str; 4] = [
    "PXD036134_EV1106_frames_327-343",
    "PXD070049_Ultra_ddaPASEF_frames_7521-7536",
    "PXD039066_SCP_ddaPASEF_frames_12033-12049",
    "MSV000098263_recalibrated_frames_163-172",
];

fn slice(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/bruker_fixtures/{name}.d"))
}

fn settings(ddapasef_ms2: DdaPasefMs2) -> Settings {
    let mut settings = Settings::default();
    settings.bruker.ddapasef_ms2 = ddapasef_ms2;
    settings
}

fn merged(path: &Path, smoothing_window: u32, centroiding_window: u32) -> Run {
    let mut merging = PrecursorMerging::default();
    merging.smoothing_window = smoothing_window;
    merging.centroiding_window = centroiding_window;
    rawbridge::open_with(path, &settings(DdaPasefMs2::PerPrecursor(merging))).unwrap()
}

fn precursor_id(s: &Spectrum) -> Option<u64> {
    s.native_id.strip_prefix("precursor=")?.parse().ok()
}

fn total(s: &Spectrum) -> f64 {
    s.intensity.iter().map(|&i| f64::from(i)).sum()
}

/// The summed counts, mean m/z and mean 1/K0 of every TOF index of a precursor, straight from the
/// frames, each count as `scale` gives it with the accumulation time of its frame.
fn by_hand(
    tdf: &TdfReader,
    id: u64,
    scale: impl Fn(u32, f64) -> u64,
) -> BTreeMap<u32, (u64, f64, f64)> {
    let rows = tdf.pasef_frame_msms_info().unwrap();
    let mut sums: BTreeMap<u32, (u64, f64, f64)> = BTreeMap::new();
    let mut models = Vec::new();
    for row in rows.iter().filter(|row| row.precursor == Some(id)) {
        let frame = tdf.read_frame(row.frame).unwrap();
        if frame.intensities.is_empty() {
            continue;
        }
        models.push(tdf.mz_model(row.frame).unwrap());
        let mobility = tdf.mobility_model(row.frame).unwrap();
        let time = tdf.frame(row.frame).unwrap().accumulation_time_ms.unwrap();
        for scan in row.scan_num_begin..row.scan_num_end {
            let k0 = mobility.one_over_k0(f64::from(scan)).unwrap();
            let scan = scan as usize;
            for point in frame.scan_offsets[scan]..frame.scan_offsets[scan + 1] {
                let count = scale(frame.intensities[point], time);
                let sum = sums.entry(frame.tof_indices[point]).or_default();
                sum.0 += count;
                sum.2 += k0 * count as f64;
            }
        }
    }
    for (&tof, sum) in &mut sums {
        let mz: f64 = models.iter().map(|m| m.mz(f64::from(tof)).unwrap()).sum();
        sum.1 = mz / models.len() as f64;
        sum.2 /= sum.0 as f64;
    }
    sums
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs()
}

#[test]
fn unsmoothed_peaks_are_the_sums_of_the_frames() {
    for name in DDA {
        let run = merged(&slice(name), 0, 0);
        let tdf = run.tdf().unwrap();
        let spectra = tdf
            .precursor_spectra({
                let mut merging = PrecursorMerging::default();
                merging.smoothing_window = 0;
                merging.centroiding_window = 0;
                merging
            })
            .unwrap();
        assert!(!spectra.is_empty());
        for at in 0..spectra.len() {
            let id = spectra.precursor_id(at).unwrap();
            let native = spectra.get(at).unwrap();
            let expected = by_hand(tdf, id, |count, _| u64::from(count));
            assert_eq!(native.precursor.id, id);
            assert!(native.tof_indices.iter().eq(expected.keys()), "{name} {id}");
            let mz = spectra.mz(&native).unwrap();
            let k0s = native.one_over_k0.as_ref().unwrap();
            for (peak, (counts, mean_mz, k0)) in expected.values().enumerate() {
                assert_eq!(native.intensities[peak], *counts, "{name} {id}");
                assert!(close(mz[peak], *mean_mz), "{name} {id}");
                assert!(close(k0s[peak], *k0), "{name} {id}");
            }
            // The run has the same spectrum but for the intensity scale.
            let Some(index) = run.find(&format!("precursor={id}")) else {
                assert!(native.frames.is_empty(), "{name} {id}");
                continue;
            };
            let spectrum = run.get(index).unwrap();
            assert_eq!(spectrum.mz, mz, "{name} {id}");
            // Its mobility is weighted by the scaled intensities.
            let scaled = by_hand(tdf, id, |count, time| {
                (f64::from(count) * 100.0 / time).round() as u64
            });
            let mobility = spectrum.ion_mobility.unwrap().values;
            assert_eq!(mobility.len(), scaled.len(), "{name} {id}");
            for (peak, (intensity, _, k0)) in scaled.values().enumerate() {
                assert_eq!(spectrum.intensity[peak], *intensity as f32, "{name} {id}");
                assert!(close(mobility[peak], *k0), "{name} {id}");
            }
        }
    }
}

/// A merged spectrum has the total of its precursor's per-frame spectra, whatever the
/// accumulation times.
fn check_totals(path: &Path) -> usize {
    let per_frame = rawbridge::open(path).unwrap();
    let rows = per_frame.tdf().unwrap().pasef_frame_msms_info().unwrap();
    let precursor: HashMap<(u64, u64), u64> = rows
        .iter()
        .filter_map(|r| Some(((r.frame, u64::from(r.scan_num_begin)), r.precursor?)))
        .collect();
    let number = |id: &str, name: &str| -> u64 {
        let word = id.split(' ').find_map(|word| word.strip_prefix(name));
        word.unwrap().parse().unwrap()
    };
    let mut totals: HashMap<u64, f64> = HashMap::new();
    for s in per_frame.ms_level(2) {
        let s = s.unwrap();
        let frame = number(&s.native_id, "frame=");
        let scan = number(&s.native_id, "scanStart=") - 1;
        *totals.entry(precursor[&(frame, scan)]).or_default() += total(&s);
    }
    let unsmoothed = merged(path, 0, 0);
    let run = merged(path, 1, 1);
    assert_eq!(run.len(), unsmoothed.len());
    let mut found = 0;
    for index in 0..run.len() {
        let s = unsmoothed.get(index).unwrap();
        let Some(id) = precursor_id(&s) else { continue };
        // f32 sums are exact here: every value is a whole number far below 2^24
        assert_eq!(total(&s), totals[&id], "{}", s.native_id);
        assert_eq!(s.tic, Some(totals[&id]), "{}", s.native_id);
        assert_eq!(run.get(index).unwrap().tic, s.tic, "{}", s.native_id);
        found += 1;
    }
    assert_eq!(found, totals.len());
    found
}

#[test]
fn a_merged_spectrum_has_the_total_of_its_per_frame_spectra() {
    // precursors, counted with SQL: SELECT COUNT(DISTINCT Precursor) FROM PasefFrameMsMsInfo
    for name in DDA {
        assert!(check_totals(&slice(name)) > 0, "{name}");
    }
}

#[test]
fn merged_spectra_follow_their_survey_frame() {
    for name in DDA {
        let run = merged(&slice(name), 1, 1);
        let per_frame = rawbridge::open(slice(name)).unwrap();
        let tdf = run.tdf().unwrap();
        let rows: HashMap<u64, _> = tdf
            .precursors()
            .unwrap()
            .into_iter()
            .map(|p| (p.id, p))
            .collect();
        let ms1 = |run: &Run| -> Vec<_> {
            run.ms_level(1)
                .map(|s| {
                    let s = s.unwrap();
                    (s.native_id, s.mz, s.intensity, s.rt)
                })
                .collect()
        };
        assert_eq!(ms1(&run), ms1(&per_frame), "{name}");
        assert_eq!(run.info().unwrap(), per_frame.info().unwrap());
        let chromatograms = run.chromatograms().unwrap().len();
        assert_eq!(chromatograms, per_frame.chromatograms().unwrap().len());
        let mut survey: Option<Spectrum> = None;
        for (index, s) in run.spectra().enumerate() {
            let s = s.unwrap();
            assert_eq!(s.index, index);
            assert_eq!(run.find(&s.native_id), Some(index));
            let Some(id) = precursor_id(&s) else {
                assert_eq!(s.ms_level, 1);
                survey = Some(s);
                continue;
            };
            let (row, precursor) = (&rows[&id], &s.precursors[0]);
            let parent = tdf.frame(row.parent.unwrap()).unwrap();
            assert_eq!((s.ms_level, s.centroided), (2, true));
            assert_eq!(s.rt, parent.retention_time_seconds, "{name} {id}");
            if let Some(survey) = &survey {
                assert_eq!(precursor.spectrum_ref.as_ref(), Some(&survey.native_id));
                assert_eq!(s.rt, survey.rt);
            }
            assert_eq!(precursor.charge.map(i64::from), row.charge, "{name} {id}");
            assert_eq!(s.scan_ion_mobility, None);
            let mobility = s.ion_mobility.as_ref().unwrap();
            assert_eq!(mobility.values.len(), s.mz.len());
            assert_eq!(s.intensity.len(), s.mz.len());
            assert!(s.mz.windows(2).all(|pair| pair[0] < pair[1]));
            let (low, high) = s.ion_mobility_range.unwrap();
            let inside = |k: &f64| (low * (1.0 - 1e-12)..=high * (1.0 + 1e-12)).contains(k);
            assert!(mobility.values.iter().all(inside), "{name} {id}");
            assert!(
                inside(&precursor.ion_mobility.unwrap().value),
                "{name} {id}"
            );

            let header = run.get_metadata(index).unwrap();
            assert!(header.metadata_only && header.is_empty());
            assert_eq!(header.precursors, s.precursors);
            assert_eq!((header.rt, header.tic), (s.rt, None));
        }
        assert_eq!(run.read_report().failed, 0);
    }
}

/// A copy of the run whose `TimsCalibration.ModelType` is 7, which no reader knows.
fn with_unknown_mobility_model(run: &Path) -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    let mut database = std::fs::read(run.join("analysis.tdf")).unwrap();
    let c2 = TdfReader::open(run).unwrap().tims_calibrations().unwrap()[0].coefficients[2];
    // The row: ModelType and C0 in a byte each (C0 is 1, which takes none), C1 in two, C2.
    let row = database.windows(8).position(|w| w == c2.to_be_bytes());
    let model_type = &mut database[row.unwrap() - 3];
    assert_eq!(*model_type, 2);
    *model_type = 7;
    std::fs::write(copy.path().join("analysis.tdf"), database).unwrap();
    let frames = "analysis.tdf_bin";
    std::fs::copy(run.join(frames), copy.path().join(frames)).unwrap();
    copy
}

#[test]
fn spectra_without_mobility_do_not_need_its_calibration() {
    let supported = slice(DDA[0]);
    let unknown = with_unknown_mobility_model(&supported);
    let (supported, unknown) = (
        TdfReader::open(supported).unwrap(),
        TdfReader::open(unknown.path()).unwrap(),
    );
    let with = PrecursorMerging::default();
    let mut without = with;
    without.ion_mobility = false;
    let expected = supported.precursor_spectra(with).unwrap();
    let refused = unknown.precursor_spectra(with).unwrap();
    let read = unknown.precursor_spectra(without).unwrap();
    assert_eq!(read.len(), expected.len());
    for at in 0..read.len() {
        let expected = expected.get(at).unwrap();
        let spectrum = read.get(at).unwrap();
        assert_eq!(spectrum.tof_indices, expected.tof_indices);
        assert_eq!(spectrum.intensities, expected.intensities);
        assert_eq!(read.mz(&spectrum).unwrap(), read.mz(&expected).unwrap());
        assert_eq!(spectrum.one_over_k0, None);
        assert_eq!(spectrum.precursor_one_over_k0, None);
        assert_eq!(spectrum.rt, expected.rt);
        if expected.tof_indices.is_empty() {
            continue;
        }
        let error = refused.get(at).unwrap_err();
        assert_eq!(error.kind(), rawbridge::bruker::tdf::ErrorKind::Unsupported);
        assert!(error.to_string().contains("ion_mobility"), "{error}");
    }
}

#[test]
fn a_run_can_leave_out_the_mobility_of_merged_peaks() {
    let mut merging = PrecursorMerging::default();
    merging.ion_mobility = false;
    let path = slice(DDA[0]);
    let run = rawbridge::open_with(&path, &settings(DdaPasefMs2::PerPrecursor(merging))).unwrap();
    for (s, with) in run.spectra().zip(merged(&path, 1, 1).spectra()) {
        let (s, mut with) = (s.unwrap(), with.unwrap());
        assert!(with.ion_mobility.is_some());
        if precursor_id(&s).is_some() {
            with.ion_mobility = None;
        }
        assert_eq!(s, with);
    }
}

#[test]
fn the_setting_is_refused_or_noted_where_it_cannot_apply() {
    let per_precursor = DdaPasefMs2::PerPrecursor(PrecursorMerging::default());
    let mut per_scan = settings(per_precursor);
    per_scan.combine_ion_mobility_spectra = false;
    let error = rawbridge::open_with(slice(DDA[0]), &per_scan).unwrap_err();
    assert!(error.to_string().contains("ddapasef_ms2"), "{error}");

    let dia = slice("PXD037766_SyS_frames_601-611");
    let run = rawbridge::open_with(&dia, &settings(per_precursor)).unwrap();
    assert_eq!(run.len(), rawbridge::open(&dia).unwrap().len());
    let notes = run.read_report().notes;
    assert!(notes.iter().any(|n| n.contains("no effect")), "{notes:?}");
    let error = run.tdf().unwrap().precursor_spectra(Default::default());
    assert!(error.is_err());

    assert_eq!(
        Settings::default().bruker.ddapasef_ms2,
        DdaPasefMs2::PerFrame
    );
}

#[test]
fn the_setting_is_read_from_a_config_file() {
    let read = |value: &str| -> Result<DdaPasefMs2, String> {
        let config = format!(r#"{{"bruker": {{"ddapasef_ms2": {value}}}}}"#);
        let settings: Settings = serde_json::from_str(&config).map_err(|e| e.to_string())?;
        Ok(settings.bruker.ddapasef_ms2)
    };
    let default = DdaPasefMs2::PerPrecursor(PrecursorMerging::default());
    let unsmoothed = DdaPasefMs2::PerPrecursor({
        let mut merging = PrecursorMerging::default();
        merging.smoothing_window = 0;
        merging
    });
    assert_eq!(read(r#""per_frame""#), Ok(DdaPasefMs2::PerFrame));
    assert_eq!(read(r#""per_precursor""#), Ok(default));
    assert_eq!(read(r#"{"per_precursor": {}}"#), Ok(default));
    assert_eq!(
        read(r#"{"per_precursor": {"smoothing_window": 0}}"#),
        Ok(unsmoothed)
    );
    for setting in [DdaPasefMs2::PerFrame, default, unsmoothed] {
        assert_eq!(read(&serde_json::to_string(&setting).unwrap()), Ok(setting));
    }
    for (wrong, says) in [
        (r#""per_scan""#, "per_scan"),
        ("true", "per_precursor"),
        ("{}", "per_precursor"),
        (r#"{"per_precursor": {"smooth": 1}}"#, "smooth"),
        (r#"{"per_precursor": {}, "per_frame": {}}"#, "per_precursor"),
    ] {
        let error = read(wrong).unwrap_err();
        assert!(error.contains(says), "{wrong}: {error}");
    }
}

/// What a merged spectrum says of its precursor is what the run says of it.
#[test]
fn a_merged_spectrum_has_its_precursors_details() {
    for name in DDA {
        let path = slice(name);
        let tdf = TdfReader::open(&path).unwrap();
        let spectra = tdf.precursor_spectra(Default::default()).unwrap();
        let mut compared = 0;
        for s in merged(&path, 1, 1).spectra().map(Result::unwrap) {
            let Some(id) = precursor_id(&s) else {
                continue;
            };
            let at = spectra.find(id).unwrap();
            assert_eq!(spectra.precursor_id(at), Some(id));
            let native = spectra.get(at).unwrap();
            assert_eq!(native.rt, Some(s.rt), "{name} {id}");
            let polarity = format!("{:?}", native.polarity);
            assert_eq!(polarity, format!("{:?}", s.polarity), "{name} {id}");
            assert_ne!(polarity, "Unknown");
            let k0 = s.precursors[0].ion_mobility.as_ref().map(|k| k.value);
            assert!(k0.is_some());
            assert_eq!(native.precursor_one_over_k0, k0, "{name} {id}");
            compared += 1;
        }
        assert!(compared > 0);
        assert_eq!(spectra.find(0), None);
        assert_eq!(spectra.find(u64::MAX), None);
    }
}

#[test]
fn the_reader_and_the_run_agree_on_the_acquisition_type() {
    use rawbridge::AcquisitionType::{Dda, Dia, Prm};
    use rawbridge::bruker::AcquisitionType::{DdaPasef, DiaPasef, PrmPasef};
    for (name, reader, run) in [
        (DDA[0], DdaPasef, Dda),
        ("PXD037766_SyS_frames_601-611", DiaPasef, Dia),
        ("PXD036594_prm_frames_3204-3224", PrmPasef, Prm),
    ] {
        let tdf = TdfReader::open(slice(name)).unwrap();
        assert_eq!(
            (tdf.acquisition_type(), tdf.info().acquisition),
            (reader, run)
        );
        for frame in tdf.frames() {
            let level = if frame.msms_type == 0 { 1 } else { 2 };
            assert_eq!(frame.ms_level(), Some(level), "{name} {}", frame.id);
        }
    }
}

#[test]
#[ignore = "needs RAWBRIDGE_TIMS_RUN"]
fn whole_run() {
    let path = std::env::var_os("RAWBRIDGE_TIMS_RUN").expect("RAWBRIDGE_TIMS_RUN");
    println!("{} precursors", check_totals(Path::new(&path)));
}
