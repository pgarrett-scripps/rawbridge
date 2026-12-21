// Slices of public timsTOF runs (PRIDE, CC0), checked against pwiz msconvert 3.0.26121.
//
// - PXD036134 timsTOF Pro 2 ddaPASEF, frames 327-343 renumbered 1-17. Frame 15 (341) has no
//   peaks as acquired (Frames.NumPeaks = 0, stored as an 8-byte header with no Zstandard
//   payload): the vendor reader lists no per-scan spectrum for it and lists the frames after
//   it normally.
// - PXD070049 timsTOF Ultra ddaPASEF, frames 7521-7536 less 7522-7525 (their precursors come
//   from the MS1 frame before the slice).
// - PXD039066 timsTOF SCP ddaPASEF, frames 12033-12049 less 12034-12035 (same reason).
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

use msc_diff::{DiffConfig, diff_spectrum_list};
use rawbridge::adapters::bruker::ReaderBruker;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};

const FIXTURES: &[&str] = &[
    "PXD036134_EV1106_frames_327-343",
    "PXD070049_Ultra_ddaPASEF_frames_7521-7536",
    "PXD039066_SCP_ddaPASEF_frames_12033-12049",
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

/// Options with no oracle output fail closed with an error naming them, on a committed slice.
#[test]
fn unverified_options_fail_closed() {
    let d = fixtures().join(format!("{}.d", FIXTURES[0]));
    let cases = [
        (
            ReaderConfig {
                pass_entire_dia_pasef_frame: true,
                ..Default::default()
            },
            "--passEntireDiaPasefFrame",
        ),
        (
            ReaderConfig {
                combine_ion_mobility_spectra: true,
                sort_and_jitter: true,
                ..Default::default()
            },
            "sortAndJitter",
        ),
    ];
    for (cfg, name) in cases {
        let err = ReaderBruker
            .read(d.to_str().unwrap(), &[], 0, &cfg)
            .unwrap_err();
        assert!(err.to_string().contains(name), "{name}: {err}");
    }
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
    // Text of 1/K0 values may differ from the SDK in the last bits; nothing else may.
    let ulp_only = ab.spectra.len() == ba.spectra.len()
        && ab.spectra.len() == ba.spectra.len()
        && ab
            .spectra
            .iter()
            .zip(&ba.spectra)
            .all(|(x, y)| last_bits_only(x, y));
    assert!(
        ulp_only || (ab.spectra.is_empty() && ba.spectra.is_empty()),
        "{}: {} spectra differ, first ours={:?} reference={:?}",
        reference.display(),
        ab.spectra.len(),
        ab.spectra.first().map(|s| s.id().to_string()),
        ba.spectra.first().map(|s| s.id().to_string()),
    );
}

/// True if two diff residues are equal except for numbers that agree to 1e-14 relative: the
/// text of 1/K0 values (ion mobility limits, diaPASEF WindowGroup) differs from the SDK in
/// the last bits (docs/differences/reader-bruker.md). Binary arrays are not involved: a
/// residue with an array differs by more than text.
fn last_bits_only(x: &SpectrumPtr, y: &SpectrumPtr) -> bool {
    if !x.binary_data_array_ptrs.is_empty() || !y.binary_data_array_ptrs.is_empty() {
        return false;
    }
    let split = |s: &SpectrumPtr| -> Vec<String> {
        format!("{s:?}")
            .split([',', ' ', '"', '{', '}'])
            .map(str::to_owned)
            .collect()
    };
    let (a, b) = (split(x), split(y));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(u, v)| {
            u == v
                || matches!((u.parse::<f64>(), v.parse::<f64>()),
                    (Ok(p), Ok(q)) if (p - q).abs() <= 1e-14 * q.abs())
        })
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
];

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
