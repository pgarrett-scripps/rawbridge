//! What every vendor's run has in common: one spectrum per scan or frame.
//!
//! Data: pwiz's vendor reader test data under `~/.cache/msconvert-rs`, public runs under
//! `~/Data/public/rawbridge`, and the timsTOF slices in this folder; a missing file skips its case.

#![cfg(feature = "all-formats")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{
    AcquisitionType, ChromatogramKind, ChromatogramUnit, PeakPickingAlgorithm, Run, Settings,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The first of `relative` that exists under the home directory.
fn data(relative: &[String]) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?);
    let found = relative.iter().map(|r| home.join(r)).find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(relative.join(" or "));
    }
    found
}

fn pwiz(vendor: &str, name: &str) -> Option<PathBuf> {
    let folder = format!("Reader_{vendor}_Test.data/{name}");
    data(&[
        format!(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/{folder}"),
        format!(".cache/msconvert-rs/fixtures/{folder}"),
    ])
}

fn public(name: &str) -> Option<PathBuf> {
    data(&[format!("Data/public/rawbridge/{name}")])
}

fn slice(name: &str) -> Option<PathBuf> {
    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/bruker_fixtures/{name}.d")))
}

fn per_scan(path: &Path) -> Run {
    let mut settings = Settings::default();
    settings.combine_ion_mobility_spectra = false;
    rawbridge::open_with(path, &settings).unwrap()
}

/// A frame of an ion mobility run is one spectrum with the mobility of every peak. Its scan has no
/// mobility of its own: msconvert writes the middle of the range there. Only the setting splits it.
#[test]
fn an_ion_mobility_frame_is_one_spectrum() {
    // (file, frames, mobility scans)
    let runs = [
        (pwiz("Waters", "HDMSe_Short_noLM.raw"), 2, 400),
        (pwiz("Agilent", "ImsSynthAllIons.d"), 97, 1192),
        (public("mobilion/ccs.mbi"), 15, 11773),
        (public("uimf/BSA_10ugml_CID.UIMF"), 100, 547),
    ];
    for (path, frames, scans) in runs {
        let Some(path) = path else { continue };
        let name = path.display();
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(run.len(), frames, "{name}");
        let mut points = 0;
        for s in run.spectra().map(Result::unwrap) {
            assert_eq!(s.scan_ion_mobility, None, "{name} {}", s.native_id);
            let mobility = s.ion_mobility.as_ref();
            assert_eq!(mobility.map_or(0, |m| m.values.len()), s.len(), "{name}");
            points += s.intensity.iter().filter(|i| **i > 0.0).count();
        }
        let split = per_scan(&path);
        assert_eq!(split.len(), scans, "{name}");
        let mut split_points = 0;
        for s in split.spectra().map(Result::unwrap) {
            assert!(s.scan_ion_mobility.is_some() && s.ion_mobility.is_none());
            split_points += s.intensity.iter().filter(|i| **i > 0.0).count();
        }
        assert_eq!(points, split_points, "{name}");
    }
}

/// timsTOF runs follow the same setting.
#[test]
fn a_timstof_frame_is_one_spectrum() {
    let path = slice("PXD036594_prm_frames_3204-3224").unwrap();
    let run = rawbridge::open(&path).unwrap();
    let frame = run.get(0).unwrap();
    assert!(frame.ion_mobility.is_some() && frame.scan_ion_mobility.is_none());
    let split = per_scan(&path);
    assert!(split.len() > run.len());
    assert!(split.get(0).unwrap().scan_ion_mobility.is_some());
}

/// The settings are one place for every vendor; a config file with a former key is refused.
#[test]
fn one_setting_for_every_vendor() {
    let read = |json: &str| serde_json::from_str::<Settings>(json);
    assert!(Settings::default().combine_ion_mobility_spectra);
    assert!(read("{}").unwrap().combine_ion_mobility_spectra);
    let off = read(r#"{"combine_ion_mobility_spectra": false}"#).unwrap();
    assert!(!off.combine_ion_mobility_spectra);
    for vendor in ["bruker", "waters", "agilent", "mobilion"] {
        let old = format!(r#"{{"{vendor}": {{"combine_ion_mobility_spectra": true}}}}"#);
        let error = read(&old).unwrap_err().to_string();
        assert!(
            error.contains("beside the vendor sections"),
            "{vendor}: {error}"
        );
    }
}

fn count(run: &Run, kind: &ChromatogramKind) -> usize {
    let all = run.chromatograms().unwrap();
    all.iter()
        .filter(|c| c.as_ref().unwrap().kind == *kind)
        .count()
}

/// An SRM run has no spectra by default, and says where its data are.
#[test]
fn srm_transitions_are_chromatograms() {
    let runs = [
        (public("waters/PXD045304/raw/A_1043.raw"), 212),
        (pwiz("ABI", "Enolase_repeats_AQv1.4.2.wiff"), 6),
    ];
    for (path, transitions) in runs {
        let Some(path) = path else { continue };
        let name = path.display();
        let run = rawbridge::open(&path).unwrap();
        assert!(run.is_empty(), "{name}");
        let notes = run.read_report().notes;
        assert!(notes.iter().any(|n| n.contains("The run has no spectra")));
        assert_eq!(count(&run, &ChromatogramKind::Tic), 1, "{name}");
        assert_eq!(count(&run, &ChromatogramKind::Srm), transitions, "{name}");
        for c in run.chromatograms().unwrap().iter().map(Result::unwrap) {
            assert_eq!(c.time.len(), c.values.len(), "{name} {}", c.native_id);
            assert!(c.time.is_sorted(), "{name} {}", c.native_id);
            let transition = c.kind == ChromatogramKind::Srm;
            if transition {
                assert_eq!(c.unit, Some(ChromatogramUnit::Counts));
            }
            assert_eq!(c.precursor_mz.is_some(), transition);
            assert_eq!(c.product_mz.is_some(), transition);
        }
    }
}

/// The times are seconds whatever the file has: the TIC spans the retention times of the spectra.
#[test]
fn chromatogram_times_are_seconds() {
    let runs = [
        pwiz("Thermo", "090701-LTQVelos-unittest-01.raw"),
        pwiz("Waters", "MSe_Short.raw"),
        pwiz("Agilent", "ImsSynthCCS.d"),
        pwiz("Bruker", "CsI_Pos_0_G1_000003.d"),
        pwiz("Shimadzu", "10nmol_Negative_MS_ID_ON_055.lcd"),
        slice("PXD036594_prm_frames_3204-3224"),
        public("mobilion/ccs.mbi"),
        public("uimf/BSA_10ugml_CID.UIMF"),
    ];
    for path in runs.into_iter().flatten() {
        let name = path.display();
        let run = rawbridge::open(&path).unwrap();
        let chromatograms = run.chromatograms().unwrap();
        let tic = chromatograms.get(0).unwrap();
        assert_eq!(
            (tic.index, &tic.kind),
            (0, &ChromatogramKind::Tic),
            "{name}"
        );
        assert_eq!(tic.native_id, "TIC", "{name}");
        assert!(!tic.time.is_empty(), "{name}");
        let last = run.get_metadata(run.len() - 1).unwrap().rt;
        let end = *tic.time.last().unwrap();
        assert!(
            (end - last).abs() < 5.0,
            "{name}: TIC to {end} s, spectra to {last} s"
        );
        let past = chromatograms.len();
        let error = chromatograms.get(past).unwrap_err();
        assert!(matches!(error, rawbridge::Error::IndexOutOfRange { .. }));
    }
}

/// A run without chromatograms has an empty list.
#[test]
fn mgf_has_no_chromatograms() {
    let path = std::env::temp_dir().join(format!("rawbridge-api-{}.mgf", std::process::id()));
    std::fs::write(&path, "BEGIN IONS\nPEPMASS=500.5\n100.1 5\nEND IONS\n").unwrap();
    let run = rawbridge::open(&path).unwrap();
    assert!(run.chromatograms().unwrap().is_empty());
    std::fs::remove_file(&path).unwrap();
}

/// A scanning quadrupole (Waters SONAR, Bruker Synchro-PASEF) gives every peak the m/z range it passed,
/// which stays with the peak through centroiding.
#[test]
fn scanning_quadrupole_runs_keep_the_range_of_every_peak() {
    let picked = |algorithm| {
        let mut settings = Settings::default();
        settings.peak_picking.enabled = true;
        settings.peak_picking.algorithm = algorithm;
        settings
    };
    let runs = [
        (pwiz("Waters", "SONAR_Short.raw"), true),
        (slice("PXD037766_SyS_frames_601-611"), false),
    ];
    for (path, profile) in runs {
        let Some(path) = path else { continue };
        let name = path.display();
        let all = [
            Settings::default(),
            picked(PeakPickingAlgorithm::LocalMaximum),
            picked(PeakPickingAlgorithm::Gaussian),
        ];
        for settings in all {
            let run = rawbridge::open_with(&path, &settings).unwrap();
            let mut ranges = BTreeSet::new();
            for s in run.spectra().map(Result::unwrap) {
                let Some(q) = &s.quadrupole_range else {
                    assert!(s.is_empty() || s.ms_level == 1, "{name} {}", s.native_id);
                    continue;
                };
                assert_eq!((q.lower.len(), q.upper.len()), (s.len(), s.len()), "{name}");
                for (low, high) in q.lower.iter().zip(&q.upper) {
                    assert!(
                        0.0 < *low && low < high && high - low < 100.0,
                        "{low} {high}"
                    );
                    ranges.insert((low.to_bits(), high.to_bits()));
                }
                if s.ion_mobility.is_none() {
                    assert!(s.mz.is_sorted(), "{name} {}", s.native_id);
                }
                let mut dropped = s.clone();
                dropped.drop_zero_intensity();
                assert_eq!(
                    dropped.quadrupole_range.unwrap().lower.len(),
                    dropped.mz.len()
                );
            }
            assert!(ranges.len() > 50, "{name}: {} ranges", ranges.len());
        }
        let run = rawbridge::open_with(&path, &picked(PeakPickingAlgorithm::Cwt)).unwrap();
        if profile {
            // it adds up all scans before it picks, and says what that loses
            assert!(run.spectra().all(|s| s.unwrap().quadrupole_range.is_none()));
            let notes = run.read_report().notes;
            assert!(
                notes.iter().any(|n| n.contains("have no quadrupole range")),
                "{notes:?}"
            );
        }
    }
}

fn rule(json: &str) -> Settings {
    serde_json::from_str(&format!(r#"{{"denoise": [{json}]}}"#)).unwrap()
}

/// Off by default; on, it takes peaks away and changes none, at the MS levels it names, and the
/// per-peak arrays stay with their peaks.
#[test]
fn denoising_only_removes_peaks() {
    let runs = [
        pwiz("Thermo", "090701-LTQVelos-unittest-01.raw"),
        slice("PXD036594_prm_frames_3204-3224"),
        slice("PXD037766_SyS_frames_601-611"),
    ];
    for path in runs.into_iter().flatten() {
        let name = path.display();
        assert!(Settings::default().denoise.is_empty());
        let before = rawbridge::open(&path).unwrap();
        let settings = rule(r#"{"ms_levels": "2", "min_relative_intensity": 0.05, "top_n": 20}"#);
        let after = rawbridge::open_with(&path, &settings).unwrap();
        let mut removed = 0;
        for (a, b) in before.spectra().zip(after.spectra()) {
            let (a, b) = (a.unwrap(), b.unwrap());
            if a.ms_level != 2 {
                assert_eq!(a, b, "{name}");
                continue;
            }
            removed += a.len() - b.len();
            assert!(b.len() <= 20, "{name}");
            let base = a.intensity.iter().copied().fold(0.0, f32::max);
            assert!(b.intensity.iter().all(|i| *i >= 0.05 * base), "{name}");
            let peaks = |s: &rawbridge::Spectrum| -> Vec<[u64; 5]> {
                (0..s.len())
                    .map(|i| {
                        let k = s.ion_mobility.as_ref().map_or(0.0, |m| m.values[i]);
                        let q = s.quadrupole_range.as_ref();
                        let q = q.map_or((0.0, 0.0), |q| (q.lower[i], q.upper[i]));
                        [s.mz[i], s.intensity[i].into(), k, q.0, q.1].map(f64::to_bits)
                    })
                    .collect()
            };
            // a subsequence: the peaks left are peaks of the spectrum, in its order
            let all = peaks(&a);
            let mut rest = all.iter();
            assert!(peaks(&b).iter().all(|p| rest.any(|q| q == p)), "{name}");
            assert_eq!((a.tic, a.base_peak_mz), (b.tic, b.base_peak_mz), "{name}");
        }
        assert!(removed > 0, "{name}");
        assert_eq!(after.read_report().denoised_peaks, removed, "{name}");
        assert_eq!(before.read_report().denoised_peaks, 0);
    }
}

/// Denoising needs centroids: a profile spectrum is left alone, with one warning.
#[test]
fn a_profile_is_not_denoised() {
    let Some(path) = pwiz("Waters", "MSe_Short.raw") else {
        return;
    };
    let mut settings = rule(r#"{"top_n": 10}"#);
    let run = rawbridge::open_with(&path, &settings).unwrap();
    let profile: Vec<_> = run.spectra().map(Result::unwrap).collect();
    assert!(profile.iter().all(|s| !s.centroided && s.len() > 10));
    let notes = run.read_report().notes;
    assert_eq!(
        notes.iter().filter(|n| n.contains("denoise")).count(),
        1,
        "{notes:?}"
    );
    settings.peak_picking.enabled = true;
    let run = rawbridge::open_with(&path, &settings).unwrap();
    assert!(run.spectra().all(|s| s.unwrap().len() == 10));
    assert!(
        !run.read_report()
            .notes
            .iter()
            .any(|n| n.contains("denoise"))
    );
}

/// The most intense peaks of every 100 m/z, on a combined timsTOF frame.
#[test]
fn a_timstof_frame_is_denoised_per_window() {
    let path = slice("PXD036594_prm_frames_3204-3224").unwrap();
    let settings = rule(r#"{"top_n_per_window": {"n": 7}}"#);
    let frame = rawbridge::open_with(&path, &settings)
        .unwrap()
        .get(0)
        .unwrap();
    assert!(frame.centroided && frame.ion_mobility.is_some());
    let whole = rawbridge::open(&path).unwrap().get(0).unwrap();
    let windows = |s: &rawbridge::Spectrum| {
        let mut windows = BTreeMap::<u64, Vec<f32>>::new();
        for (mz, i) in s.mz.iter().zip(&s.intensity) {
            windows.entry((mz / 100.0) as u64).or_default().push(*i);
        }
        for w in windows.values_mut() {
            w.sort_by(|a, b| b.total_cmp(a));
            w.truncate(7);
        }
        windows
    };
    assert!(whole.len() > 50_000 && frame.len() <= 7 * windows(&whole).len());
    assert_eq!(windows(&frame), windows(&whole));
}

#[test]
fn a_bad_denoising_rule_is_refused_at_open() {
    let path = slice("PXD036594_prm_frames_3204-3224").unwrap();
    for (json, what) in [
        (r#"{"ms_levels": "two", "top_n": 5}"#, "ms_levels"),
        (
            r#"{"min_relative_intensity": 5.0}"#,
            "min_relative_intensity",
        ),
        (r#"{"min_intensity": -1.0}"#, "min_intensity"),
        (
            r#"{"top_n_per_window": {"n": 5, "width": 0.0}}"#,
            "top_n_per_window",
        ),
        (r#"{"ms_levels": "2"}"#, "does nothing"),
    ] {
        let error = rawbridge::open_with(&path, &rule(json)).unwrap_err();
        assert_eq!(error.kind(), rawbridge::ErrorKind::InvalidInput);
        let text = error.to_string();
        assert!(text.starts_with("settings.denoise[0]: "), "{json}: {text}");
        assert!(text.contains(what), "{json}: {text}");
    }
}

/// What the file states, and nothing msconvert puts in place of a missing value.
#[test]
fn run_info_is_what_the_file_states() {
    use AcquisitionType::{Dda, Dia, Prm, Srm, Unknown};
    let mzml = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/tests/data/mini-parity/inputs/FT-HCD-MSX.mzML"
    );
    let raw = |name: &str| pwiz("Waters", &format!("{name}.raw"));
    let g2si = (Some("SYNAPTG2-Si"), Some("UGA404"));
    let wiff = (Some("4000 Q TRAP"), Some("U016980608"));
    let pro = (Some("timsTOF Pro"), Some("1854399.00167"));
    let pro2 = (Some("timsTOF Pro 2"), Some("1875087.10476"));
    // (file, (model, serial number), start time, software, acquisition)
    let runs = [
        // The file has no instrument block; msconvert writes a general term.
        (
            pwiz("Thermo", "FT-HCD-MSX.raw"),
            (None, None),
            "2019-11-07T13:36:24",
            "",
            Unknown,
        ),
        (
            Some(mzml.into()),
            (None, None),
            "2019-11-07T13:36:24Z",
            "Xcalibur",
            Unknown,
        ),
        (
            raw("MSe_Short"),
            g2si,
            "2018-05-16T10:47:15",
            "MassLynx 4.2 SCN983",
            Dia,
        ),
        (
            raw("HDMSe_Short_noLM"),
            g2si,
            "2018-05-16T11:41:45",
            "MassLynx 4.2 SCN983",
            Dia,
        ),
        (
            raw("HDDDA_Short_noLM"),
            g2si,
            "2018-05-16T14:33:18",
            "MassLynx 4.2 SCN983",
            Dda,
        ),
        (
            raw("SONAR_Short"),
            (Some("XEVO-G2XSQTOF"), None),
            "2018-05-17T08:00:59",
            "MassLynx 4.1",
            Dia,
        ),
        (
            pwiz("ABI", "Enolase_repeats_AQv1.4.2.wiff"),
            wiff,
            "2007-09-18T21:59:06.000-07:00",
            "Analyst 1.4.2",
            Srm,
        ),
        (
            slice("PXD036594_prm_frames_3204-3224"),
            pro,
            "2021-08-01T17:39:54.153+01:00",
            "timsTOF 2.0.18.0",
            Prm,
        ),
        (
            slice("PXD036134_EV1106_frames_327-343"),
            pro2,
            "2021-09-04T08:49:37.336+02:00",
            "timsTOF 2.0.53.0",
            Dda,
        ),
        // Neither file states a time zone; msconvert writes one.
        (
            public("mobilion/ccs.mbi"),
            (Some("Agilent 6546"), None),
            "2024-02-16T21:02:20",
            "MOBILion Ozone-v1.0.12.0",
            Unknown,
        ),
        (
            public("uimf/BSA_10ugml_CID.UIMF"),
            (None, None),
            "2012-08-27T14:13:08",
            "",
            Unknown,
        ),
    ];
    for (path, instrument, start_time, software, acquisition) in runs {
        let Some(path) = path else { continue };
        let run = rawbridge::open(&path).unwrap();
        let info = run.info().unwrap();
        let name = path.display();
        let found = (
            info.instrument_model.as_deref(),
            info.serial_number.as_deref(),
        );
        assert_eq!(found, instrument, "{name}");
        assert_eq!(info.start_time.as_deref(), Some(start_time), "{name}");
        let programs: Vec<String> = info
            .software
            .iter()
            .map(|s| [Some(s.name.as_str()), s.version.as_deref()])
            .map(|s| s.into_iter().flatten().collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(programs.join(", "), software, "{name}");
        assert_eq!(info.acquisition, acquisition, "{name}");
    }
}

/// The MSe type comes from a spectrum of the second function, which split frames put far down the
/// list. Data-dependent runs have an index of their own.
#[test]
fn acquisition_does_not_depend_on_splitting_frames() {
    for (name, acquisition) in [
        ("HDMSe_Short_noLM.raw", AcquisitionType::Dia),
        ("SONAR_Short.raw", AcquisitionType::Dia),
        ("HDDDA_Short_noLM.raw", AcquisitionType::Dda),
    ] {
        let Some(path) = pwiz("Waters", name) else {
            continue;
        };
        let found = per_scan(&path).info().unwrap().acquisition;
        assert_eq!(found, acquisition, "{name}");
    }
}

/// The acquisition types that only the vendor adapter knows, not the reader crate.
#[test]
fn all_ions_and_ida_runs_state_their_acquisition() {
    let runs = [
        (pwiz("Agilent", "ImsSynthAllIons.d"), AcquisitionType::Dia),
        (
            public("sciex/MTBLS11360/Col-0-1_N.wiff"),
            AcquisitionType::Dda,
        ),
    ];
    for (path, acquisition) in runs {
        let Some(path) = path else { continue };
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(
            run.info().unwrap().acquisition,
            acquisition,
            "{}",
            path.display()
        );
    }
}

/// The model and serial number are read where the rest of the instrument block has another layout.
#[test]
fn run_info_has_the_instrument_of_every_thermo_block() {
    let runs = [
        (
            pwiz("Thermo", "source_cid_test_3scans.raw"),
            "Stellar",
            "QLT-S-10158",
            "1.1.4405",
        ),
        (
            public("thermo/PXD000312/Elution_rest_a3.RAW"),
            "LTQ XL",
            "LTQ20227",
            "2.6.0 SP1",
        ),
    ];
    for (path, model, serial_number, version) in runs {
        let Some(path) = path else { continue };
        let info = rawbridge::read_run_info(&path).unwrap();
        assert_eq!(info.instrument_model.as_deref(), Some(model));
        assert_eq!(info.serial_number.as_deref(), Some(serial_number));
        assert_eq!(info.software[0].version.as_deref(), Some(version));
    }
}

/// [`rawbridge::read_run_info`] is [`Run::info`]; of a Thermo file, whose scans it does not read, all
/// but the acquisition type, the ion sources, the ion mobility, and the analyzer of an unknown model.
#[test]
fn run_info_without_opening_the_run() {
    // RAW formats 57, 60, 62, 63, 64 and 66
    let thermo = [
        pwiz("Thermo", "BSA-FT-HCD.raw"),
        pwiz("Thermo", "source_cid_test_3scans.raw"),
        pwiz("Thermo", "090701-LTQVelos-unittest-01.raw"),
        public("thermo/PXD000874/050802_VanEykJ_ShewngS_MF01.RAW"),
        public("thermo/PXD000235/43kd.RAW"),
        public(
            "thermo/MSV000081157/20151117-GAS_24m_Tm_G2_F25-1_ECD_1.8_35ms_iso_862_width_6_FT_res100k_wsim_700-1200mz_1020scans.raw",
        ),
        public("thermo/PXD020246/joh_wt2_3-1.RAW"),
        public("thermo/PXD000129/Dredd_2h_N_1_G091212_0933_c_ymv.RAW"),
        public("thermo/PXD072595/110724_Plasma_treated_sample_CalCurve_CalH_R02.raw"),
    ];
    for path in thermo.into_iter().flatten() {
        let mut expected = rawbridge::open(&path).unwrap().info().unwrap().clone();
        assert!(expected.start_time.is_some(), "{}", path.display());
        expected.acquisition = AcquisitionType::Unknown;
        expected.ion_mobility_type = None;
        for configuration in &mut expected.instrument_configurations {
            configuration.ion_source = None;
        }
        if expected.instrument_model_term.is_none() {
            expected.instrument_configurations.clear();
        }
        let found = rawbridge::read_run_info(&path).unwrap();
        assert_eq!(found, expected, "{}", path.display());
    }
    for path in [
        slice("PXD070049_Ultra_ddaPASEF_frames_7521-7536"),
        pwiz("Waters", "MSe_Short.raw"),
    ]
    .into_iter()
    .flatten()
    {
        let run = rawbridge::open(&path).unwrap();
        let found = rawbridge::read_run_info(&path).unwrap();
        assert_eq!(&found, run.info().unwrap(), "{}", path.display());
    }
}
