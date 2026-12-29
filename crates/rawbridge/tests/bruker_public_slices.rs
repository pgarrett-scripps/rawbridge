// Slices of public timsTOF runs (PRIDE, CC0), checked against pwiz msconvert 3.0.26121.
//
// - PXD036134 timsTOF Pro 2 ddaPASEF, frames 327-343 renumbered 1-17. Frame 15 (341) has no
//   peaks as acquired (Frames.NumPeaks = 0, stored as an 8-byte header with no Zstandard
//   payload): the vendor reader lists no per-scan spectrum for it and lists the frames after
//   it normally.
// - PXD070049 timsTOF Ultra ddaPASEF, frames 7521-7536 less 7522-7525 (their precursors come
//   from the MS1 frame before the slice).
// - PXD039066 timsTOF SCP ddaPASEF, frames 12033-12049 less 12034-12035 (same reason).
// - PXD037766 timsTOF Pro Synchro-PASEF, frames 601-611: one diaPASEF window per scan, so the
//   vendor reader passes each MS/MS frame whole (the DiagonalPASEF heuristic), with
//   per-point isolation arrays in combined mode.
// - PXD036594 timsTOF Pro prm-PASEF (MsMsType 10), frames 3204-3224, cut from the first
//   445 MB of the run's analysis.tdf_bin.
// - MSV000098263 (MassIVE, CC0) timsTOF Pro 2 ddaPASEF, frames 163-172, with the run's
//   calibration.sqlite: three calibration states written after the acquisition. The state that
//   applies moves m/z by a median of 18 ppm (at most 734) and 1/K0 by 4%.
//
// The committed .tsv files are per-frame digests of the oracle's mzML
// (tests/bruker_tools/oracle_digest.py); the slices were cut by tests/bruker_tools/slice_tdf.py. Sources,
// checksums and licence are in NOTICE.
//
// The strict comparisons further down need the full oracle output and the synthetic files
// under ~/Data/public/rawbridge/tdf; a missing file skips.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::bruker::ReaderBruker;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

const FIXTURES: &[&str] = &[
    "PXD036134_EV1106_frames_327-343",
    "PXD070049_Ultra_ddaPASEF_frames_7521-7536",
    "PXD039066_SCP_ddaPASEF_frames_12033-12049",
    "PXD037766_SyS_frames_601-611",
    "PXD036594_prm_frames_3204-3224",
    "MSV000098263_recalibrated_frames_163-172",
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/bruker_fixtures")
}

fn public() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Data/public/rawbridge/tdf")
}

#[derive(Debug, PartialEq)]
struct FrameDigest {
    frame: u64,
    first_index: usize,
    spectra: usize,
    points: usize,
    intensity_sum: f64,
    mz_sum: f64,
}

fn read_digest(path: &Path) -> Vec<FrameDigest> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            FrameDigest {
                frame: f[0].parse().unwrap(),
                first_index: f[1].parse().unwrap(),
                spectra: f[2].parse().unwrap(),
                points: f[3].parse().unwrap(),
                intensity_sum: f[4].parse().unwrap(),
                mz_sum: f[5].parse().unwrap(),
            }
        })
        .collect()
}

fn our_digest(d: &Path, cfg: &ReaderConfig) -> Vec<FrameDigest> {
    let msd = ReaderBruker.read(d.to_str().unwrap(), &[], 0, cfg).unwrap();
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let mut out: Vec<FrameDigest> = Vec::new();
    for i in 0..sl.size() {
        let s = sl.spectrum(i, true).unwrap();
        let id = s.id().to_string();
        let frame: u64 = id
            .split(' ')
            .find_map(|kv| kv.strip_prefix("frame="))
            .unwrap()
            .parse()
            .unwrap();
        if out.last().is_none_or(|r| r.frame != frame) {
            out.push(FrameDigest {
                frame,
                first_index: i,
                spectra: 0,
                points: 0,
                intensity_sum: 0.0,
                mz_sum: 0.0,
            });
        }
        let r = out.last_mut().unwrap();
        r.spectra += 1;
        if let Some(a) = s.get_intensity_array() {
            r.points += a.data.len();
            r.intensity_sum += a.data.iter().sum::<f64>();
        }
        if let Some(a) = s.get_mz_array() {
            r.mz_sum += a.data.iter().sum::<f64>();
        }
    }
    out
}

fn assert_digest(d: &Path, digest: &Path, cfg: &ReaderConfig) {
    let ours = our_digest(d, cfg);
    let theirs = read_digest(digest);
    assert_eq!(ours.len(), theirs.len(), "frames listed: {ours:#?}");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(
            (a.frame, a.first_index, a.spectra, a.points, a.intensity_sum),
            (b.frame, b.first_index, b.spectra, b.points, b.intensity_sum),
        );
        // m/z is written as 64-bit floats; the sums agree to rounding of the summation.
        assert!(
            (a.mz_sum - b.mz_sum).abs() <= 1e-9 * b.mz_sum.abs().max(1.0),
            "frame {}: m/z sum {} vs {}",
            a.frame,
            a.mz_sum,
            b.mz_sum
        );
    }
}

fn assert_fixtures(mode: &str, combine: bool) {
    let cfg = ReaderConfig {
        combine_ion_mobility_spectra: combine,
        ..ReaderConfig::default()
    };
    for name in FIXTURES {
        let d = fixtures().join(format!("{name}.d"));
        assert_digest(&d, &fixtures().join(format!("{name}.{mode}.tsv")), &cfg);
    }
}

#[test]
fn per_scan_spectra_match_the_oracle_digest() {
    assert_fixtures("perscan", false);
}

#[test]
fn combined_spectra_match_the_oracle_digest() {
    assert_fixtures("combined", true);
}

fn assert_matches_oracle(d: &Path, reference: &Path, cfg: &ReaderConfig) {
    if !(d.exists() && reference.exists()) {
        require_fixtures::skip(format!(
            "missing {} or {}",
            d.display(),
            reference.display()
        ));
        return;
    }
    let ours = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, cfg)
        .expect("read .d");
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    let diff = DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    };
    diff_spectrum_list(a.as_ref(), b.as_ref(), &mut ab, &mut ba, &diff).unwrap();
    let (mut cab, mut cba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut cab,
        &mut cba,
        &diff,
    )
    .unwrap();
    assert!(
        cab.chromatograms.is_empty() && cba.chromatograms.is_empty(),
        "{}: chromatograms differ, first ours={:?}",
        reference.display(),
        cab.chromatograms.first().map(|c| c.id().to_string()),
    );
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} spectra differ, first ours={:?} reference={:?}",
        reference.display(),
        ab.spectra.len(),
        ab.spectra.first().map(|s| s.id().to_string()),
        ba.spectra.first().map(|s| s.id().to_string()),
    );
}

/// (input .d under ~/Data/public/rawbridge/tdf, oracle directory name). The synthetic files
/// blank one MS1 frame (frame 4) and one diaPASEF frame (frame 3) of public slices the way
/// frame 341 is stored; the Ultra 2 diaPASEF slice (PXD070049, frames 208-216) is 2 MB and
/// is not committed.
const STRICT: &[(&str, &str)] = &[
    ("PXD036134/EV1106_emptyframe_327-343.d", "ev1106"),
    (
        "PXD070049/Ultra_ddaPASEF_250pg_A_REP1_7521-7536.d",
        "Ultra_ddaPASEF_250pg_A_REP1_7521-7536",
    ),
    (
        "PXD039066/SCP_ddaPASEF_HeLa156pg_12033-12049.d",
        "SCP_ddaPASEF_HeLa156pg_12033-12049",
    ),
    (
        "PXD070049/Ultra2_diaPASEF_A_REP1_208-216.d",
        "Ultra2_diaPASEF_A_REP1_208-216",
    ),
    (
        "synthetic/EV1106_327-343_blank_ms1_4.d",
        "EV1106_327-343_blank_ms1_4",
    ),
    (
        "synthetic/Ultra2_diaPASEF_208-216_blank_dia_3.d",
        "Ultra2_diaPASEF_208-216_blank_dia_3",
    ),
    // Synchro-PASEF (PXD037766): one isolation window per scan, so the vendor reader passes
    // each diaPASEF frame whole, as with --passEntireDiaPasefFrame.
    (
        "PXD037766/SyS_4prot_3min_frames_601-611.d",
        "SyS_4prot_3min_frames_601-611",
    ),
    // Edits of the public slices above, each converted by the oracle: overlapping ddaPASEF
    // windows (frame 2, scans 315-370 over 360-386), overlapping diaPASEF windows (group 2,
    // 125-520 over 496-706), a diaPASEF frame without its DiaFrameMsMsInfo row (frame 3),
    // and an MS/MS frame of the pwiz corpus MRM file without its FrameMsMsInfo row (frame 1).
    (
        "synthetic/Ultra_dda_7521-7536_overlap_2.d",
        "Ultra_dda_7521-7536_overlap_2",
    ),
    (
        "synthetic/Ultra2_dia_208-216_overlap_g2.d",
        "Ultra2_dia_208-216_overlap_g2",
    ),
    (
        "synthetic/Ultra2_dia_208-216_noinfo_3.d",
        "Ultra2_dia_208-216_noinfo_3",
    ),
    ("synthetic/ThyroglobMRM_noinfo_1.d", "ThyroglobMRM_noinfo_1"),
    // TSF: the pwiz corpus urine file with frame 12's FrameMsMsInfo row deleted.
    ("synthetic/Urine_tsf_noinfo_12.d", "Urine_tsf_noinfo_12"),
    // prm-PASEF (MsMsType 10, PrmFrameMsMsInfo/PrmTargets; PXD036594, timsTOF Pro), frames
    // 3204-3224 renumbered 1-21, cut from the first 445 MB of analysis.tdf_bin.
    (
        "PXD036594/PRM_PQ500-C5eq_frames_3204-3224.d",
        "PRM_PQ500-C5eq_frames_3204-3224",
    ),
];

/// Missing values the vendor reader has its own rule for, on edited copies of public files
/// converted by the oracle:
/// - ddaPASEF rows whose Precursor is NULL or names no Precursors row (frame 2, first two
///   windows) are not isolations; a precursor whose MonoisotopicMz is NULL or 0 takes
///   IsolationMz as its selected ion m/z, not LargestPeakMz (moved by 0.5 Th in the copy);
/// - DiaFrameMsMsInfo rows in a ddaPASEF run are not used;
/// - TSF frames whose NumPeaks is 0 or NULL (frames 5 and 9) have no spectrum.
#[test]
fn missing_values_follow_the_oracle() {
    for (name, modes) in [
        (
            "Ultra_dda_7521-7536_precursor_gaps",
            &["perscan", "combined"][..],
        ),
        ("Ultra_dda_7521-7536_dia_rows", &["perscan", "combined"][..]),
        ("Urine_tsf_numpeaks", &["perscan"][..]),
    ] {
        for mode in modes {
            let cfg = ReaderConfig {
                combine_ion_mobility_spectra: *mode == "combined",
                ..ReaderConfig::default()
            };
            assert_matches_oracle(
                &public().join(format!("synthetic/{name}.d")),
                &public().join(format!("oracle/{name}/{mode}/{name}.mzML")),
                &cfg,
            );
        }
    }
}

/// TSF whose HasProfileSpectra is missing or is not 0 or 1: the oracle refuses both files, and
/// reading the line spectra instead would drop the profile spectra without a word.
#[test]
fn tsf_without_readable_spectrum_flags_fails_closed() {
    for name in ["Urine_tsf_flag_missing", "Urine_tsf_flag_text"] {
        let d = public().join(format!("synthetic/{name}.d"));
        if !d.exists() {
            require_fixtures::skip(d.display());
            continue;
        }
        let err = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .err()
            .unwrap_or_else(|| panic!("{name} was read"))
            .to_string();
        assert!(err.contains("HasProfileSpectra"), "{name}: {err}");
    }
}

/// A ddaPASEF frame without PasefFrameMsMsInfo rows (synthetic: frame 3 of the Ultra slice).
/// Per scan the vendor reader lists all its scans without a precursor; combined, it gives the
/// frame one spectrum but no TIC point, and msconvert fails writing the run with
/// "number of chromatogram times (91) does not match spectrum count (92)".
#[test]
fn ddapasef_frame_without_precursors() {
    let d = public().join("synthetic/Ultra_dda_7521-7536_noinfo_3.d");
    let reference = public()
        .join("oracle/Ultra_dda_7521-7536_noinfo_3/perscan/Ultra_dda_7521-7536_noinfo_3.mzML");
    assert_matches_oracle(&d, &reference, &ReaderConfig::default());
    if !d.exists() {
        return;
    }
    let cfg = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &cfg)
        .unwrap();
    let cl = msd.run.chromatogram_list_ptr.as_ref().unwrap();
    let err = cl.chromatogram(0, true).unwrap_err().to_string();
    assert!(
        err.contains("number of chromatogram times (91) does not match spectrum count (92)"),
        "{err}"
    );
}

#[test]
fn public_slices_match_the_oracle() {
    for (input, oracle) in STRICT {
        let d = public().join(input);
        let name = Path::new(input).file_stem().unwrap().to_str().unwrap();
        for (mode, combine) in [("perscan", false), ("combined", true)] {
            let cfg = ReaderConfig {
                combine_ion_mobility_spectra: combine,
                ..ReaderConfig::default()
            };
            let reference = public()
                .join("oracle")
                .join(oracle)
                .join(mode)
                .join(format!("{name}.mzML"));
            assert_matches_oracle(&d, &reference, &cfg);
        }
    }
}

/// 11-frame slices of seven more public runs with a calibration.sqlite (MassIVE), each frame with
/// its own AccumulationTime: m/z ModelType 1 with all terms (MSV000095216) and ModelType 2 (the
/// others), states by DataAnalysis and MetaboScape, and negative TIMS voltages (MSV000100748, a
/// timsTOF HT in negative mode).
#[test]
fn recalibrated_runs_match_the_oracle() {
    for name in [
        "recal_MSV000094038_5019-5030",
        "recal_MSV000095216_171-182",
        "recal_MSV000096291_1597-1608",
        "recal_MSV000096293_864-875",
        "recal_MSV000100513_2507-2518",
        "recal_MSV000100748_2264-2275",
        "recal_MSV000101494_173-184",
    ] {
        assert_synthetic(name, false);
        assert_synthetic(name, true);
    }
    // TSF (timsTOF fleX, ModelType 2): the first 12 frames.
    assert_synthetic("recal_MSV000094039_1-12", false);
}

fn assert_synthetic(name: &str, combine: bool) {
    let mode = if combine { "combined" } else { "perscan" };
    let cfg = ReaderConfig {
        combine_ion_mobility_spectra: combine,
        ..ReaderConfig::default()
    };
    assert_matches_oracle(
        &public().join(format!("synthetic/{name}.d")),
        &public().join(format!("oracle/{name}/{mode}/{name}.mzML")),
        &cfg,
    );
}

/// Which calibration state applies: edited copies of the MSV000098263 slice, each converted by
/// the oracle on a writable copy (the SDK ignores calibration.sqlite in a read-only folder).
/// The state with the highest Id that has HasFrameCalibrators = 1 and covers every frame, for
/// m/z and mobility, supplies both; without one the calibration of the acquisition applies.
#[test]
fn the_calibration_state_is_chosen_as_the_sdk_does() {
    for case in [
        "removed",         // no calibration.sqlite
        "empty",           // of 0 bytes
        "nostate",         // no rows
        "flag0",           // HasFrameCalibrators = 0 on state 3, whose C1 is changed
        "nomap2",          // state 3 lacks frame 3 for m/z; states 1 and 2 are changed
        "nomap3",          // every state lacks frame 3
        "incomplete_mz",   // state 3 lacks frame 4 for m/z; its mobility is changed
        "incomplete_tims", // state 3 lacks frame 4 for mobility; its m/z is changed
        "mz2",             // m/z rows only in states 1 and 2, state 2 changed
        "tims2",           // mobility rows only in states 1 and 2, state 2 changed
        "tims1",           // mobility rows only in state 1, changed
        "tims0",           // no mobility rows
        "digitizer",       // DigitizerDelay of state 3 changed
        "c4",              // C4 of state 3 changed
        "acctime",         // AccumulationTime of one frame changed
        "terms11",         // MSV000096291 slice with the 11-term correction of MSV000099025
    ] {
        assert_synthetic(&format!("recal_edge_{case}"), true);
    }
}

/// A MALDI TDF (ScanMode 20) of a timsTOF fleX, frames 5001-5006 of MassIVE's iprm
/// 250321_JB182_Pen12.d, and a copy with InstrumentSourceType 18 instead of 1: the oracle writes
/// electrospray ionization for both, since TimsDataImpl looks at the code only.
#[test]
fn maldi_tdf_matches_the_oracle() {
    for name in [
        "iprm_JB182_Pen12_5001-5006",
        "iprm_JB182_Pen12_5001-5006_source18",
    ] {
        assert_synthetic(name, false);
        assert_synthetic(name, true);
    }
}

/// The linear scales ignore a recalibration, so the reader refuses them when one applies.
#[test]
fn linear_scales_are_refused_on_a_recalibrated_run() {
    use rawbridge::bruker::tdf::{ErrorKind, TdfReader, TsfReader};
    let open = |name: &str| TdfReader::open(fixtures().join(format!("{name}.d"))).unwrap();
    let reader = open("MSV000098263_recalibrated_frames_163-172");
    let state = reader.calibration_state().unwrap();
    assert_eq!((state.id(), state.source()), (3, "nupf"));
    let mz = reader.linear_mz_scale().unwrap_err();
    let mobility = reader.linear_mobility_scale().unwrap_err();
    assert_eq!(mz.kind(), ErrorKind::Unsupported);
    assert_eq!(mobility.kind(), ErrorKind::Unsupported);
    let (mz, mobility) = (mz.to_string(), mobility.to_string());
    assert!(
        mz.contains("calibration_state") && mz.contains("mz_model"),
        "{mz}"
    );
    assert!(
        mobility.contains("calibration_state") && mobility.contains("mobility_model"),
        "{mobility}"
    );

    let reader = open("PXD036134_EV1106_frames_327-343");
    assert!(reader.calibration_state().is_none());
    assert!(reader.linear_mz_scale().is_ok() && reader.linear_mobility_scale().is_ok());

    let d = public().join("synthetic/recal_MSV000094039_1-12.d");
    if !d.exists() {
        require_fixtures::skip(d.display());
        return;
    }
    let reader = TsfReader::open(d).unwrap();
    assert!(reader.linear_mz_scale().is_err());
}

/// A chosen state that cannot be applied is refused. The oracle writes m/z of 0 for both.
#[test]
fn unusable_calibration_states_fail_closed() {
    for (case, message) in [
        ("model9", "m/z ModelType 9"),
        ("nodigitizer", "missing rows of the calibration state"),
    ] {
        let d = public().join(format!("synthetic/recal_edge_{case}.d"));
        if !d.exists() {
            require_fixtures::skip(d.display());
            continue;
        }
        let err = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .err()
            .unwrap_or_else(|| panic!("{case} was read"))
            .to_string();
        assert!(err.contains(message), "{case}: {err}");
    }
}

/// The SDK refuses TDF schema major version 4 ("TDF schema version 4.5 not supported.", the
/// oracle on a copy of the EV1106 slice with SchemaVersionMajor set to 4); so does the reader.
#[test]
fn schema_4_fails_as_the_sdk_does() {
    let d = public().join("synthetic/EV1106_schema4.d");
    if !d.exists() {
        require_fixtures::skip(d.display());
        return;
    }
    let err = ReaderBruker
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("TDF schema version 4.5 not supported."),
        "{err}"
    );
}

/// Copies of the committed fixtures with one fact changed: the reader fails closed on what no
/// oracle fixture verifies (another instrument for whole diaPASEF frames, negative-mode
/// prm-PASEF) and on a Frames.NumScans too large to allocate (2^32 on an empty frame, refused
/// by the TDF reader's `Limits` when the file is opened).
#[test]
fn unverified_runs_are_read_with_a_warning_and_oversized_ones_refused() {
    for (name, expected) in [
        (
            "synthetic/SyS_601-611_other_instrument.d",
            "whole diaPASEF frames compared with msconvert only on impacTEM-pt 3.0.21",
        ),
        (
            "synthetic/prm_3204-3224_negative.d",
            "prm-PASEF compared with msconvert only on timsTOF Pro 2.0.18.0",
        ),
    ] {
        let d = public().join(name);
        if !d.exists() {
            require_fixtures::skip(d.display());
            continue;
        }
        let (msd, warnings) = read_with_warnings(&d);
        assert!(msd.run.spectrum_list_ptr.unwrap().size() > 0, "{name}");
        assert!(
            warnings.iter().any(|w| w.contains(expected)),
            "{warnings:?}"
        );
    }
    for (name, expected) in [(
        "synthetic/SyS_601-611_numscans_huge.d",
        "field NumScans: resource limit scans exceeded: observed 4294967296, maximum 100000",
    )] {
        let d = public().join(name);
        if !d.exists() {
            require_fixtures::skip(d.display());
            continue;
        }
        let err = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{name}: {err}");
    }
}

fn read_with_warnings(d: &Path) -> (MSData, Vec<String>) {
    let (msd, warnings) = rawbridge_msdata::warning::collect(|| {
        ReaderBruker.read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
    });
    (msd.unwrap(), warnings)
}

/// A copy of a fixture run with every `from` in its `analysis.tdf` replaced by `to`.
fn edited(tag: &str, name: &str, from: &str, to: &str) -> PathBuf {
    assert_eq!(from.len(), to.len());
    let out = std::env::temp_dir()
        .join(format!("tdf-extras-{tag}-{}", std::process::id()))
        .join("run.d");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    for e in std::fs::read_dir(fixtures().join(name)).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), out.join(e.file_name())).unwrap();
    }
    let p = out.join("analysis.tdf");
    let mut b = std::fs::read(&p).unwrap();
    let mut found = 0;
    for i in 0..b.len() - from.len() {
        if b[i..].starts_with(from.as_bytes()) {
            b[i..i + from.len()].copy_from_slice(to.as_bytes());
            found += 1;
        }
    }
    assert!(found > 0 || from.is_empty(), "{from}");
    std::fs::write(&p, b).unwrap();
    out
}

/// A label or an LC trace that cannot be read is left out with one warning that names it; the
/// spectra are the same. Each of these refused the run.
#[test]
fn what_the_spectra_do_not_need_is_left_out() {
    let name = "PXD036134_EV1106_frames_327-343.d";
    let (whole, warnings) = read_with_warnings(&fixtures().join(name));
    assert_eq!(warnings, Vec::<String>::new());
    let lc = fixtures().join("lc_traces/chromatography-data.sqlite");
    let empty = Path::new("");
    for (tag, from, to, database, expected) in [
        (
            "source",
            "InstrumentSourceType",
            "InstrumentSourceTypX",
            None,
            vec!["ion source left out: InstrumentSourceType"],
        ),
        (
            "family",
            "InstrumentFamily",
            "InstrumentFamilX",
            None,
            vec!["InstrumentFamily \"\" is not timsTOF (9)"],
        ),
        (
            "nolc",
            "",
            "",
            Some(empty),
            vec!["LC traces (chromatography-data.sqlite) left out: "],
        ),
        (
            "lc",
            "",
            "",
            Some(lc.as_path()),
            vec![
                "LC trace \"Pump B pressure\" left out: ",
                "LC trace \"Tray\" left out: ",
                "LC trace \"Oven\" left out: ",
            ],
        ),
    ] {
        let d = edited(tag, name, from, to);
        match database {
            Some(p) if p == empty => {
                std::fs::write(d.join("chromatography-data.sqlite"), b"").unwrap();
            }
            Some(p) => {
                std::fs::copy(p, d.join("chromatography-data.sqlite")).unwrap();
            }
            None => {}
        }
        let (msd, warnings) = read_with_warnings(&d);
        assert_eq!(warnings.len(), expected.len(), "{tag}: {warnings:?}");
        for (w, e) in warnings.iter().zip(expected) {
            assert!(w.contains(e), "{tag}: {w}");
        }
        let (a, b) = (
            whole.run.spectrum_list_ptr.as_ref().unwrap(),
            msd.run.spectrum_list_ptr.as_ref().unwrap(),
        );
        assert_eq!(a.size(), b.size());
        for i in (0..a.size()).step_by(97) {
            let (a, b) = (a.spectrum(i, true).unwrap(), b.spectrum(i, true).unwrap());
            assert_eq!(
                arrays(&a.binary_data_array_ptrs),
                arrays(&b.binary_data_array_ptrs),
                "{tag}"
            );
        }
        let chromatograms = msd.run.chromatogram_list_ptr.unwrap();
        let ids: Vec<String> = (0..chromatograms.size())
            .map(|i| {
                chromatograms
                    .chromatogram(i, true)
                    .unwrap()
                    .identity
                    .id
                    .clone()
            })
            .collect();
        let traces: &[&str] = if tag == "lc" {
            &["Pump pressure", "TIC"]
        } else {
            &[]
        };
        assert_eq!(ids[2..], *traces, "{tag}");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }
}

/// A copy of a fixture run whose table on 4096-byte page `page` (one leaf) was edited: `edit` gets
/// the page and the position of its last cell.
fn edited_page(tag: &str, name: &str, page: usize, edit: impl FnOnce(&mut [u8], usize)) -> PathBuf {
    let d = edited(tag, name, "", "");
    let p = d.join("analysis.tdf");
    let mut b = std::fs::read(&p).unwrap();
    let page = &mut b[(page - 1) * 4096..page * 4096];
    let cells = usize::from(u16::from_be_bytes([page[3], page[4]]));
    let at = 8 + 2 * (cells - 1);
    let last = usize::from(u16::from_be_bytes([page[at], page[at + 1]]));
    edit(page, last);
    std::fs::write(&p, b).unwrap();
    d
}

/// The window table of a diaPASEF run is written with one mobility calibration. A file with two is
/// read without it.
#[test]
fn a_second_mobility_calibration_leaves_the_window_table_out() {
    let d = edited_page(
        "tims",
        "PXD037766_SyS_frames_601-611.d",
        15,
        |page, last| {
            // the only TimsCalibration row again, as row 2
            assert_eq!((page[0], page[4], page[last + 1]), (13, 1, 1));
            let copy = last - (4096 - last);
            page.copy_within(last..4096, copy);
            page[copy + 1] = 2;
            page[4] = 2;
            page[5..7].copy_from_slice(&(copy as u16).to_be_bytes());
            page[10..12].copy_from_slice(&(copy as u16).to_be_bytes());
        },
    );
    let (msd, warnings) = read_with_warnings(&d);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    let has = |w: &str| warnings.iter().filter(|x| x.contains(w)).count();
    assert_eq!(
        has("window table left out: the file has 2 TimsCalibration rows"),
        1,
        "{warnings:?}"
    );
    let params = &msd.instrument_configuration_ptrs[0].user_params;
    assert!(params.iter().all(|p| p.name != "DiaFrameMsMsWindowsTable"));
    assert!(msd.run.spectrum_list_ptr.unwrap().size() > 0);
}

/// A diaPASEF run whose `Frames` table is empty has no spectra, and no calibration to write the
/// window table with. Only an LZF file gets that far.
#[test]
fn a_diapasef_run_without_frames_opens_empty() {
    let name = "PXD037766_SyS_frames_601-611.d";
    let d = edited_page("noframes", name, 14, |page, _| {
        assert_eq!((page[0], page[4]), (13, 11));
        page[3..5].fill(0);
    });
    let p = d.join("analysis.tdf");
    let mut b = std::fs::read(&p).unwrap();
    // FramesTimeIndex
    b[25 * 4096 + 3..25 * 4096 + 5].fill(0);
    for (from, to) in [
        ("TimsCompressionType2", "TimsCompressionType1"),
        ("SchemaVersionMajor3", "SchemaVersionMajor2"),
    ] {
        let at = b.windows(from.len()).position(|w| w == from.as_bytes());
        let at = at.unwrap();
        b[at..at + to.len()].copy_from_slice(to.as_bytes());
    }
    std::fs::write(&p, b).unwrap();
    let (msd, warnings) = read_with_warnings(&d);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("window table left out: the file has no frames")),
        "{warnings:?}"
    );
    let params = &msd.instrument_configuration_ptrs[0].user_params;
    assert!(params.iter().all(|p| p.name != "DiaFrameMsMsWindowsTable"));
    assert_eq!(msd.run.spectrum_list_ptr.unwrap().size(), 0);
    let chromatograms = msd.run.chromatogram_list_ptr.unwrap();
    for i in 0..chromatograms.size() {
        chromatograms.chromatogram(i, true).unwrap();
    }
}

/// An isolation of a frame that is not in the file (an excerpt) belongs to no spectrum.
#[test]
fn an_isolation_of_a_missing_frame_is_skipped() {
    let name = "PXD036134_EV1106_frames_327-343.d";
    let (whole, _) = read_with_warnings(&fixtures().join(name));
    let d = edited_page("missing", name, 26, |page, last| {
        // a cell is its length, the record header and the values, the frame first
        assert_eq!((page[0], page[4]), (10, 13));
        let frame = last + 1 + usize::from(page[last + 1]);
        assert!((1..=17).contains(&page[frame]));
        page[frame] = 99;
    });
    let (msd, warnings) = read_with_warnings(&d);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("1 rows of PasefFrameMsMsInfo skipped") && warnings[0].contains("99"),
        "{warnings:?}"
    );
    assert_eq!(
        msd.run.spectrum_list_ptr.unwrap().size(),
        whole.run.spectrum_list_ptr.unwrap().size()
    );
}

/// `recalibrated_mz` moves the recorded precursor m/z, which keep the calibration of the
/// acquisition, onto the recalibrated MS1 peaks: median distance in ppm between
/// `Precursors.LargestPeakMz` and the nearest peak of the parent frame within three scans of
/// `ScanNumber`, as recorded and as mapped.
#[test]
fn recalibrated_precursors_hit_their_ms1_peaks() {
    use rawbridge::bruker::tdf::{MzModel, TdfReader, TsfReader};
    let distances = |d: &Path| -> (f64, f64) {
        let reader = TdfReader::open(d).unwrap();
        let mut pairs = Vec::new();
        for p in reader.precursors().unwrap() {
            let (parent, scan) = (p.parent.unwrap(), p.scan_number.unwrap() as usize);
            let frame = reader.read_frame(parent).unwrap();
            let model = reader.mz_model(parent).unwrap();
            let last = frame.scan_offsets.len() - 1;
            let first = frame.scan_offsets[scan.saturating_sub(3)];
            let end = frame.scan_offsets[(scan + 4).min(last)];
            let nearest = |mz: f64| {
                frame.tof_indices[first..end]
                    .iter()
                    .map(|&t| ((model.mz(f64::from(t)).unwrap() - mz) / mz * 1e6).abs())
                    .fold(f64::INFINITY, f64::min)
            };
            let recorded = nearest(p.largest_peak_mz);
            let mapped = nearest(reader.recalibrated_mz(parent, p.largest_peak_mz).unwrap());
            // a precursor whose peak is not in the slice's (denoised) parent frame says nothing
            if recorded.min(mapped) < 60.0 {
                pairs.push((recorded, mapped));
            }
        }
        assert!(
            pairs.len() >= 6,
            "{}: {} precursors",
            d.display(),
            pairs.len()
        );
        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        (
            median(pairs.iter().map(|p| p.0).collect()),
            median(pairs.iter().map(|p| p.1).collect()),
        )
    };
    // measured: 15.6 to 2.4 ppm, and 5.7 to 1.7 ppm over 61 precursors
    let mut runs = vec![fixtures().join("MSV000098263_recalibrated_frames_163-172.d")];
    let local = public().join("synthetic/recal_MSV000096293_864-875.d");
    if local.exists() {
        runs.push(local);
    } else {
        require_fixtures::skip(local.display());
    }
    for d in runs {
        let (recorded, mapped) = distances(&d);
        assert!(
            mapped < 3.0 && mapped < recorded / 2.0,
            "{}: {recorded} ppm as recorded, {mapped} ppm mapped",
            d.display()
        );
    }

    // TSF, exactly: a peak's m/z in the calibration of the acquisition maps to its m/z now.
    let d = public().join("synthetic/recal_MSV000094039_1-12.d");
    if d.exists() {
        let reader = TsfReader::open(&d).unwrap();
        let rows = reader.mz_calibrations().unwrap();
        for frame in reader.frames() {
            let row = rows.iter().find(|r| Some(r.id) == frame.mz_calibration_id);
            let (t1, t2) = (frame.t1.unwrap(), frame.t2.unwrap());
            let acquisition = MzModel::new(row.unwrap(), t1, t2).unwrap();
            let now = reader.mz_model(frame.id).unwrap();
            for index in [50_000.0, 150_000.0, 300_000.0] {
                let old = acquisition.mz(index).unwrap();
                let (mz, mapped) = (
                    now.mz(index).unwrap(),
                    reader.recalibrated_mz(frame.id, old).unwrap(),
                );
                assert!((mapped - mz).abs() < 1e-9, "{mapped} {mz}");
                assert!((old - mz).abs() > 1e-6, "the state moves {mz}");
            }
        }
        assert!(reader.recalibrated_mz(9999, 500.0).is_err());
    } else {
        require_fixtures::skip(d.display());
    }

    let plain = TdfReader::open(fixtures().join("PXD036134_EV1106_frames_327-343.d")).unwrap();
    assert_eq!(plain.recalibrated_mz(1, 622.0290).unwrap(), 622.0290);
}

/// The numbers of a spectrum's or chromatogram's arrays.
fn arrays(ptrs: &[BinaryDataArrayPtr]) -> Vec<&[f64]> {
    ptrs.iter().map(|a| &a.data[..]).collect()
}

/// One spectrum per TIMS scan: they are small and many, so worker threads take them in batches,
/// behind a filter too. A frame is one large spectrum and is taken alone.
#[test]
fn per_scan_spectra_are_read_ahead_in_batches() {
    let path = fixtures().join(format!("{}.d", FIXTURES[0]));
    let batch = |combine, filter: Option<&str>| {
        let config = ReaderConfig {
            combine_ion_mobility_spectra: combine,
            ..ReaderConfig::default()
        };
        let msd = ReaderBruker
            .read(path.to_str().unwrap(), &[], 0, &config)
            .unwrap();
        let mut list = msd.run.spectrum_list_ptr.clone().unwrap();
        if let Some(filter) = filter {
            let context = rawbridge_filters::FilterContext::new(&msd);
            list = rawbridge_filters::wrap_list(list, filter, &context).unwrap();
        }
        list.read_ahead_batch()
    };
    assert!(batch(false, None) > 1);
    assert_eq!(batch(false, Some("index 0-99")), batch(false, None));
    assert_eq!(batch(true, None), 1);
}

/// Hashing the source files reads all of them: only `convert`, which writes the hash, does it.
#[test]
fn only_convert_hashes_the_source_files() {
    let library = rawbridge::Settings::default().reader_config(rawbridge::Format::BrukerTdf);
    for (config, hashed) in [(ReaderConfig::default(), true), (library, false)] {
        let path = fixtures().join(format!("{}.d", FIXTURES[0]));
        let msd = ReaderBruker
            .read(path.to_str().unwrap(), &[], 0, &config)
            .unwrap();
        let files = &msd.file_description.source_file_ptrs;
        assert_eq!(files.len(), 2);
        for file in files {
            // where file names ignore case, convert finds and hashes the file itself
            let hashed = hashed && !path.join(&file.name).is_file();
            assert_eq!(file.params.has_cv_param(MS_SHA_1), hashed, "{}", file.name);
        }
    }
}
