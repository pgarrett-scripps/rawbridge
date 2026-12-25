// The precursor 1/K0 and the mobility range of combined timsTOF spectra, against the tables of
// analysis.tdf through the frame-level reader (`Run::tdf`), whose 1/K0 equals Bruker's library.
//
// To check a whole run, and write what was read for a comparison outside this crate:
// `RAWBRIDGE_TIMS_RUN=RUN.d RAWBRIDGE_TIMS_OUT=OUT.tsv cargo test ... whole_run -- --ignored --nocapture`

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{BrukerSettings, IonMobilityUnit, Run, Settings, Spectrum};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

fn slice(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/bruker_fixtures/{name}.d"))
}

fn open(path: &Path, combine: bool) -> Run {
    let settings = Settings {
        bruker: BrukerSettings {
            combine_ion_mobility_spectra: combine,
            ..Default::default()
        },
        ..Default::default()
    };
    rawbridge::open_with(path, &settings).unwrap()
}

/// `name=N` in a native id.
fn number(id: &str, name: &str) -> u64 {
    let of = |word: &str| word.strip_prefix(name)?.strip_prefix('=')?.parse().ok();
    id.split(' ')
        .find_map(of)
        .unwrap_or_else(|| panic!("no {name} in {id}"))
}

fn precursor_k0(s: &Spectrum) -> Option<f64> {
    assert!(s.precursors.len() <= 1, "{}", s.native_id);
    let k = s.precursors.first()?.ion_mobility?;
    assert_eq!(k.unit, IonMobilityUnit::InverseK0VsPerCm2);
    Some(k.value)
}

#[derive(Debug, Default, PartialEq)]
struct Counts {
    ranges: usize,
    ms2: usize,
    precursors: usize,
}

/// Every spectrum of a combined run: its range is 1/K0 of its first and last scan, and a
/// ddaPASEF spectrum's precursor 1/K0 is that of `Precursors.ScanNumber`, both exactly.
fn check(path: &Path, mut out: Option<&mut dyn Write>) -> Counts {
    let run = open(path, true);
    let tdf = run.tdf().unwrap();
    let apex: HashMap<u64, f64> = tdf
        .precursors()
        .unwrap()
        .into_iter()
        .filter_map(|p| Some((p.id, p.scan_number?)))
        .collect();
    let rows: HashMap<(u64, u64), Option<u64>> = tdf
        .pasef_frame_msms_info()
        .unwrap()
        .into_iter()
        .map(|r| ((r.frame, u64::from(r.scan_num_begin)), r.precursor))
        .collect();
    let mut counts = Counts::default();
    for i in 0..run.len() {
        let s = run.get_metadata(i).unwrap();
        let id = &s.native_id;
        let frame = number(id, "frame");
        // 1-based and inclusive in the native id
        let (first, last) = (number(id, "scanStart") - 1, number(id, "scanEnd") - 1);
        let model = tdf.mobility_model(frame).unwrap();
        let k0 = |scan: f64| model.one_over_k0(scan).unwrap();
        // 1/K0 falls with the scan number
        let range = (k0(last as f64), k0(first as f64));
        assert_eq!(s.ion_mobility_range, Some(range), "{id}");
        counts.ranges += 1;
        let k = precursor_k0(&s);
        let expected = rows
            .get(&(frame, first))
            .and_then(|p| apex.get(p.as_ref()?))
            .map(|&scan| k0(scan));
        if !rows.is_empty() {
            assert_eq!(k, expected, "{id}");
        }
        counts.ms2 += usize::from(s.ms_level > 1);
        counts.precursors += usize::from(k.is_some());
        if let Some(out) = &mut out {
            let k = k.map(|k| k.to_string()).unwrap_or_default();
            writeln!(
                out,
                "{frame}\t{first}\t{last}\t{}\t{k}\t{}\t{}",
                s.ms_level, range.0, range.1
            )
            .unwrap();
        }
    }
    counts
}

#[test]
fn dda_pasef_precursors_have_the_mobility_of_their_apex() {
    // spectra: MS1 frames and PasefFrameMsMsInfo rows, counted with SQL
    for (name, ranges, ms2) in [
        // less the one of the frame without peaks, which has no spectrum
        ("PXD036134_EV1106_frames_327-343", 16, 12),
        ("PXD070049_Ultra_ddaPASEF_frames_7521-7536", 100, 98),
        ("PXD039066_SCP_ddaPASEF_frames_12033-12049", 131, 129),
        // calibration.sqlite applies
        ("MSV000098263_recalibrated_frames_163-172", 84, 79),
    ] {
        let expected = Counts {
            ranges,
            ms2,
            precursors: ms2,
        };
        assert_eq!(check(&slice(name), None), expected, "{name}");
    }
}

/// With one spectrum per scan, the precursor keeps the 1/K0 of its apex and `scan_ion_mobility`
/// has the scan's own.
#[test]
fn per_scan_spectra_have_both_mobilities() {
    let run = open(&slice("PXD039066_SCP_ddaPASEF_frames_12033-12049"), false);
    let tdf = run.tdf().unwrap();
    let rows = tdf.pasef_frame_msms_info().unwrap();
    let precursors = tdf.precursors().unwrap();
    let mut n = 0;
    for i in 0..run.len() {
        let s = run.get_metadata(i).unwrap();
        assert_eq!(s.ion_mobility_range, None);
        if s.ms_level < 2 {
            continue;
        }
        let frame = number(&s.native_id, "frame");
        let scan = number(&s.native_id, "scan") - 1;
        let model = tdf.mobility_model(frame).unwrap();
        let own = s.scan_ion_mobility.unwrap().value;
        // a cvParam: 12 decimals, as msconvert writes it
        assert!((own - model.one_over_k0(scan as f64).unwrap()).abs() < 1e-12);
        let row = rows.iter().find(|r| {
            r.frame == frame
                && (u64::from(r.scan_num_begin)..u64::from(r.scan_num_end)).contains(&scan)
        });
        let Some(row) = row else {
            assert_eq!(precursor_k0(&s), None, "{}", s.native_id);
            continue;
        };
        let p = precursors.iter().find(|p| Some(p.id) == row.precursor);
        let apex = p.unwrap().scan_number.unwrap();
        assert_eq!(precursor_k0(&s), Some(model.one_over_k0(apex).unwrap()));
        n += 1;
    }
    assert!(n > 1000, "{n}");
}

/// prm-PASEF: `PrmTargets.OneOverK0`, which the method states. diaPASEF: none.
#[test]
fn prm_targets_have_the_stated_mobility_and_dia_windows_none() {
    let prm = slice("PXD036594_prm_frames_3204-3224");
    let counts = check(&prm, None);
    assert_eq!((counts.ms2, counts.precursors), (18, 18));
    let run = open(&prm, true);
    let first = (0..run.len())
        .map(|i| run.get_metadata(i).unwrap())
        .find(|s| s.ms_level == 2)
        .unwrap();
    assert_eq!(first.precursors[0].selected_mz, Some(579.7911088675));
    assert_eq!(precursor_k0(&first), Some(0.9055655723693822));

    let counts = check(&slice("PXD037766_SyS_frames_601-611"), None);
    assert!(counts.ms2 > 0 && counts.precursors == 0, "{counts:?}");
}

/// The mzML msconvert wrote of a ddaPASEF run (pwiz's own test reference) gives the same ranges, but
/// no precursor 1/K0: it has only the CCS.
#[cfg(feature = "mzml")]
#[test]
fn msconvert_mzml_has_the_range_but_no_precursor_mobility() {
    let dir = std::env::home_dir()
        .unwrap()
        .join(".cache/msconvert-rs/fixtures/Reader_Bruker_Test.data");
    let name = "Hela_QC_PASEF_Slot1-first-6-frames";
    let (raw, mzml) = (
        dir.join(format!("{name}.d")),
        dir.join(format!("{name}-combineIMS.mzML")),
    );
    if !raw.exists() || !mzml.exists() {
        require_fixtures::skip(mzml.display());
        return;
    }
    let counts = check(&raw, None);
    assert!(
        counts.ms2 > 0 && counts.precursors == counts.ms2,
        "{counts:?}"
    );
    let (raw, mzml) = (open(&raw, true), rawbridge::open(mzml).unwrap());
    assert_eq!(raw.len(), mzml.len());
    for i in 0..raw.len() {
        let (a, b) = (raw.get_metadata(i).unwrap(), mzml.get_metadata(i).unwrap());
        let (x, y) = (a.ion_mobility_range.unwrap(), b.ion_mobility_range.unwrap());
        assert!(
            (x.0 - y.0).abs() < 1e-12 && (x.1 - y.1).abs() < 1e-12,
            "{}: {x:?} {y:?}",
            a.native_id
        );
        assert_eq!(precursor_k0(&b), None);
    }
}

#[test]
#[ignore = "needs a whole run (RAWBRIDGE_TIMS_RUN)"]
fn whole_run() {
    let run = PathBuf::from(std::env::var_os("RAWBRIDGE_TIMS_RUN").unwrap());
    let out = std::env::var_os("RAWBRIDGE_TIMS_OUT").unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
    println!("{} {:?}", run.display(), check(&run, Some(&mut out)));
}
