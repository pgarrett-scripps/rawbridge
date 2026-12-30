// SCIEX acquisition modes beyond the pwiz fixtures, against ProteoWizard msconvert 3.0.26121 (docker
// image `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`) on the
// same public files. The inputs are not in the repository; each case is skipped when its
// .wiff, .wiff.scan or oracle output is missing. Inputs under
// ~/Data/public/rawbridge/sciex/<accession>/, oracle output under <accession>/oracle/: a whole
// conversion in `default-<file stem>/` (one mzML per sample, named by run id) or a pwiz
// `--filter "index A-B"` slice in `index-A-B/` (see docs/differences/reader-sciex.md, Parity).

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

fn input(accession: &str, wiff: &str) -> Option<PathBuf> {
    let w = root()?.join(accession).join(wiff);
    let scan = PathBuf::from(format!("{}.scan", w.display()));
    // MTBLS664's scans are in the .wiff.
    let ok = match accession {
        "MTBLS664" => present(&[&w]),
        _ => present(&[&w, &scan]),
    };
    ok.then_some(w)
}

/// Run metadata and every chromatogram of `ours` against `theirs`.
fn assert_header_and_chromatograms(ours: &MSData, theirs: &MSData, what: &str) {
    assert_eq!(ours.run.id, theirs.run.id, "{what}");
    assert_eq!(
        ours.run.start_time_stamp, theirs.run.start_time_stamp,
        "{what}"
    );
    assert_eq!(
        ours.instrument_configuration_ptrs[0].params.cv_params,
        theirs.instrument_configuration_ptrs[0].params.cv_params,
        "{what}"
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
        "{what}: {} chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.len(),
        ab.chromatograms.first().map(|c| c.id().to_string()),
        ba.chromatograms.first().map(|c| c.id().to_string()),
    );
}

/// What a diff kept of a spectrum: its id, parameters, scans, precursors and array lengths.
fn sketch(s: Option<&SpectrumPtr>) -> String {
    let Some(s) = s else {
        return "none".into();
    };
    format!(
        "{} params={:?} scans={:?} precursors={:?} arrays={:?}",
        s.id(),
        s.params,
        s.scan_list,
        s.precursors,
        s.binary_data_array_ptrs
            .iter()
            .map(|a| a.data.len())
            .collect::<Vec<_>>()
    )
}

fn assert_spectra(a: &dyn SpectrumList, b: &dyn SpectrumList, what: &str) {
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{what}: {} spectra differ\nours:   {}\noracle: {}",
        ab.spectra.len(),
        sketch(ab.spectra.first()),
        sketch(ba.spectra.first()),
    );
}

/// Run 0 of `wiff` against the oracle slice `index first..=last`: header, every chromatogram,
/// and the slice's spectra (pwiz's index filter renumbers them from 0). `last_slice`: the slice
/// reaches the end of the spectrum list.
fn slice_case(accession: &str, wiff: &str, first: usize, last: usize, last_slice: bool) {
    let Some(wiff) = input(accession, wiff) else {
        return;
    };
    let dir = wiff
        .parent()
        .unwrap()
        .join(format!("oracle/index-{first}-{last}"));
    let Some(reference) = oracle_in(&dir) else {
        require_fixtures::skip(format!("no oracle mzML in {}", dir.display()));
        return;
    };
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("read .wiff");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle slice");
    let what = reference.display().to_string();
    assert_header_and_chromatograms(&ours, &theirs, &what);
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(b.size(), last + 1 - first, "{what}: slice size");
    assert!(last < a.size(), "{what}: {} spectra", a.size());
    if last_slice {
        assert_eq!(a.size(), last + 1, "{what}: spectra past the oracle's last");
    }
    let mut subset = SpectrumListSimple::default();
    for k in 0..b.size() {
        let mut s = (*a.spectrum(first + k, true).unwrap()).clone();
        s.identity.index = k;
        subset.spectra.push(Arc::new(s));
    }
    assert_spectra(&subset, b.as_ref(), &what);
}

/// Every run of `wiff` against the whole default conversion in `oracle/default-<stem>/`, one
/// mzML per sample named by run id; returns the number of runs compared.
fn whole_case(accession: &str, wiff: &str, cfg: &ReaderConfig) -> usize {
    whole_case_except(accession, wiff, cfg, &[])
}

/// [`whole_case`], where the runs in `failing` (0-based) must fail to read, as they do under
/// pwiz (a sample without a scan index); returns the number of runs compared.
fn whole_case_except(accession: &str, wiff: &str, cfg: &ReaderConfig, failing: &[usize]) -> usize {
    let Some(wiff) = input(accession, wiff) else {
        return 0;
    };
    let stem = wiff.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = wiff
        .parent()
        .unwrap()
        .join(format!("oracle/default-{stem}"));
    if !dir.is_dir() {
        require_fixtures::skip(format!("no oracle output in {}", dir.display()));
        return 0;
    }
    let path = wiff.to_str().unwrap();
    let runs = ReaderABI.run_count(path, &[]).expect("run count");
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    let mut compared = 0;
    for run in 0..runs {
        if failing.contains(&run) {
            assert!(
                ReaderABI.read(path, &[], run, cfg).is_err(),
                "{path} run {run} should fail to read"
            );
            continue;
        }
        compared += 1;
        let ours = ReaderABI
            .read(path, &[], run, cfg)
            .unwrap_or_else(|e| panic!("{path} run {run}: {e}"));
        // msconvert names the k-th run with an id already written "<id> (k).mzML".
        let k = seen.entry(ours.run.id.clone()).or_default();
        *k += 1;
        let file = if *k == 1 {
            format!("{}.mzML", ours.run.id)
        } else {
            format!("{} ({k}).mzML", ours.run.id)
        };
        let reference = dir.join(file);
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference)
            .unwrap_or_else(|e| panic!("{}: {e}", reference.display()));
        // msconvert also gives the run of a repeated id that name; the reader does not.
        let mut ours = ours;
        if *k > 1 {
            ours.run.id = format!("{} ({k})", ours.run.id);
        }
        let what = reference.display().to_string();
        assert_header_and_chromatograms(&ours, &theirs, &what);
        assert_spectra(
            ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            &what,
        );
    }
    compared
}

// Analyst TF SWATH with rolling collision energy: PXD066161 `SWATH_mFPE_no_15.wiff` (TripleTOF
// 6600, Analyst TF, positive, 1 TOF MS + 100 variable windows, per-window CE 22.08..., spread 5).
#[test]
fn analyst_tf_swath_rolling_ce_start() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 0, 299, false);
}

#[test]
fn analyst_tf_swath_rolling_ce_middle() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 40000, 40299, false);
}

#[test]
fn analyst_tf_swath_rolling_ce_end() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 87570, 87869, true);
}

// Negative SWATH: MTBLS851 `fresh_Mar1_neg.wiff` (TripleTOF 5600, Analyst TF 1.6, negative, 1
// TOF MS + 48 windows, CE -45 with spread 35, two or three mass ranges per experiment).
#[test]
fn negative_swath_start() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 0, 299, false);
}

#[test]
fn negative_swath_middle() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 30000, 30299, false);
}

#[test]
fn negative_swath_end() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 59164, 59463, true);
}

// Fixed precursors: PXD002537 `20150520_MRM_HIS_AS_13_S6_240min_prop_try.wiff` (TripleTOF 6600,
// Analyst TF 1.7, 1 TOF MS + 50 product-ion experiments of one precursor each, neither SWATH nor
// data-dependent).
const PXD002537: &str = "20150520_MRM_HIS_AS_13_S6_240min_prop_try.wiff";

#[test]
fn fixed_precursors_start() {
    slice_case("PXD002537", PXD002537, 0, 299, false);
}

#[test]
fn fixed_precursors_middle() {
    slice_case("PXD002537", PXD002537, 45000, 45299, false);
}

#[test]
fn fixed_precursors_end() {
    slice_case("PXD002537", PXD002537, 91719, 92018, true);
}

// Data-dependent QSTAR Elite: PXD001561 `110606_phosbabu_c2.wiff` (Analyst QS 2.0, the mass
// spectrometer in the method's second device, no `SWATHMethod` table).
#[test]
fn qstar_elite_ida_start() {
    slice_case("PXD001561", "110606_phosbabu_c2.wiff", 0, 299, false);
}

#[test]
fn qstar_elite_ida_middle() {
    // Spectrum 7401 has the m/z of TDC bin 0 as its base peak m/z.
    slice_case("PXD001561", "110606_phosbabu_c2.wiff", 7400, 7699, false);
}

#[test]
fn qstar_elite_ida_end() {
    slice_case("PXD001561", "110606_phosbabu_c2.wiff", 13853, 14152, true);
}

// The BPC at records without data depends on the experiment's first record: MSV000079132
// `130204_0004_D689_OC_rep2.wiff` (TripleTOF 5600, Analyst TF, IDA of 30).
#[test]
fn bpc_of_records_without_data() {
    slice_case(
        "MSV000079132",
        "130204_0004_D689_OC_rep2.wiff",
        0,
        299,
        false,
    );
}

// The scans in the `.wiff` itself, no `.wiff.scan`: MTBLS664 (QTRAP 5500, negative MRM).
#[test]
fn scans_inside_the_wiff() {
    let compared = whole_case(
        "MTBLS664",
        "KIT3-0-5504_1020804084_71_1_1_1_00_1020803910.wiff",
        &ReaderConfig::default(),
    );
    assert!(compared <= 1);
}

// Negative MRM, unscheduled: ZEN22807392 `Data_1_4-HNE_SWY_CRFD_20.wiff` (QTRAP 5500, 20
// samples, 51 transitions, CE -50..; Zenodo, CC BY 4.0).
#[test]
fn negative_mrm_qtrap_5500() {
    whole_case(
        "ZEN22807392",
        "Data_1_4-HNE_SWY_CRFD_20.wiff",
        &ReaderConfig::default(),
    );
}

// Negative MRM, unscheduled: MTBLS143 `51803_R016_GL_LU_20121121.wiff` (QTRAP 6500, 60 samples,
// 104 transitions; MetaboLights).
#[test]
fn negative_mrm_qtrap_6500() {
    whole_case(
        "MTBLS143",
        "51803_R016_GL_LU_20121121.wiff",
        &ReaderConfig::default(),
    );
}

// Polarity switching with scheduled MRM (sMRM Pro, stored windows per experiment): MTBLS14720
// `e11.wiff` (QTRAP 6500+, experiment 1 negative with 78 transitions, experiment 2 positive
// with 2; CC0).
#[test]
fn polarity_switching_scheduled_mrm() {
    whole_case("MTBLS14720", "e11.wiff", &ReaderConfig::default());
}

#[test]
fn polarity_switching_srm_as_spectra_fails_closed() {
    let Some(wiff) = input("MTBLS14720", "e11.wiff") else {
        return;
    };
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    assert!(
        ReaderABI
            .read(wiff.to_str().unwrap(), &[], 0, &cfg)
            .is_err()
    );
}

// Scheduled MRM without stored windows (the chromatograms' extent follows the method's windows
// and the data): ZEN7845394 `QC-1.wiff` (QTRAP 6500+, 226 positive and 208 negative
// transitions), PXD005017 (QTRAP 4500, 740 transitions, no `MassRangeExEx`) and MTBLS14273
// `001_Blank_1.wiff` (SCIEX Triple Quad 7500; two scheduled experiments with per-transition
// windows, then an unscheduled one). Every chromatogram, strict.
#[test]
fn scheduled_mrm_method_windows_qtrap_6500() {
    whole_case("ZEN7845394", "QC-1.wiff", &ReaderConfig::default());
}

const PXD005017: &str = "Mix-moss_20160630_sMRM_6minWindow_30minGrad_60minTotal_3ulinj_01.wiff";

#[test]
fn scheduled_mrm_method_windows_qtrap_4500() {
    whole_case("PXD005017", PXD005017, &ReaderConfig::default());
}

/// `--srmAsSpectra` on the same file: a spectrum of every transition for each cycle with counts.
#[test]
fn scheduled_mrm_method_windows_srm_as_spectra() {
    let Some(wiff) = input("PXD005017", PXD005017) else {
        return;
    };
    let dir = wiff.parent().unwrap().join("oracle/srmasspectra");
    let Some(reference) = oracle_in(&dir) else {
        require_fixtures::skip(format!("no oracle mzML in {}", dir.display()));
        return;
    };
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &cfg)
        .expect("read .wiff");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!((a.size(), b.size()), (718, 718));
    assert_spectra(a.as_ref(), b.as_ref(), "PXD005017 srmAsSpectra");
}

#[test]
fn scheduled_mrm_method_windows_triple_quad_7500() {
    whole_case("MTBLS14273", "001_Blank_1.wiff", &ReaderConfig::default());
}

// Several acquisition methods in one file, each sample naming its own in SampleTable, and
// single-experiment Q1 and product ion scans: MTBLS15115 `C13-AKG-NEG.wiff` (+ scan; QTRAP 5500,
// Analyst; 7 samples on 7 methods: 3 Q1 scans, 2 product ion scans, 2 MRM; MetaboLights, CC0).
// Every chromatogram and spectrum of every run, strict.
#[test]
fn per_sample_methods_q1_and_product_ion_scans() {
    assert_eq!(
        whole_case("MTBLS15115", "C13-AKG-NEG.wiff", &ReaderConfig::default()),
        if input("MTBLS15115", "C13-AKG-NEG.wiff").is_some() {
            7
        } else {
            0
        }
    );
}

// Precursor ion and neutral loss scans: MTBLS143 `51803_R014_SGN_PL_20121126.wiff` (+ scan;
// QTRAP 5500, Analyst, negative; 66 samples on 3 methods, each 50 precursor ion experiments then
// one neutral loss; MetaboLights, CC0). Every chromatogram and spectrum of every run, strict;
// samples 2 and 34 have no scan index and fail, as under pwiz (no oracle output for them).
#[test]
fn precursor_ion_and_neutral_loss_scans() {
    let wiff = "51803_R014_SGN_PL_20121126.wiff";
    assert_eq!(
        whole_case_except("MTBLS143", wiff, &ReaderConfig::default(), &[1, 33]),
        if input("MTBLS143", wiff).is_some() {
            64
        } else {
            0
        }
    );
}

// MTBLS143 `51803_R014_SGP_PL_20121126.wiff` (QTRAP 5500): positive precursor ion and neutral loss
// scans over three periods (10 cycles of 1 experiment, 10 of 2, 20 of 27, the last cut short), 65
// samples, the last without a scan index.
#[test]
fn positive_precursor_ion_scans_over_periods() {
    let runs = whole_case_except(
        "MTBLS143",
        "51803_R014_SGP_PL_20121126.wiff",
        &ReaderConfig::default(),
        &[64],
    );
    assert!(runs == 64 || runs == 0, "{runs} runs");
}

// MRM-triggered EPI (QTRAP IDA): PXD009850 `B5801_rep2.wiff` (QTRAP 5500, Analyst 1.6.2, 3
// samples, experiment 1 MRM, experiment 2 EPI; PRIDE, CC0) and PXD022088 `Rcor2KOESC1.wiff`
// (QTRAP 6500+, Analyst 1.6.3; every EPI m/z 0.001 below the grid). Every chromatogram and spectrum.
#[test]
fn mrm_triggered_epi_qtrap_5500() {
    whole_case("PXD009850", "B5801_rep2.wiff", &ReaderConfig::default());
}

#[test]
fn mrm_triggered_epi_qtrap_6500_plus() {
    whole_case("PXD022088", "Rcor2KOESC1.wiff", &ReaderConfig::default());
}

// PXD001824 (4000 QTRAP): enhanced MS, enhanced resolution, then six EPI experiments with
// precursor charge states; every chromatogram and 4287 spectra.
#[test]
fn ion_trap_survey_with_epi_4000_qtrap() {
    whole_case(
        "PXD001824",
        "02222013_Ecoli_MP_standardCond_chymo_wash2.wiff",
        &ReaderConfig::default(),
    );
}

/// Files with one thing about them changed (docs/differences/reader-sciex.md, "Odd files"), each
/// converted by msconvert too: the file, the runs (0-based) that both fail to read, and what the
/// warnings of the other runs say, one fragment per warning (of the first run that warns).
const EDITED: &[(&str, &[usize], &[&str])] = &[
    // A log without the mass spectrometer's line, or no log (MTBLS14720 e11.wiff).
    (
        "00_noMassSpecLine.wiff",
        &[],
        &["names no mass spectrometer"],
    ),
    // The copy's log is renamed `Lpg`, which is one more stream not known.
    (
        "01_noLog.wiff",
        &[],
        &["Lpg not read", "names no mass spectrometer"],
    ),
    ("02_unknownChild.wiff", &[], &["sample 1: "]),
    ("recordNumber.wiff", &[], &[]),
    ("sMRMEX2.wiff", &[], &[]),
    // Scheduled transitions: no stored windows, windows the method does not announce, a method of
    // scheduled and unscheduled experiments, no retention time, no name.
    (
        "26_windowsMissing.wiff",
        &[],
        &["SampleDAN not read", "no stored windows"],
    ),
    ("27_windowsShort.wiff", &[0], &[]),
    ("windowsUnannounced.wiff", &[], &[]),
    ("rt0.wiff", &[], &[]),
    ("rt0method.wiff", &[], &[]),
    ("unnamed.wiff", &[], &[]),
    // Twenty samples (ZEN22807392): one of another instrument, or with a missing, empty or cut
    // scan index.
    ("06_mixedInstrument.wiff", &[], &[]),
    ("08_sample2NoIdx.wiff", &[1], &[]),
    ("10_sample2IdxEmpty.wiff", &[1], &[]),
    ("11_sample2IdxPart.wiff", &[1], &[]),
    ("12_scanCut.wiff", &[18, 19], &[]),
    ("13_emptyRecord.wiff", &[], &[]),
    ("24_mrmNoCE.wiff", &[], &[]),
    ("25_mrmNanDP.wiff", &[], &[]),
    // LC traces with another unit, sampling rate or name, or a cut last row (PXD022088).
    ("14_unitBar.wiff", &[], &[]),
    ("17_cutDevData.wiff", &[], &[]),
    ("rate1.wiff", &[], &[]),
    ("nameOther.wiff", &[], &[]),
    // EPI on other instruments, in negative mode, with other collision energies, resolution
    // settings and charge states.
    ("18_epi4500.wiff", &[], &[]),
    ("19_epi4000.wiff", &[], &[]),
    ("20_epiTQ.wiff", &[], &[]),
    ("epiNegative.wiff", &[], &[]),
    ("22_epiCEdiffer.wiff", &[], &[]),
    ("23_epiNoCE.wiff", &[], &[]),
    ("28_emptyChargesEx.wiff", &[], &[]),
    // PXD001824 with the last byte of its charge table cut off: the other charges stay.
    (
        "chargesCut1.wiff",
        &[],
        &["charge of 1 of 2262 data-dependent scans"],
    ),
    ("epiQ1res2.wiff", &[], &[]),
    ("epiQ1res3.wiff", &[], &[]),
    // Q1, product ion and MRM methods on another instrument, in positive mode, and with a sample of
    // a method that does not exist (MTBLS15115); precursor ion scans with other Q3 settings.
    ("21_gridTQ4500.wiff", &[], &[]),
    ("gridPositive.wiff", &[], &[]),
    ("tableMethod99.wiff", &[2], &[]),
    // The older transition layout with a transition that counted nothing (pwiz's Enolase file).
    ("enolaseZero.wiff", &[], &[]),
];

fn edited_config() -> ReaderConfig {
    ReaderConfig::default()
}

/// Everything about an edited file that decides no spectrum is read past, as msconvert does.
#[test]
fn edited_files_match_msconvert() {
    let mut failed = Vec::new();
    for &(wiff, failing, warnings) in EDITED {
        let result = std::panic::catch_unwind(|| {
            let (compared, said) = rawbridge_msdata::warning::collect(|| {
                whole_case_except("edited", wiff, &edited_config(), failing)
            });
            if compared > 0 {
                assert_eq!(said.len(), warnings.len(), "{wiff}: {said:?}");
                for (message, fragment) in said.iter().zip(warnings) {
                    assert!(message.contains(fragment), "{wiff}: {said:?}");
                }
            }
        });
        if let Err(e) = result {
            let why = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_default();
            failed.push(format!(
                "{wiff}: {}",
                why.chars().take(400).collect::<String>()
            ));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {}:\n{}",
        failed.len(),
        EDITED.len(),
        failed.join("\n")
    );
}

/// Collision energies of 0, absent or differing between mass ranges, and other resolution settings
/// in a SWATH method (MTBLS851); a TOF file from software of another name (MTBLS11360).
#[test]
fn edited_tof_files_match_msconvert() {
    slice_case("edited", "swathCE.wiff", 0, 60, false);
    slice_case("edited", "tofSoftware.wiff", 0, 299, false);
    // PXD001561 with a collision energy: 35 in the first mass range of experiment 2, 20 in its
    // second, -30 in the first of experiment 3.
    slice_case("edited", "qstarCE.wiff", 9000, 9299, false);
}

/// Edited files that are read here although msconvert fails on them or writes something wrong:
/// file, runs read, fragments of the warnings of run 1.
#[test]
fn edited_files_read_with_a_warning() {
    let cases: &[(&str, usize, &[&str])] = &[
        (
            "03_noSampleName.wiff",
            1,
            &["SampleDABF not read", "sample 1 has no name"],
        ),
        ("04_emptyLog.wiff", 1, &["names no mass spectrometer"]),
        (
            "15_noDevData.wiff",
            1,
            &["Device_0 left out: no DevData stream"],
        ),
        (
            "16_noChannel.wiff",
            1,
            &["Device_0 left out: no Channel stream"],
        ),
        // msconvert finds "Triple Quad 5500" for sample 2, which has no log, elsewhere in the file.
        ("07_sample2NoLog.wiff", 20, &[]),
        // msconvert writes 1970 and 1961.
        ("start0.wiff", 1, &["no usable acquisition start time"]),
        ("startFuture.wiff", 1, &["no usable acquisition start time"]),
        // msconvert writes an isolation width of -0.5 m/z.
        (
            "epiQ1res4.wiff",
            1,
            &["quadrupole resolution setting 4 is unknown"],
        ),
        ("cutSample1.wiff", 20, &["leaves out the last"]),
        ("tofUnknownModel.wiff", 1, &["unknown instrument type"]),
        // Half of the charge table: msconvert fails the run.
        ("chargesCutHalf.wiff", 1, &["data-dependent scans"]),
    ];
    for &(wiff, runs, warnings) in cases {
        let Some(path) = input("edited", wiff) else {
            continue;
        };
        let path = path.to_str().unwrap();
        assert_eq!(ReaderABI.run_count(path, &[]).unwrap(), runs, "{wiff}");
        assert_eq!(ReaderABI.read_ids(path, &[]).unwrap().len(), runs, "{wiff}");
        for run in 0..runs {
            let (msd, said) = rawbridge_msdata::warning::collect(|| {
                ReaderABI.read(path, &[], run, &edited_config())
            });
            let msd = msd.unwrap_or_else(|e| panic!("{wiff} run {run}: {e}"));
            assert!(msd.run.chromatogram_list_ptr.as_ref().unwrap().size() > 0);
            if run == 0 {
                assert_eq!(said.len(), warnings.len(), "{wiff}: {said:?}");
                for (message, fragment) in said.iter().zip(warnings) {
                    assert!(message.contains(fragment), "{wiff}: {said:?}");
                }
            }
        }
    }
}

/// `--ignoreUnknownInstrumentError`: without it (msconvert's default) a name pwiz does not know is
/// an error of the run, in pwiz's words.
#[test]
fn unknown_instrument_is_an_error_only_when_asked() {
    let Some(path) = input("edited", "tofUnknownModel.wiff") else {
        return;
    };
    let cfg = ReaderConfig {
        unknown_instrument_is_error: true,
        ..Default::default()
    };
    let e = ReaderABI
        .read(path.to_str().unwrap(), &[], 0, &cfg)
        .expect_err("an error")
        .to_string();
    assert!(e.contains("unable to determine instrument model"), "{e}");
    assert!(
        e.ends_with("use the ignoreUnknownInstrumentError flag"),
        "{e}"
    );
    // A log that names none is no error, as in pwiz.
    if let Some(path) = input("edited", "01_noLog.wiff") {
        assert!(ReaderABI.read(path.to_str().unwrap(), &[], 0, &cfg).is_ok());
    }
}

/// The acquisition type is that of the sample's own method: C13-AKG-NEG.wiff has seven, of which
/// the last two are MRM.
#[test]
fn acquisition_type_is_of_the_samples_own_method() {
    use rawbridge::AcquisitionType::{Srm, Unknown};
    let Some(path) = input("MTBLS15115", "C13-AKG-NEG.wiff") else {
        return;
    };
    let types: Vec<_> = (0..7)
        .map(|sample| {
            let mut settings = rawbridge::Settings::default();
            settings.sciex.sample = sample;
            let run = rawbridge::open_with(&path, &settings).unwrap();
            run.info().unwrap().acquisition
        })
        .collect();
    assert_eq!(
        types,
        [Unknown, Unknown, Unknown, Unknown, Unknown, Srm, Srm]
    );
}

/// Zero-intensity points of quadrupole and ion trap scans are kept: the option says so.
#[test]
fn ignored_zero_intensity_option_gives_a_warning() {
    let cfg = ReaderConfig {
        ignore_zero_intensity_points: true,
        ..Default::default()
    };
    // sample 1 is a Q1 scan, sample 6 is MRM, which has no spectra
    for (run, warnings) in [(0, 1), (5, 0)] {
        let Some(path) = input("MTBLS15115", "C13-AKG-NEG.wiff") else {
            return;
        };
        let (msd, said) = rawbridge_msdata::warning::collect(|| {
            ReaderABI.read(path.to_str().unwrap(), &[], run, &cfg)
        });
        msd.unwrap();
        let about = |w: &&String| w.contains("ignoreZeroIntensityPoints");
        assert_eq!(said.iter().filter(about).count(), warnings, "{said:?}");
    }
}
