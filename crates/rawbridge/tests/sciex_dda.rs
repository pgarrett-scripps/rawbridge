// Data-dependent (IDA/DDA) TOF acquisitions against ProteoWizard msconvert 3.0.26121 (docker
// image `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`) on the
// same files: every chromatogram, and the spectra of `--filter "index A-B"` slices. The inputs
// are public (CC0) and not in the repository; each case is skipped when its .wiff, .wiff.scan
// or oracle slice is missing. Inputs under ~/Data/public/rawbridge/sciex/<accession>/, oracle
// output under <accession>/oracle/index-A-B/ (see docs/differences/reader-sciex.md, Parity).
//
// - PXD069939 `20221129_DDA_PBQC_HF75_9_uL.wiff` (TripleTOF 5600+, Analyst TF 1.8.0, positive,
//   1 TOF MS + 30 TOF product-ion experiments, CE 10 with spread 5)
// - PXD070374 `20260311_RD_CID_C1RB57_ClassI_CID_acc30ms_rep2.wiff` (ZenoTOF 7600, SCIEX OS
//   3.4.5, positive, 1 + 45 experiments, rolling collision energy)
// - MTBLS11360 `Col-0-1_N.wiff` (TripleTOF 6600, Analyst TF 1.8.1, negative, 1 + 12
//   experiments, CE -30 with spread 15)
// - PXD028735 `LFQ_TTOF5600_DDA_Condition_A_Sample_Alpha_01.wiff` (TripleTOF 5600, Analyst TF 1.7,
//   positive)
// - PXD028735 `LFQ_TTOF6600_DDA_Condition_A_Sample_Alpha_01.wiff` (TripleTOF 6600, positive; its
//   ExperimentHeaderEx holds 1 at 0x3A, 0 in the others; oracle slices in `6600-index-A-B/`)

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::sciex::ReaderABI;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Data/public/rawbridge/sciex"))
}

fn present(paths: &[&Path]) -> bool {
    let ok = paths.iter().all(|p| p.is_file());
    if !ok {
        require_fixtures::skip(format!("missing one of {paths:?}"));
    }
    ok
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

/// The only `.mzML` in `dir`.
fn oracle_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|x| x == "mzML"))
}

/// Run 0 of `wiff` against the oracle slice `index first..first+n` in `slice_dir`: run id, start
/// time, instrument configuration, every chromatogram, and the slice's spectra.
fn assert_slice_matches(wiff: &Path, slice_dir: &Path, first: usize, last_slice: bool) {
    assert_slice_matches_except(wiff, slice_dir, first, last_slice, 0);
}

/// [`assert_slice_matches`], where pwiz writes the m/z of TDC bin 0 (about 3e-7) as the base peak
/// m/z of exactly `bin0` spectra (docs/differences/reader-sciex.md). That parameter is left out
/// of the diff on those spectra; everything else is compared.
fn assert_slice_matches_except(
    wiff: &Path,
    slice_dir: &Path,
    first: usize,
    last_slice: bool,
    bin0: usize,
) {
    let scan = PathBuf::from(format!("{}.scan", wiff.display()));
    let Some(reference) = oracle_in(slice_dir) else {
        require_fixtures::skip(format!("no oracle mzML in {}", slice_dir.display()));
        return;
    };
    if !present(&[wiff, &scan, &reference]) {
        return;
    }
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("a data-dependent .wiff is read");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle slice");
    assert_eq!(ours.run.id, theirs.run.id);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.instrument_configuration_ptrs[0].params.cv_params,
        theirs.instrument_configuration_ptrs[0].params.cv_params
    );

    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{}: chromatograms differ, first ours={:?} oracle={:?}",
        reference.display(),
        ab.chromatograms.first().map(|c| c.id().to_string()),
        ba.chromatograms.first().map(|c| c.id().to_string()),
    );

    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert!(b.size() > 0, "empty oracle slice");
    assert!(first + b.size() <= a.size());
    if last_slice {
        assert_eq!(a.size(), first + b.size(), "spectra past the oracle's last");
    }
    // pwiz's index filter renumbers the slice from 0.
    let (mut subset, mut oracle) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    let mut without_position = 0;
    for k in 0..b.size() {
        let mut s = (*a.spectrum(first + k, true).unwrap()).clone();
        let mut t = (*b.spectrum(k, true).unwrap()).clone();
        s.identity.index = k;
        if t.params
            .cv_params
            .iter()
            .any(|p| p.cvid == MS_base_peak_m_z && p.value.parse::<f64>().is_ok_and(|v| v < 1.0))
        {
            without_position += 1;
            for x in [&mut s, &mut t] {
                x.params.cv_params.retain(|p| p.cvid != MS_base_peak_m_z);
            }
        }
        subset.spectra.push(Arc::new(s));
        oracle.spectra.push(Arc::new(t));
    }
    assert_eq!(without_position, bin0, "spectra with pwiz's bin 0 m/z");
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&subset, &oracle, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} spectra differ, first ours={:?} oracle={:?}",
        reference.display(),
        ab.spectra.len(),
        ab.spectra.first().map(|s| s.id().to_string()),
        ba.spectra.first().map(|s| s.id().to_string()),
    );
}

fn case(accession: &str, wiff: &str, first: usize, last: usize) {
    case_ending(accession, wiff, first, last, false);
}

/// `last_slice`: the oracle slice reaches the end of the spectrum list.
fn case_ending(accession: &str, wiff: &str, first: usize, last: usize, last_slice: bool) {
    let Some(root) = root() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return;
    };
    let dir = root.join(accession);
    assert_slice_matches(
        &dir.join(wiff),
        &dir.join(format!("oracle/index-{first}-{last}")),
        first,
        last_slice,
    );
}

#[test]
fn tripletof_5600_dda_start() {
    case("PXD069939", "20221129_DDA_PBQC_HF75_9_uL.wiff", 0, 299);
}

#[test]
fn tripletof_5600_dda_mid_gradient() {
    case(
        "PXD069939",
        "20221129_DDA_PBQC_HF75_9_uL.wiff",
        30000,
        30299,
    );
}

const TTOF5600: &str = "LFQ_TTOF5600_DDA_Condition_A_Sample_Alpha_01.wiff";

/// Component ID `TripleTOF 5600`, without the plus of PXD069939.
#[test]
fn tripletof_5600_without_plus_dda_start() {
    case("PXD028735", TTOF5600, 0, 299);
}

#[test]
fn tripletof_5600_without_plus_dda_mid_gradient() {
    case("PXD028735", TTOF5600, 15000, 15299);
}

#[test]
fn tripletof_5600_without_plus_dda_end() {
    let Some(root) = root() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return;
    };
    let dir = root.join("PXD028735");
    assert_slice_matches_except(
        &dir.join(TTOF5600),
        &dir.join("oracle/index-29200-29499"),
        29200,
        true,
        47,
    );
}

#[test]
fn zenotof_7600_dda_start() {
    case(
        "PXD070374",
        "20260311_RD_CID_C1RB57_ClassI_CID_acc30ms_rep2.wiff",
        0,
        299,
    );
}

#[test]
fn zenotof_7600_dda_mid_gradient() {
    case(
        "PXD070374",
        "20260311_RD_CID_C1RB57_ClassI_CID_acc30ms_rep2.wiff",
        20000,
        20299,
    );
}

/// PXD028735 holds several files, so its slices are named by instrument.
fn pxd028735_6600(first: usize, last: usize, last_slice: bool) {
    let Some(root) = root() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return;
    };
    let dir = root.join("PXD028735");
    assert_slice_matches(
        &dir.join("LFQ_TTOF6600_DDA_Condition_A_Sample_Alpha_01.wiff"),
        &dir.join(format!("oracle/6600-index-{first}-{last}")),
        first,
        last_slice,
    );
}

/// The bin step is a u16: read as a u32 it was rejected, and every m/z was silently compressed.
#[test]
fn tripletof_6600_positive_dda_start() {
    pxd028735_6600(0, 299, false);
}

#[test]
fn tripletof_6600_positive_dda_mid_gradient() {
    pxd028735_6600(30000, 30299, false);
}

#[test]
fn tripletof_6600_positive_dda_end() {
    pxd028735_6600(61200, 61999, true);
}

#[test]
fn tripletof_6600_negative_dda_start() {
    case("MTBLS11360", "Col-0-1_N.wiff", 0, 299);
}

#[test]
fn tripletof_6600_negative_dda_mid_gradient() {
    case("MTBLS11360", "Col-0-1_N.wiff", 3000, 3299);
}

/// The acquisition stopped after the MS1 scan of cycle 1060: pwiz lists cycles 1..1059 only.
#[test]
fn tripletof_6600_negative_dda_end_drops_partial_cycle() {
    case_ending("MTBLS11360", "Col-0-1_N.wiff", 8190, 8499, true);
}

// Low Q1 resolution: PXD015129 `naive_esp_f28.wiff` (TripleTOF 5600, Analyst TF 1.6; + scan, 82 MB;
// 6268 spectra), whose MS2 isolation windows are +-1.0. The setting was not read and every
// file's reported as +-0.5.
#[test]
fn low_q1_resolution_dda_start() {
    case("PXD015129", "naive_esp_f28.wiff", 0, 99);
}

#[test]
fn low_q1_resolution_dda_mid_gradient() {
    case("PXD015129", "naive_esp_f28.wiff", 3000, 3299);
}

#[test]
fn low_q1_resolution_dda_end() {
    case_ending("PXD015129", "naive_esp_f28.wiff", 5968, 6267, true);
}
